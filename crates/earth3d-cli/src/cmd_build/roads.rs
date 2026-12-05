//! Road and rail ribbons of a region build: Overture segments painted with the lanes of their
//! `OpenStreetMap` source ways, clipped, seated and de-overlapped.

use std::path::Path;

use earth3d_core::road::polyline_length_m;
use earth3d_core::{BridgeSpec, GeoBbox, RoadClass, RoadSegment, SourceProvenance, WaterPolygon};
use earth3d_geom::{
    clip_roads_to_ring, drop_bridge_pieces_over_water, resolve_road_overlaps, seat_roads_on_decks,
};
use earth3d_ingest::{
    DEFAULT_OVERTURE_STAC_URL, FlaggedPortion, HttpCache, LaneTagIndex, RoadIngestOptions,
    TerrariumDemSampler, fetch_osm_lane_tags, fetch_overture_segments,
};

use super::filters::terrarium_source_label;
use super::overlays::requested;
use crate::error::CliError;

/// DEM zoom the browser viewer displaces its terrain with; roads drape on the same tiles.
const VIEWER_DEM_ZOOM: u8 = 13;

/// Lane tags of the region's vehicle ways; a failed fetch is reported and leaves every ribbon
/// on its class default rather than failing the build.
fn fetch_lane_tags(
    cache: &HttpCache,
    bbox: GeoBbox,
    sources: &mut Vec<SourceProvenance>,
) -> Option<LaneTagIndex> {
    match fetch_osm_lane_tags(cache, bbox) {
        Ok(tags) => {
            println!(
                "fetched lane tags of {} OpenStreetMap vehicle ways",
                tags.len()
            );
            sources.push(SourceProvenance {
                source: "osm-overpass-lane-tags".to_string(),
                license: "ODbL-1.0".to_string(),
                reference: "https://www.openstreetmap.org/copyright".to_string(),
                feature_count: tags.len(),
            });
            Some(tags)
        }
        Err(err) => {
            println!("lane tags unavailable, ribbons keep class defaults: {err}");
            None
        }
    }
}

/// Prints how much carriageway length is painted from tagged lanes versus the class default.
fn print_lane_coverage(roads: &[RoadSegment]) {
    const CLASSES: [(RoadClass, &str); 4] = [
        (RoadClass::Motorway, "motorway"),
        (RoadClass::Arterial, "arterial"),
        (RoadClass::Local, "local"),
        (RoadClass::Service, "service"),
    ];
    let mut per_class = [(0.0_f64, 0.0_f64); 4];
    for road in roads {
        let Some(slot) = CLASSES
            .iter()
            .position(|(c, _)| *c == road.class)
            .and_then(|i| per_class.get_mut(i))
        else {
            continue;
        };
        let len = polyline_length_m(&road.points);
        slot.1 += len;
        if road.lanes.tagged {
            slot.0 += len;
        }
    }
    let pct = |tagged: f64, total: f64| {
        if total > 0.0 {
            100.0 * tagged / total
        } else {
            0.0
        }
    };
    let (tagged_m, total_m) = per_class
        .iter()
        .fold((0.0, 0.0), |acc, c| (acc.0 + c.0, acc.1 + c.1));
    println!(
        "lane coverage: {:.1} of {:.1} km of carriageway ({:.1}%) painted from tagged lanes, \
         {:.1} km from the class default",
        tagged_m / 1000.0,
        total_m / 1000.0,
        pct(tagged_m, total_m),
        (total_m - tagged_m) / 1000.0
    );
    for ((_, name), (tagged, total)) in CLASSES.iter().zip(per_class) {
        println!(
            "  {name}: {:.1} of {:.1} km tagged ({:.1}%)",
            tagged / 1000.0,
            total / 1000.0,
            pct(tagged, total)
        );
    }
}

/// Reads Overture segments when roads or bridges are requested: ground ribbons are emitted
/// only for `roads`, flagged portions feed structure layers and presets either way.
pub(super) fn maybe_fetch_segments(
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
    let lane_tags = want_roads
        .then(|| fetch_lane_tags(&cache, bbox, sources))
        .flatten();
    let opts = RoadIngestOptions {
        skip_bridges: false,
        lane_tags: lane_tags.as_ref(),
    };
    let (segments, mut prov) =
        fetch_overture_segments(&cache, DEFAULT_OVERTURE_STAC_URL, bbox, dem.as_ref(), opts)?;
    let roads = if want_roads {
        tidy_roads(segments.roads, clip_ring, bridges, waters)
    } else {
        Vec::new()
    };
    print_lane_coverage(&roads);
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

/// Clips to the region ring, seats bridge pieces on the modelled decks and resolves overlaps.
fn tidy_roads(
    mut roads: Vec<RoadSegment>,
    clip_ring: Option<&[(f64, f64)]>,
    bridges: &[BridgeSpec],
    waters: &[WaterPolygon],
) -> Vec<RoadSegment> {
    if let Some(ring) = clip_ring {
        roads = clip_roads_to_ring(roads, ring);
    }
    let unseated = |r: &[RoadSegment]| r.iter().filter(|r| r.is_bridge && !r.on_structure).count();
    let (seated_roads, seated) = seat_roads_on_decks(roads, bridges);
    roads = seated_roads;
    let unmodelled = unseated(&roads);
    roads = drop_bridge_pieces_over_water(roads, waters);
    let kept = unseated(&roads);
    println!(
        "bridge-flagged road pieces: {seated} seated on {} modelled decks, {} over water without \
         a deck dropped, {kept} kept at ground",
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
