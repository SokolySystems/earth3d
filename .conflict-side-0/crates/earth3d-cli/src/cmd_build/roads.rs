//! Road and rail ribbons of a region build: Overture segments painted with the lanes of their
//! `OpenStreetMap` source ways, clipped, seated and de-overlapped.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use earth3d_core::road::polyline_length_m;
use earth3d_core::{BridgeSpec, GeoBbox, LonLat, RoadSegment, SourceProvenance, WaterPolygon};
use earth3d_geom::{
    carrier_decks, clip_roads_to_ring, drop_bridge_pieces_over_water, resolve_road_overlaps,
    seat_roads_on_decks, structures_decked_without,
};
use earth3d_ingest::{
    DEFAULT_OVERTURE_STAC_URL, FlaggedPortion, HttpCache, LaneTagIndex, RoadIngestOptions,
    TerrariumDemSampler, fetch_osm_lane_tags, fetch_overture_segments,
};

use super::filters::terrarium_source_label;
use super::lane_report::print_lane_coverage;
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

/// What the transportation segments contribute to a region.
#[derive(Default)]
pub(super) struct SegmentLayers {
    /// Ground and deck ribbons.
    pub roads: Vec<RoadSegment>,
    /// Bridge and tunnel portions, for structure layers and presets.
    pub flagged: Vec<FlaggedPortion>,
    /// Decks for bridge pieces no ingested structure carries.
    pub carriers: Vec<BridgeSpec>,
    /// Ids of the stand-in girders whose ramps ride decks without them.
    pub replaced: HashSet<String>,
}

