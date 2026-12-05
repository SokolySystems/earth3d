//! Bridge, tunnel, and bridge-support ways fetched mechanically from `OpenStreetMap` via Overpass.
//!
//! One combined query per bbox feeds both the bridge and tunnel builders through the disk cache.

use std::collections::BTreeMap;

use earth3d_core::{GeoBbox, LonLat};
use serde_json::Value;

use crate::error::IngestError;
use crate::http_cache::HttpCache;

const OVERPASS_URL: &str = "https://overpass-api.de/api/interpreter";
/// Distinct query timeouts give distinct cache keys, so a transient failure that was cached is
/// bypassed on the next attempt instead of being replayed forever.
const BASE_TIMEOUT_S: u32 = 120;
const MAX_ATTEMPTS: u32 = 3;
/// Structures straddle the region edge; their pylons and far ends must be fetched too (~1.3 km).
const PAD_DEG: f64 = 0.012;

/// One OSM way with its tags and resolved geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct OsmWay {
    /// OSM way id.
    pub id: i64,
    /// Tags as mapped.
    pub tags: BTreeMap<String, String>,
    /// Node ids in order.
    pub nodes: Vec<i64>,
    /// Node coordinates in order (same length as `nodes`).
    pub geom: Vec<LonLat>,
}

impl OsmWay {
    /// Tag value, if present.
    #[must_use]
    pub fn tag(&self, key: &str) -> Option<&str> {
        self.tags.get(key).map(String::as_str)
    }
}

/// Builds the combined Overpass QL query for bridges, supports, and vehicular tunnels in `bbox`.
#[must_use]
pub fn overpass_query(bbox: GeoBbox, timeout_s: u32) -> String {
    let b = format!(
        "{:.5},{:.5},{:.5},{:.5}",
        bbox.min_lat, bbox.min_lon, bbox.max_lat, bbox.max_lon
    );
    format!(
        "[out:json][timeout:{timeout_s}];(\
way[\"highway\"][\"bridge\"][\"bridge\"!=\"no\"]({b});\
way[\"railway\"][\"bridge\"][\"bridge\"!=\"no\"]({b});\
way[\"man_made\"=\"bridge\"]({b});\
way[\"bridge:support\"]({b});\
way[\"highway\"][\"tunnel\"=\"yes\"]({b});\
);out geom;"
    )
}

/// Parses an Overpass JSON response into ways.
///
/// # Errors
///
/// Returns [`IngestError::Json`] on malformed JSON or when Overpass reports a `remark` (timeout or
/// memory error), since such partial results must not be treated as "no features".
pub fn parse_overpass_json(bytes: &[u8], context: &str) -> Result<Vec<OsmWay>, IngestError> {
    Ok(overpass_elements(bytes, context)?
        .iter()
        .filter_map(parse_way)
        .collect())
}

/// `elements` of an Overpass JSON response, or an error for malformed JSON and `remark`s.
pub(crate) fn overpass_elements(bytes: &[u8], context: &str) -> Result<Vec<Value>, IngestError> {
    let bad = |reason: String| IngestError::Json {
        context: context.to_string(),
        reason,
    };
    let mut root: Value = serde_json::from_slice(bytes).map_err(|e| bad(e.to_string()))?;
    if let Some(remark) = root.get("remark").and_then(Value::as_str) {
        return Err(bad(format!("overpass remark: {remark}")));
    }
    match root.get_mut("elements").map(Value::take) {
        Some(Value::Array(elements)) => Ok(elements),
        _ => Err(bad("missing `elements` array".to_string())),
    }
}

fn parse_way(el: &Value) -> Option<OsmWay> {
    if el.get("type")?.as_str()? != "way" {
        return None;
    }
    let nodes: Vec<i64> = el
        .get("nodes")?
        .as_array()?
        .iter()
        .filter_map(Value::as_i64)
        .collect();
    let geom: Vec<LonLat> = el
        .get("geometry")?
        .as_array()?
        .iter()
        .filter_map(|p| {
            Some(LonLat {
                lon: p.get("lon")?.as_f64()?,
                lat: p.get("lat")?.as_f64()?,
            })
        })
        .collect();
    if nodes.len() != geom.len() || geom.len() < 2 {
        return None;
    }
    let tags = el
        .get("tags")?
        .as_object()?
        .iter()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .collect();
    Some(OsmWay {
        id: el.get("id")?.as_i64()?,
        tags,
        nodes,
        geom,
    })
}

/// Fetches all bridge, support, and tunnel ways in `bbox`, retrying with a distinct cache key when
/// a cached response turns out to be an Overpass error.
///
/// # Errors
///
/// Returns the last [`IngestError`] when every attempt fails.
pub fn fetch_osm_infra(cache: &HttpCache, bbox: GeoBbox) -> Result<Vec<OsmWay>, IngestError> {
    let bbox = GeoBbox {
        min_lon: bbox.min_lon - PAD_DEG,
        min_lat: bbox.min_lat - PAD_DEG,
        max_lon: bbox.max_lon + PAD_DEG,
        max_lat: bbox.max_lat + PAD_DEG,
    };
    fetch_overpass(
        cache,
        |timeout_s| overpass_query(bbox, timeout_s),
        parse_overpass_json,
    )
}

/// Runs an Overpass query through the disk cache, retrying with a distinct timeout (and so a
/// distinct cache key) when a cached response turns out to be an Overpass error.
pub(crate) fn fetch_overpass<T>(
    cache: &HttpCache,
    query_for: impl Fn(u32) -> String,
    parse: impl Fn(&[u8], &str) -> Result<T, IngestError>,
) -> Result<T, IngestError> {
    let mut last = None;
    for attempt in 0..MAX_ATTEMPTS {
        let query = query_for(BASE_TIMEOUT_S.wrapping_add(attempt));
        let url = format!("{OVERPASS_URL}?data={}", percent_encode(&query));
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_secs(u64::from(attempt) * 8));
        }
        let outcome = cache.get_bytes(&url).and_then(|bytes| parse(&bytes, &url));
        match outcome {
            Ok(parsed) => return Ok(parsed),
            Err(err) => last = Some(err),
        }
    }
    Err(last.unwrap_or_else(|| IngestError::Http {
        url: OVERPASS_URL.to_string(),
        reason: "no attempts made".to_string(),
    }))
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len().saturating_mul(2));
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Error text trimmed for provenance strings (URLs in transport errors are very long).
#[must_use]
pub fn short(err: &IngestError) -> String {
    err.to_string().chars().take(100).collect()
}

#[cfg(test)]
mod tests;
