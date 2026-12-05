//! Lane, direction and width tags of the vehicle ways in a bbox, fetched from `OpenStreetMap`
//! via Overpass and keyed by way id so Overture segments (whose `sources` name the ways they
//! derive from) can be painted with the mapped lanes instead of a class guess.

mod tags;

use std::collections::HashMap;

use earth3d_core::GeoBbox;
use serde_json::Value;

use crate::error::IngestError;
use crate::http_cache::HttpCache;
use crate::osm_infra::{OsmWay, fetch_overpass, overpass_elements};

pub use tags::{ResolvedLanes, WayLanes, resolve_lanes};

#[cfg(test)]
mod tests;

/// `highway` values motor vehicles drive on.
const VEHICLE_HIGHWAYS: &str = "motorway|trunk|primary|secondary|tertiary|unclassified|\
residential|living_street|service|busway|road";

/// Road ribbons keep a short apron past the region edge; their ways must be fetched too.
const PAD_DEG: f64 = 0.003;

/// Lane tags of vehicle ways by OSM way id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaneTagIndex {
    ways: HashMap<i64, WayLanes>,
}

impl LaneTagIndex {
    /// Indexes already-fetched ways (bridge and tunnel ways carry the same tags).
    #[must_use]
    pub fn from_ways(ways: &[OsmWay]) -> Self {
        Self {
            ways: ways
                .iter()
                .filter(|w| w.tag("highway").is_some())
                .map(|w| (w.id, WayLanes::from_tags(|k| w.tag(k))))
                .collect(),
        }
    }

    /// Tags of way `id`, if it was fetched.
    #[must_use]
    pub fn get(&self, id: i64) -> Option<&WayLanes> {
        self.ways.get(&id)
    }

    /// Number of indexed ways.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ways.len()
    }

    /// Whether no way is indexed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ways.is_empty()
    }
}

/// Overpass QL for the tags (no geometry) of every vehicle way in `bbox`.
#[must_use]
pub fn lane_tags_query(bbox: GeoBbox, timeout_s: u32) -> String {
    format!(
        "[out:json][timeout:{timeout_s}];way[\"highway\"~\"^({VEHICLE_HIGHWAYS})(_link)?$\"]\
({:.5},{:.5},{:.5},{:.5});out tags;",
        bbox.min_lat, bbox.min_lon, bbox.max_lat, bbox.max_lon
    )
}

/// Parses an Overpass JSON response (with or without geometry) into a lane tag index.
///
/// # Errors
///
/// Returns [`IngestError::Json`] on malformed JSON or an Overpass `remark`.
pub fn parse_lane_tags_json(bytes: &[u8], context: &str) -> Result<LaneTagIndex, IngestError> {
    let ways = overpass_elements(bytes, context)?
        .iter()
        .filter_map(|el| {
            if el.get("type")?.as_str()? != "way" {
                return None;
            }
            let tags = el.get("tags")?.as_object()?;
            tags.get("highway")?;
            let lanes = WayLanes::from_tags(|k| tags.get(k).and_then(Value::as_str));
            Some((el.get("id")?.as_i64()?, lanes))
        })
        .collect();
    Ok(LaneTagIndex { ways })
}

/// Fetches the lane tags of every vehicle way in `bbox` plus a short apron.
///
/// # Errors
///
/// Returns the last [`IngestError`] when every Overpass attempt fails.
pub fn fetch_osm_lane_tags(cache: &HttpCache, bbox: GeoBbox) -> Result<LaneTagIndex, IngestError> {
    let bbox = GeoBbox {
        min_lon: bbox.min_lon - PAD_DEG,
        min_lat: bbox.min_lat - PAD_DEG,
        max_lon: bbox.max_lon + PAD_DEG,
        max_lat: bbox.max_lat + PAD_DEG,
    };
    fetch_overpass(
        cache,
        |timeout_s| lane_tags_query(bbox, timeout_s),
        parse_lane_tags_json,
    )
}