/// Reads Overture segments when roads or bridges are requested: ground ribbons are emitted
/// only for `roads`, flagged portions feed structure layers and presets either way.
pub(super) fn maybe_fetch_segments(
    sources_csv: &str,
    cache_dir: &Path,
    bbox: GeoBbox,
    clip_ring: Option<&[(f64, f64)]>,
    (bridges, stand_ins, waters): (&[BridgeSpec], &[String], &[WaterPolygon]),
    sources: &mut Vec<SourceProvenance>,
) -> Result<SegmentLayers, CliError> {
    let want_roads = requested(sources_csv, "roads");
    if !want_roads && !requested(sources_csv, "bridges") {
        return Ok(SegmentLayers::default());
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
    let (roads, carriers, replaced) = if want_roads {
        tidy_roads(segments.roads, clip_ring, (bridges, stand_ins), waters)
    } else {
        (Vec::new(), Vec::new(), HashSet::new())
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
    Ok(SegmentLayers {
        roads,
        flagged: segments.flagged,
        carriers,
        replaced,
    })
}

/// Terrain heights of a piece as ingested, kept to compare with the deck it ends up on.
struct Terrain {
    points: Vec<LonLat>,
    elev_m: Vec<f32>,
}

impl Terrain {
    /// Terrain height at the share `t` (`0..=1`) of the piece's length.
    fn at(&self, t: f64) -> Option<f32> {
        let total = polyline_length_m(&self.points);
        let mut walked = 0.0;
        for (pair, heights) in self.points.windows(2).zip(self.elev_m.windows(2)) {
            let len = polyline_length_m(pair);
            if walked + len >= t * total || len >= total {
                let u = if len > 0.0 {
                    ((t * total - walked) / len).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                return Some(heights.first()? + (heights.get(1)? - heights.first()?) * u);
            }
            walked += len;
        }
        self.elev_m.last().copied()
    }
}

/// Bridge-flagged pieces whose deck surface never rises a metre above the terrain under them:
/// carried, but indistinguishable from a road at grade.
fn at_grade_count(roads: &[RoadSegment], ground: &HashMap<String, Terrain>) -> usize {
    roads
        .iter()
        .filter(|r| r.on_structure)
        .filter(|r| {
            let Some(terrain) = ground.get(&r.id) else {
                return false;
            };
            let total = polyline_length_m(&r.points).max(f64::MIN_POSITIVE);
            (0..r.points.len()).all(|i| {
                let walked = r.points.get(..=i).map_or(0.0, polyline_length_m);
                match (r.elev_m.get(i), terrain.at(walked / total)) {
                    (Some(deck), Some(under)) => deck - under < 1.0,
                    _ => false,
                }
            })
        })
        .count()
}

/// Number of ingested structures naming, among the ways they carry, a bridge piece seated on
/// no structure: part of their roadway lies off the modelled deck.
fn bare_structures(roads: &[RoadSegment], bridges: &[BridgeSpec]) -> usize {
    let loose: HashSet<i64> = roads
        .iter()
        .filter(|r| r.is_bridge && !r.on_structure)
        .filter_map(|r| r.osm_way_id)
        .collect();
    bridges
        .iter()
        .filter(|b| b.carried_way_ids.iter().any(|id| loose.contains(id)))
        .count()
}

/// Clips to the region ring, seats bridge pieces on the ingested structures, gives the rest a
/// deck of their own and resolves overlaps. A stand-in girder seats nothing: the ramps it
/// stands for get decks from their ribbons. Returns the roads, the decks added for them and
/// the ids of the stand-ins those decks replace.
fn tidy_roads(
    mut roads: Vec<RoadSegment>,
    clip_ring: Option<&[(f64, f64)]>,
    (bridges, stand_ins): (&[BridgeSpec], &[String]),
    waters: &[WaterPolygon],
) -> (Vec<RoadSegment>, Vec<BridgeSpec>, HashSet<String>) {
    let (stand_ins, bridges): (Vec<BridgeSpec>, Vec<BridgeSpec>) = bridges
        .iter()
        .cloned()
        .partition(|b| stand_ins.contains(&b.id));
    let bridges = bridges.as_slice();
    if let Some(ring) = clip_ring {
        roads = clip_roads_to_ring(roads, ring);
    }
    let ground: HashMap<String, Terrain> = roads
        .iter()
        .filter(|r| r.is_bridge && r.elev_m.len() == r.points.len())
        .map(|r| {
            let terrain = Terrain {
                points: r.points.clone(),
                elev_m: r.elev_m.clone(),
            };
            (r.id.clone(), terrain)
        })
        .collect();
    let unseated = |r: &[RoadSegment]| r.iter().filter(|r| r.is_bridge && !r.on_structure).count();
    let (seated_roads, seated) = seat_roads_on_decks(roads, bridges);
    let left = unseated(&seated_roads);
    println!(
        "{} ingested structures leave a way they carry unseated",
        bare_structures(&seated_roads, bridges)
    );
    let (carried_roads, carriers) = carrier_decks(seated_roads, bridges);
    roads = carried_roads;
    let replaced = structures_decked_without(&roads, &stand_ins);
    let carried = left.saturating_sub(unseated(&roads));
    let uncarried = unseated(&roads);
    roads = drop_bridge_pieces_over_water(roads, waters);
    let kept = unseated(&roads);
    let members = |c: &BridgeSpec| c.slab.as_ref().map_or(0, |s| s.lines.len());
    let joined = |c: &&BridgeSpec| c.slab.as_ref().is_some_and(|s| !s.abutting.is_empty());
    println!(
        "bridge-flagged road pieces: {seated} seated on {} ingested structures, {carried} on {} \
         grouped decks ({} carry several ways, up to {} on one; {} butt against an ingested \
         structure), {} over water without a deck dropped, {kept} kept at ground; {} carried \
         pieces rise less than 1 m above the terrain",
        bridges.len(),
        carriers.len(),
        carriers.iter().filter(|c| members(c) > 1).count(),
        carriers.iter().map(members).max().unwrap_or(0),
        carriers.iter().filter(joined).count(),
        uncarried.saturating_sub(kept),
        at_grade_count(&roads, &ground)
    );
    let before = roads.len();
    roads = resolve_road_overlaps(roads);
    let narrowed = roads.iter().filter(|r| !r.half_width_m.is_empty()).count();
    println!(
        "road overlaps: dropped {} duplicate/covered ribbons, narrowed {narrowed}; {} one-way",
        before.saturating_sub(roads.len()),
        roads.iter().filter(|r| r.is_oneway).count()
    );
    (roads, carriers, replaced)
}
