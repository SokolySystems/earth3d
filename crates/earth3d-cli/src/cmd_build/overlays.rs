//! Non-building layers of a region build: bridges, tunnels, water, trees and roads.

use std::path::Path;

use earth3d_core::{
    BridgeSpec, BuildingRecord, GeoBbox, ImageryLayer, RoadClass, RoadSegment, SourceProvenance,
    StreetLine, TunnelPortalSpec, WaterPolygon, viewer::LandmarkLine,
};
use earth3d_geom::{
    ExclusionPolygon, RUNWAY_CLEARANCE_HALF_WIDTH_M, TreeObstacles, clear_trees_off_infrastructure,
    drop_water_cutouts_under_bridges, runway_exclusions,
    suppress_buildings_overlapping_tunnel_approaches,
};
use earth3d_ingest::{
    DEFAULT_OVERTURE_STAC_URL, FlaggedPortion, HttpCache, PortionKind, TreeTuple,
    fetch_overture_runways,
};

use super::RegionBuildArgs;
use super::filters::{
    maybe_fetch_bridges, maybe_fetch_trees, maybe_fetch_tunnels, maybe_fetch_water,
    verified_imagery_layers,
};
use super::roads::{SegmentLayers, maybe_fetch_segments};
use crate::error::CliError;

/// Overlay layers fetched for one region.
#[derive(Default)]
pub(super) struct RegionOverlays {
    pub bridges: Vec<BridgeSpec>,
    pub tunnels: Vec<TunnelPortalSpec>,
    pub waters: Vec<WaterPolygon>,
    pub trees: Vec<TreeTuple>,
    pub roads: Vec<RoadSegment>,
    pub lights: Vec<(earth3d_core::LonLat, RoadClass)>,
    /// Bridge / tunnel portions of the transport network (for structure layers and presets).
    pub flagged: Vec<FlaggedPortion>,
    /// Registry imagery confirmed to serve full-resolution tiles over the region.
    pub imagery: Vec<ImageryLayer>,
}

impl RegionOverlays {
    pub(super) fn write_trees_json(&self, out_dir: &Path) -> Result<(), CliError> {
        let path = out_dir.join("trees.json");
        if self.trees.is_empty() {
            // The manifest's tree count tells readers there is no file to ask for; one left by
            // an earlier build into the same directory would be published as this region's.
            return match std::fs::remove_file(&path) {
                Err(source) if source.kind() != std::io::ErrorKind::NotFound => {
                    Err(CliError::Io { path, source })
                }
                _ => Ok(()),
            };
        }
        let json = serde_json::to_string(&self.trees)
            .map_err(|err| CliError::Arg(format!("trees serialize error: {err}")))?;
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

pub(super) fn requested(sources_csv: &str, name: &str) -> bool {
    sources_csv.split(',').map(str::trim).any(|s| s == name)
}

/// Fetches every overlay source named in `sources_csv`.
pub(super) fn fetch_region_overlays(
    sources_csv: &str,
    cache_dir: &Path,
    bbox: GeoBbox,
    clip_ring: Option<&[(f64, f64)]>,
    exclusions: &[ExclusionPolygon],
    fused: &mut Vec<BuildingRecord>,
    sources: &mut Vec<SourceProvenance>,
) -> Result<RegionOverlays, CliError> {
    let (mut bridges, stand_ins) =
        maybe_fetch_bridges(sources_csv, cache_dir, bbox, fused, sources)?;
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
    let mut trees = maybe_fetch_trees(
        sources_csv,
        cache_dir,
        (bbox, clip_ring),
        fused,
        &waters,
        sources,
    )?;
    let SegmentLayers {
        roads,
        flagged,
        carriers,
        replaced,
    } = maybe_fetch_segments(
        sources_csv,
        cache_dir,
        bbox,
        clip_ring,
        (&bridges, &stand_ins, &waters),
        sources,
    )?;
    bridges.retain(|b| !replaced.contains(&b.id));
    bridges.extend(carriers);
    let obstacles = TreeObstacles {
        roads: &roads,
        tunnels: &tunnels,
        bridges: &bridges,
        buildings: fused,
    };
    clear_trees("mapped", &mut trees.mapped, &obstacles);
    clear_trees("scattered", &mut trees.scattered, &obstacles);
    let mut scattered = trees.scattered;
    let mut trees = trees.mapped;
    trees.append(&mut scattered);
    for zone in exclusions {
        zone.clear_tree_crowns(&mut trees);
    }
    let imagery = verified_imagery_layers(cache_dir, bbox)?;
    let lights = super::lights::infer(
        &roads,
        fused.iter().filter_map(|b| b.footprint.centroid()),
        bbox,
        clip_ring,
        exclusions,
    );
    Ok(RegionOverlays {
        lights,
        bridges,
        tunnels,
        waters,
        trees,
        roads,
        flagged,
        imagery,
    })
}

/// Drops trees standing on ribbons, approaches, decks or footprints. Mapped and scattered trees
/// are reported apart: a mapped tree lost to a ribbon points at the road data, a scattered one
/// at a polygon that spans a street.
fn clear_trees(kind: &str, trees: &mut Vec<TreeTuple>, obstacles: &TreeObstacles<'_>) {
    if trees.is_empty() {
        return;
    }
    let r = clear_trees_off_infrastructure(trees, obstacles);
    println!(
        "{kind} trees cleared: {} on roads, {} on tunnel approaches, {} under bridge decks, {} \
         in footprints; {} kept",
        r.on_road,
        r.on_approach,
        r.under_deck,
        r.in_footprint,
        trees.len()
    );
}

#[cfg(test)]
mod tests;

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
