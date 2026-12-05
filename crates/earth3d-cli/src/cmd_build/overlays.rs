//! Non-building layers of a region build: bridges, tunnels, water, trees and roads.

use std::path::Path;

use earth3d_core::{
    BridgeSpec, BuildingRecord, GeoBbox, ImageryLayer, RoadClass, RoadSegment, SourceProvenance,
    StreetLine, TunnelPortalSpec, WaterPolygon, viewer::LandmarkLine,
};
use earth3d_geom::{
    ExclusionPolygon, RUNWAY_CLEARANCE_HALF_WIDTH_M, TreeObstacles, clear_trees_off_infrastructure,
    clip_roads_to_ring, drop_bridge_pieces_over_water, drop_roads_carried_by_decks,
    drop_water_cutouts_under_bridges, resolve_road_overlaps, runway_exclusions,
    suppress_buildings_overlapping_tunnel_approaches,
};
use earth3d_ingest::{
    DEFAULT_OVERTURE_STAC_URL, FlaggedPortion, HttpCache, PortionKind, RoadIngestOptions,
    TerrariumDemSampler, TreeTuple, fetch_overture_runways, fetch_overture_segments,
};

use super::RegionBuildArgs;
use super::filters::{
    maybe_fetch_bridges, maybe_fetch_trees, maybe_fetch_tunnels, maybe_fetch_water,
    terrarium_source_label, verified_imagery_layers,
};
use crate::error::CliError;

/// DEM zoom the browser viewer displaces its terrain with; roads drape on the same tiles.
const VIEWER_DEM_ZOOM: u8 = 13;

/// Overlay layers fetched for one region.
#[derive(Default)]
pub(super) struct RegionOverlays {
    pub bridges: Vec<BridgeSpec>,
    pub tunnels: Vec<TunnelPortalSpec>,
    pub waters: Vec<WaterPolygon>,
    pub trees: Vec<TreeTuple>,
    pub roads: Vec<RoadSegment>,
    /// Bridge / tunnel portions of the transport network (for structure layers and presets).
    pub flagged: Vec<FlaggedPortion>,
    /// Registry imagery confirmed to serve full-resolution tiles over the region.
    pub imagery: Vec<ImageryLayer>,
}

impl RegionOverlays {
    pub(super) fn write_trees_json(&self, out_dir: &Path) -> Result<(), CliError> {
        if self.trees.is_empty() {
            return Ok(());
        }
        let json = serde_json::to_string(&self.trees)
            .map_err(|err| CliError::Arg(format!("trees serialize error: {err}")))?;
        let path = out_dir.join("trees.json");
        std::fs::write(&path, json).map_err(|source| CliError::Io { path, source })
    }

    /// Arterial and local ground streets for the street-level preset.
    pub(super) fn street_lines(&self) -> Vec<StreetLine> {
        self.roads
            .iter()
            .filter(|r| !r.is_bridge && matches!(r.class, RoadClass::Arterial | RoadClass::Local))
            .map(|r| StreetLine {
                major: r.class == RoadClass::Arterial,
                points: r.points.clone(),
            })
            .collect()
    }

    /// Bridge centrelines named from the transport data, for viewer presets. Rail portions
    /// carry line names (not structure names), so they are used only where no road bridge is.
    pub(super) fn bridge_landmarks(&self) -> Vec<LandmarkLine> {
        let bridges = || {
            self.flagged
                .iter()
                .filter(|f| f.kind == PortionKind::Bridge && f.class != RoadClass::Pedestrian)
        };
        let has_road = bridges().any(|f| f.class != RoadClass::Rail);
        bridges()
            .filter(|f| !has_road || f.class != RoadClass::Rail)
            .map(|f| LandmarkLine {
                name: f.name.clone(),
                points: f.points.clone(),
            })
            .collect()
    }
}

fn requested(sources_csv: &str, name: &str) -> bool {
    sources_csv.split(',').map(str::trim).any(|s| s == name)
}

/// Fetches every overlay source named in `sources_csv`.
pub(super) fn fetch_region_overlays(
    sources_csv: &str,
    cache_dir: &Path,
    bbox: GeoBbox,
    clip_ring: Option<&[(f64, f64)]>,
    fused: &mut Vec<BuildingRecord>,
    sources: &mut Vec<SourceProvenance>,
) -> Result<RegionOverlays, CliError> {
    let bridges = maybe_fetch_bridges(sources_csv, cache_dir, bbox, fused, sources)?;
    let tunnels = maybe_fetch_tunnels(sources_csv, cache_dir, bbox, sources)?;
    let cleared = suppress_buildings_overlapping_tunnel_approaches(fused, &tunnels);
    if cleared > 0 {
        println!("cleared {cleared} building footprints from tunnel portal approaches");
    }
    let mut waters = maybe_fetch_water(sources_csv, cache_dir, bbox, sources)?;
    let flooded = drop_water_cutouts_under_bridges(&mut waters, &bridges);
    if flooded > 0 {
        println!("flooded {flooded} water cutouts beneath modelled bridge decks");
    }
    let mut trees = maybe_fetch_trees(sources_csv, cache_dir, bbox, fused, &waters, sources)?;
    let (roads, flagged) = maybe_fetch_segments(
        sources_csv,
        cache_dir,
        bbox,
        clip_ring,
        (&bridges, &waters),
        sources,
    )?;
    let obstacles = TreeObstacles {
        roads: &roads,
        tunnels: &tunnels,
        bridges: &bridges,
        buildings: fused,
    };
    clear_trees(&mut trees, &obstacles);
    let imagery = verified_imagery_layers(cache_dir, bbox)?;
    Ok(RegionOverlays {
        bridges,
        tunnels,
        waters,
        trees,
        roads,
        flagged,
        imagery,
    })
}

