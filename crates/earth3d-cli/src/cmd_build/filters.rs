//! Region spatial filters, clip corridors, water/bridge/tree source hooks, and raster enrichment.

use std::path::Path;

use earth3d_core::{
    BridgeSpec, BuildingRecord, GeoBbox, SourceProvenance, TunnelPortalSpec, WaterPolygon,
    find_clip_corridor,
};
use earth3d_geom::{EnrichOptions, enrich_buildings, suppress_buildings_overlapping_bridges};
use earth3d_ingest::{
    AerialRoofSampler, DEFAULT_OVERTURE_STAC_URL, HttpCache, TerrariumDemSampler, TreeTuple,
    fetch_bridges_in_bbox, fetch_overture_trees, fetch_overture_water, fetch_tunnels_in_bbox,
};

use crate::error::CliError;

pub(super) fn parse_optional_bbox(csv: Option<&str>) -> Result<Option<GeoBbox>, CliError> {
    let Some(raw) = csv else {
        return Ok(None);
    };
    let parsed = GeoBbox::parse_csv(raw)
        .ok_or_else(|| CliError::Arg(format!("invalid --exclude-bbox '{raw}'")))?;
    Ok(Some(parsed))
}

pub(super) fn resolve_clip_ring(arg: Option<&str>) -> Result<Option<Vec<(f64, f64)>>, CliError> {
    let Some(spec) = arg else {
        return Ok(None);
    };
    if let Some(ring) = find_clip_corridor(spec) {
        return Ok(Some(ring.to_vec()));
    }
    let raw = std::fs::read_to_string(spec).map_err(|err| {
        CliError::Arg(format!("unknown/unreadable --clip-polygon '{spec}': {err}"))
    })?;
    let val: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|err| CliError::Arg(format!("invalid clip GeoJSON '{spec}': {err}")))?;
    let coords = val
        .get("features")
        .and_then(|f| f.get(0))
        .and_then(|f| f.get("geometry"))
        .or_else(|| val.get("geometry"))
        .and_then(|g| g.get("coordinates"))
        .and_then(|c| c.get(0))
        .and_then(|r| r.as_array())
        .ok_or_else(|| CliError::Arg(format!("no Polygon exterior in '{spec}'")))?;
    let ring: Vec<(f64, f64)> = coords
        .iter()
        .filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?)))
        .collect();
    if ring.len() < 3 {
        return Err(CliError::Arg(format!("clip ring too short in '{spec}'")));
    }
    Ok(Some(ring))
}

fn point_in_clip_ring(lon: f64, lat: f64, ring: &[(f64, f64)]) -> bool {
    let mut inside = false;
    let Some(&(mut px, mut py)) = ring.last() else {
        return true;
    };
    for &(cx, cy) in ring {
        if ((cy > lat) != (py > lat)) && lon < (px - cx) * (lat - cy) / (py - cy + 1e-18) + cx {
            inside = !inside;
        }
        px = cx;
        py = cy;
    }
    inside
}

pub(super) fn apply_region_filters(
    fused: &mut Vec<BuildingRecord>,
    exclude_box: Option<GeoBbox>,
    min_height_m: f32,
    clip_ring: Option<&[(f64, f64)]>,
) {
    if exclude_box.is_none() && min_height_m <= 0.0 && clip_ring.is_none() {
        return;
    }
    let before = fused.len();
    fused.retain(|rec| {
        if min_height_m > 0.0 && rec.height_m < min_height_m {
            return false;
        }
        if let Some(ex) = exclude_box
            && let Some(c) = rec.footprint.centroid()
            && ex.contains_point(c.lon, c.lat)
        {
            return false;
        }
        if let Some(ring) = clip_ring
            && let Some(c) = rec.footprint.centroid()
            && !point_in_clip_ring(c.lon, c.lat, ring)
        {
            return false;
        }
        true
    });
    println!(
        "region filters retained {}/{} buildings",
        fused.len(),
        before
    );
}

pub(super) fn maybe_fetch_bridges(
    sources_csv: &str,
    cache_dir: &Path,
    bbox: GeoBbox,
    fused: &mut Vec<BuildingRecord>,
    sources: &mut Vec<SourceProvenance>,
) -> Result<Vec<BridgeSpec>, CliError> {
    let requested: Vec<&str> = sources_csv.split(',').map(str::trim).collect();
    if !requested.contains(&"bridges") {
        return Ok(Vec::new());
    }
    let cache = HttpCache::new(cache_dir)?;
    let (bridges, prov) = fetch_bridges_in_bbox(&cache, bbox);
    let removed = suppress_buildings_overlapping_bridges(fused, &bridges);
    println!(
        "ingested {} 3D bridges from {} (suppressed {removed} overlapping bridge-tower footprints)",
        bridges.len(),
        prov.source
    );
    sources.push(prov);
    Ok(bridges)
}

