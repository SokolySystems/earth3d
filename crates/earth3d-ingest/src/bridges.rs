//! Structural 3D bridge ingestion combining curated iconic spans with best-effort Overpass viaducts.

use std::io::Read;
use std::time::Duration;

use earth3d_core::{BridgeMaterial, BridgeSpec, BridgeStyle, GeoBbox, LonLat, SourceProvenance};
use serde::Deserialize;

use crate::http_cache::HttpCache;

const OVERPASS_API_URL: &str = "https://overpass-api.de/api/interpreter";
const MIN_VIADUCT_SPAN_M: f64 = 90.0;

#[derive(Debug, Deserialize)]
struct OverpassResp {
    #[serde(default)]
    elements: Vec<OverpassWay>,
}

#[derive(Debug, Deserialize)]
struct OverpassWay {
    id: u64,
    #[serde(default)]
    tags: OverpassTags,
    #[serde(default)]
    geometry: Vec<OverpassPt>,
}

#[derive(Debug, Default, Deserialize)]
struct OverpassTags {
    name: Option<String>,
    highway: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OverpassPt {
    lon: f64,
    lat: f64,
}

/// Fetches structural 3D [`BridgeSpec`]s intersecting `bbox` (curated landmark spans + best-effort OSM viaducts).
#[must_use]
pub fn fetch_bridges_in_bbox(
    cache: &HttpCache,
    bbox: GeoBbox,
) -> (Vec<BridgeSpec>, SourceProvenance) {
    let mut bridges = known_bridges_in_bbox(bbox);
    if let Some(extra) = fetch_overpass_viaducts(cache, bbox) {
        for cand in extra {
            let overlaps = cand.bbox().is_some_and(|cb| {
                bridges
                    .iter()
                    .any(|b| b.bbox().is_some_and(|bb| bb.intersects(&cb)))
            });
            if !overlaps {
                bridges.push(cand);
            }
        }
    }
    let prov = SourceProvenance {
        source: "osm-overpass+curated-bridges".to_string(),
        license: "ODbL-1.0".to_string(),
        reference: OVERPASS_API_URL.to_string(),
        feature_count: bridges.len(),
    };
    (bridges, prov)
}

/// Curated open-data bridge catalog (accurate WGS84 centerlines and structural dimensions).
#[must_use]
pub fn known_bridges_in_bbox(bbox: GeoBbox) -> Vec<BridgeSpec> {
    catalog_entries()
        .into_iter()
        .filter(|b| b.bbox().is_some_and(|bb| bb.intersects(&bbox)))
        .collect()
}

fn catalog_entries() -> Vec<BridgeSpec> {
    let mut all = nyc_bridges();
    all.extend(global_bridges());
    all
}

#[allow(clippy::too_many_arguments)]
fn make_suspension(
    id: &str,
    name: &str,
    material: BridgeMaterial,
    pts: &[(f64, f64)],
    deck_width_m: f32,
    deck_thickness_m: f32,
    deck_clearance_m: f32,
    approach_elev_m: f32,
    tower_fractions: &[f32],
    tower_height_m: f32,
    tower_width_m: f32,
    cable_sag_m: f32,
) -> BridgeSpec {
    BridgeSpec {
        id: id.to_string(),
        name: name.to_string(),
        style: BridgeStyle::Suspension,
        material,
        centerline: pts.iter().map(|&(lon, lat)| LonLat { lon, lat }).collect(),
        deck_width_m,
        deck_thickness_m,
        deck_clearance_m,
        approach_elev_m,
        tower_fractions: tower_fractions.to_vec(),
        tower_height_m,
        tower_width_m,
        cable_sag_m,
    }
}

fn nyc_bridges() -> Vec<BridgeSpec> {
    vec![
        make_suspension(
            "nyc-brooklyn-bridge",
            "Brooklyn Bridge",
            BridgeMaterial::GothicStone,
            &[
                (-74.0046, 40.7116),
                (-73.9993, 40.7076),
                (-73.9969, 40.7061),
                (-73.9946, 40.7045),
                (-73.9896, 40.7010),
            ],
            26.0,
            5.2,
            41.0,
            14.0,
            &[0.34, 0.66],
            84.0,
            34.0,
            45.0,
        ),
        make_suspension(
            "nyc-manhattan-bridge",
            "Manhattan Bridge",
            BridgeMaterial::PaintedSteel,
            &[
                (-73.9963, 40.7155),
                (-73.9918, 40.7094),
                (-73.9907, 40.7072),
                (-73.9897, 40.7051),
                (-73.9862, 40.7010),
            ],
            36.0,
            7.5,
            42.0,
            14.0,
            &[0.33, 0.67],
            102.0,
            40.0,
            54.0,
        ),
        make_suspension(
            "nyc-williamsburg-bridge",
            "Williamsburg Bridge",
            BridgeMaterial::PaintedSteel,
            &[
                (-73.9820, 40.7176),
                (-73.9756, 40.7150),
                (-73.9723, 40.7136),
                (-73.9690, 40.7123),
                (-73.9625, 40.7102),
            ],
            36.0,
            7.2,
            41.0,
            14.0,
            &[0.32, 0.68],
            95.0,
            38.0,
            50.0,
        ),
    ]
}

fn global_bridges() -> Vec<BridgeSpec> {
    vec![
        make_suspension(
            "us-sf-golden-gate",
            "Golden Gate Bridge",
            BridgeMaterial::PaintedSteel,
            &[
                (-122.4783, 37.8075),
                (-122.4785, 37.8199),
                (-122.4787, 37.8323),
            ],
            27.4,
            7.6,
            67.0,
            45.0,
            &[0.26, 0.74],
            227.4,
            32.0,
            76.0,
        ),
        make_suspension(
            "uk-london-tower-bridge",
            "Tower Bridge",
            BridgeMaterial::GothicStone,
            &[(-0.0762, 51.5037), (-0.0754, 51.5055), (-0.0746, 51.5073)],
            18.0,
            4.0,
            14.0,
            9.0,
            &[0.34, 0.66],
            65.0,
            24.0,
            18.0,
        ),
        make_suspension(
            "jp-tokyo-rainbow-bridge",
            "Rainbow Bridge",
            BridgeMaterial::Concrete,
            &[
                (139.7586, 35.6378),
                (139.7631, 35.6366),
                (139.7677, 35.6353),
            ],
            29.0,
            6.5,
            52.0,
            20.0,
            &[0.28, 0.72],
            126.0,
            34.0,
            58.0,
        ),
    ]
}

fn fetch_overpass_viaducts(cache: &HttpCache, bbox: GeoBbox) -> Option<Vec<BridgeSpec>> {
    let query = format!(
        "[out:json][timeout:6];way[\"bridge\"=\"yes\"][\"highway\"~\"motorway|trunk|primary\"]({:.5},{:.5},{:.5},{:.5});out geom;",
        bbox.min_lat, bbox.min_lon, bbox.max_lat, bbox.max_lon
    );
    let url = format!("{OVERPASS_API_URL}?data={}", urlencoded(&query));
    let key = format!(
        "overpass_bridges_{:.3}_{:.3}_{:.3}_{:.3}.json",
        bbox.min_lon, bbox.min_lat, bbox.max_lon, bbox.max_lat
    );
    let bytes = if let Some(cached) = read_cache_if_present(cache, &key) {
        cached
    } else {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_secs(7))
            .user_agent("earth3d/0.1 (+https://github.com/luofang34/earth3d)")
            .build();
        let resp = agent.get(&url).call().ok()?;
        let mut buf = Vec::new();
        resp.into_reader().read_to_end(&mut buf).ok()?;
        drop(write_cache(cache, &key, &buf));
        buf
    };
    let parsed: OverpassResp = serde_json::from_slice(&bytes).ok()?;
    let mut out = Vec::new();
    for way in parsed.elements {
        if way.geometry.len() < 2 {
            continue;
        }
        let centerline: Vec<LonLat> = way
            .geometry
            .iter()
            .map(|p| LonLat {
                lon: p.lon,
                lat: p.lat,
            })
            .collect();
        if approx_len_m(&centerline) < MIN_VIADUCT_SPAN_M {
            continue;
        }
        let wide = way.tags.highway.as_deref() == Some("motorway");
        out.push(BridgeSpec {
            id: format!("osm-way-{}", way.id),
            name: way
                .tags
                .name
                .unwrap_or_else(|| format!("Viaduct {}", way.id)),
            style: BridgeStyle::Viaduct,
            material: BridgeMaterial::Concrete,
            centerline,
            deck_width_m: if wide { 20.0 } else { 14.0 },
            deck_thickness_m: 2.6,
            deck_clearance_m: 12.0,
            approach_elev_m: 8.5,
            tower_fractions: Vec::new(),
            tower_height_m: 0.0,
            tower_width_m: 0.0,
            cable_sag_m: 0.0,
        });
    }
    Some(out)
}

fn read_cache_if_present(cache: &HttpCache, rel: &str) -> Option<Vec<u8>> {
    let path = cache.root().join("bridges").join(rel);
    std::fs::read(path).ok()
}

fn write_cache(cache: &HttpCache, rel: &str, bytes: &[u8]) -> Result<(), std::io::Error> {
    let path = cache.root().join("bridges").join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)
}

fn urlencoded(s: &str) -> String {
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

fn approx_len_m(pts: &[LonLat]) -> f64 {
    let mut total = 0.0;
    for win in pts.windows(2) {
        if let [a, b] = win {
            let mid_lat = (a.lat + b.lat) * 0.5;
            let dx = (b.lon - a.lon) * 111_320.0 * mid_lat.to_radians().cos().abs().max(0.1);
            let dy = (b.lat - a.lat) * 110_574.0;
            total += dx.hypot(dy);
        }
    }
    total
}