/// Drops scattered trees standing on ribbons, approaches, decks or footprints.
fn clear_trees(trees: &mut Vec<TreeTuple>, obstacles: &TreeObstacles<'_>) {
    if trees.is_empty() {
        return;
    }
    let r = clear_trees_off_infrastructure(trees, obstacles);
    println!(
        "trees cleared: {} on roads, {} on tunnel approaches, {} under bridge decks, {} in \
         footprints; {} kept",
        r.on_road,
        r.on_approach,
        r.under_deck,
        r.in_footprint,
        trees.len()
    );
}

/// Reads Overture segments when roads or bridges are requested: ground ribbons are emitted
/// only for `roads`, flagged portions feed structure layers and presets either way.
fn maybe_fetch_segments(
    sources_csv: &str,
    cache_dir: &Path,
    bbox: GeoBbox,
    clip_ring: Option<&[(f64, f64)]>,
    (bridges, waters): (&[BridgeSpec], &[WaterPolygon]),
    sources: &mut Vec<SourceProvenance>,
) -> Result<(Vec<RoadSegment>, Vec<FlaggedPortion>), CliError> {
    let want_roads = requested(sources_csv, "roads");
    if !want_roads && !requested(sources_csv, "bridges") {
        return Ok((Vec::new(), Vec::new()));
    }
    let cache = HttpCache::new(cache_dir)?;
    let dem = requested(sources_csv, "dem")
        .then(|| TerrariumDemSampler::new(cache.clone(), VIEWER_DEM_ZOOM));
    // Bridge pieces are kept here and removed only where a modelled deck carries them.
    let opts = RoadIngestOptions {
        skip_bridges: false,
    };
    let (segments, mut prov) =
        fetch_overture_segments(&cache, DEFAULT_OVERTURE_STAC_URL, bbox, dem.as_ref(), opts)?;
    let roads = if want_roads {
        tidy_roads(segments.roads, clip_ring, bridges, waters)
    } else {
        Vec::new()
    };
    prov.feature_count = roads.len();
    println!(
        "ingested {} ground road/rail ribbons and {} bridge/tunnel portions from {}",
        roads.len(),
        segments.flagged.len(),
        prov.source,
    );
    sources.push(prov);
    if dem.is_some() {
        sources.push(SourceProvenance {
            source: terrarium_source_label(VIEWER_DEM_ZOOM),
            license: "Open Terrain / Public".to_string(),
            reference: "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png"
                .to_string(),
            feature_count: roads.len(),
        });
    }
    Ok((roads, segments.flagged))
}

/// Clips to the region ring, removes pieces carried by modelled decks and resolves overlaps.
fn tidy_roads(
    mut roads: Vec<RoadSegment>,
    clip_ring: Option<&[(f64, f64)]>,
    bridges: &[BridgeSpec],
    waters: &[WaterPolygon],
) -> Vec<RoadSegment> {
    if let Some(ring) = clip_ring {
        roads = clip_roads_to_ring(roads, ring);
    }
    let flagged_count = |r: &[RoadSegment]| r.iter().filter(|r| r.is_bridge).count();
    let flagged = flagged_count(&roads);
    roads = drop_roads_carried_by_decks(roads, bridges);
    let unmodelled = flagged_count(&roads);
    roads = drop_bridge_pieces_over_water(roads, waters);
    let kept = flagged_count(&roads);
    println!(
        "bridge-flagged road pieces: {} carried by {} modelled decks, {} over water without a \
         deck dropped, {kept} kept at ground",
        flagged.saturating_sub(unmodelled),
        bridges.len(),
        unmodelled.saturating_sub(kept)
    );
    let before = roads.len();
    roads = resolve_road_overlaps(roads);
    let narrowed = roads.iter().filter(|r| !r.half_width_m.is_empty()).count();
    println!(
        "road overlaps: dropped {} duplicate/covered ribbons, narrowed {narrowed}; {} one-way",
        before.saturating_sub(roads.len()),
        roads.iter().filter(|r| r.is_oneway).count()
    );
    roads
}

/// Runway clearance zones from Overture runway centrelines near the region (runways just
/// outside the bbox still clip buildings at its edge).
pub(super) fn overture_runway_exclusions(
    args: &RegionBuildArgs<'_>,
    bbox: GeoBbox,
    sources: &mut Vec<SourceProvenance>,
) -> Result<Vec<ExclusionPolygon>, CliError> {
    if !requested(args.sources_csv, "overture") {
        return Ok(Vec::new());
    }
    let pad = 0.02;
    let search = GeoBbox {
        min_lon: bbox.min_lon - pad,
        min_lat: bbox.min_lat - pad,
        max_lon: bbox.max_lon + pad,
        max_lat: bbox.max_lat + pad,
    };
    let cache = HttpCache::new(args.cache_dir)?;
    let (runways, prov) = fetch_overture_runways(&cache, DEFAULT_OVERTURE_STAC_URL, search)?;
    if !runways.is_empty() {
        sources.push(prov);
    }
    Ok(runway_exclusions(&runways, RUNWAY_CLEARANCE_HALF_WIDTH_M))
}