pub(super) fn maybe_fetch_tunnels(
    sources_csv: &str,
    cache_dir: &Path,
    bbox: GeoBbox,
    sources: &mut Vec<SourceProvenance>,
) -> Result<Vec<TunnelPortalSpec>, CliError> {
    let requested: Vec<&str> = sources_csv.split(',').map(str::trim).collect();
    if !requested.contains(&"tunnels") {
        return Ok(Vec::new());
    }
    let cache = HttpCache::new(cache_dir)?;
    let dem = requested
        .contains(&"dem")
        .then(|| TerrariumDemSampler::new(cache, 12));
    let (tunnels, prov) = fetch_tunnels_in_bbox(bbox, dem.as_ref());
    println!(
        "ingested {} 3D tunnel portals from {}",
        tunnels.len(),
        prov.source
    );
    sources.push(prov);
    Ok(tunnels)
}

pub(super) fn maybe_fetch_water(
    sources_csv: &str,
    cache_dir: &Path,
    bbox: GeoBbox,
    sources: &mut Vec<SourceProvenance>,
) -> Result<Vec<WaterPolygon>, CliError> {
    let requested: Vec<&str> = sources_csv.split(',').map(str::trim).collect();
    if !requested.contains(&"water") {
        return Ok(Vec::new());
    }
    let cache = HttpCache::new(cache_dir)?;
    let dem = requested
        .contains(&"dem")
        .then(|| TerrariumDemSampler::new(cache.clone(), 12));
    let (waters, prov) =
        fetch_overture_water(&cache, DEFAULT_OVERTURE_STAC_URL, bbox, dem.as_ref())?;
    println!(
        "ingested {} vector water polygons from {}",
        waters.len(),
        prov.source
    );
    sources.push(prov);
    Ok(waters)
}

pub(super) fn maybe_fetch_trees(
    sources_csv: &str,
    cache_dir: &Path,
    bbox: GeoBbox,
    fused: &[BuildingRecord],
    waters: &[WaterPolygon],
    sources: &mut Vec<SourceProvenance>,
) -> Result<Vec<TreeTuple>, CliError> {
    let requested: Vec<&str> = sources_csv.split(',').map(str::trim).collect();
    if !requested.contains(&"trees") {
        return Ok(Vec::new());
    }
    let cache = HttpCache::new(cache_dir)?;
    let dem = requested
        .contains(&"dem")
        .then(|| TerrariumDemSampler::new(cache.clone(), 12));
    let (trees, prov) = fetch_overture_trees(
        &cache,
        DEFAULT_OVERTURE_STAC_URL,
        bbox,
        dem.as_ref(),
        fused,
        waters,
    )?;
    println!(
        "scattered {} park/forest trees from {}",
        trees.len(),
        prov.source
    );
    sources.push(prov);
    Ok(trees)
}

pub(super) fn enrich_region_rasters(
    sources_csv: &str,
    cache_dir: &Path,
    fused: &mut [BuildingRecord],
    sources: &mut Vec<SourceProvenance>,
) -> Result<(), CliError> {
    let requested: Vec<&str> = sources_csv.split(',').map(str::trim).collect();
    let enable_dem = requested.contains(&"dem");
    let enable_imagery = requested.contains(&"imagery");
    if !enable_dem && !enable_imagery {
        return Ok(());
    }
    let cache = HttpCache::new(cache_dir)?;
    let dem = enable_dem.then(|| TerrariumDemSampler::new(cache.clone(), 12));
    let aerial = enable_imagery.then(|| AerialRoofSampler::new(cache, 15));
    enrich_buildings(
        fused,
        dem.as_ref(),
        aerial.as_ref(),
        EnrichOptions {
            enable_dem,
            enable_imagery,
        },
    );
    if enable_dem {
        sources.push(SourceProvenance {
            source: "aws-terrarium-dem-z12".to_string(),
            license: "Open Terrain / Public".to_string(),
            reference: "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png"
                .to_string(),
            feature_count: fused.len(),
        });
    }
    if enable_imagery {
        sources.push(SourceProvenance {
            source: "usgs-imagery-only-z15".to_string(),
            license: "Public Domain / CC0".to_string(),
            reference:
                "https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer"
                    .to_string(),
            feature_count: fused.len(),
        });
    }
    Ok(())
}
