//! Globe style over `coverage_regions.geojson`: built regions as filled footprints, candidate
//! presets as hollow outlines.

use serde_json::{Value, json};

const BUILT: &str = "#22d3ee";
const CANDIDATE: &str = "#94a3b8";
const INK: &str = "#070b12";

/// Legacy-syntax filter selecting one feature kind of one state, the form the embedded
/// engine parses for `GeoJSON` sources.
fn only(state: &str, kind: &str) -> Value {
    json!(["all", ["==", "state", state], ["==", "feature_kind", kind]])
}

fn coverage_layer(id: &str, kind: &str, filter: Value, paint: Value) -> Value {
    json!({
        "id": id,
        "type": kind,
        "source": "coverage",
        "source-layer": "_geojson",
        "filter": filter,
        "paint": paint,
    })
}

/// Builds the coverage globe style reading region features from `geojson_url`.
///
/// Built and candidate regions never share a symbol: a built region is a filled footprint
/// with a solid pin, a candidate a dashed outline with a hollow ring.
#[must_use]
pub fn coverage_globe_style(geojson_url: &str) -> Value {
    let layers = vec![
        json!({ "id": "background", "type": "background", "paint": { "background-color": INK } }),
        json!({
            "id": "countries-fill", "type": "fill", "source": "basemap", "source-layer": "countries",
            "paint": { "fill-color": "#121926", "fill-outline-color": "#243248" },
        }),
        json!({
            "id": "geolines", "type": "line", "source": "basemap", "source-layer": "geolines",
            "paint": { "line-color": "#172233", "line-width": 0.7 },
        }),
        coverage_layer(
            "candidate-outline",
            "line",
            only("candidate", "footprint"),
            json!({ "line-color": CANDIDATE, "line-width": 1.2, "line-dasharray": [3, 2] }),
        ),
        coverage_layer(
            "candidate-ring",
            "circle",
            only("candidate", "marker"),
            json!({
                "circle-radius": 5.0,
                "circle-color": INK,
                "circle-stroke-color": CANDIDATE,
                "circle-stroke-width": 1.5,
            }),
        ),
        coverage_layer(
            "built-fill",
            "fill",
            only("built", "footprint"),
            json!({ "fill-color": BUILT, "fill-opacity": 0.35 }),
        ),
        coverage_layer(
            "built-outline",
            "line",
            only("built", "footprint"),
            json!({ "line-color": BUILT, "line-width": 2.2 }),
        ),
        coverage_layer(
            "built-pin",
            "circle",
            only("built", "marker"),
            json!({
                "circle-radius": ["interpolate", ["linear"], ["zoom"], 1, 7.5, 9, 7.5, 11, 0],
                "circle-color": BUILT,
                "circle-stroke-color": INK,
                "circle-stroke-width": 2.0,
            }),
        ),
    ];
    json!({
        "version": 8,
        "name": "earth3d coverage",
        "projection": { "type": "globe" },
        "center": [-38.0, 32.0],
        "zoom": 1.75,
        "pitch": 12.0,
        "bearing": 0.0,
        "sources": {
            "basemap": { "type": "vector", "url": "https://demotiles.maplibre.org/tiles/tiles.json" },
            "coverage": { "type": "geojson", "data": geojson_url },
        },
        "layers": layers,
    })
}
