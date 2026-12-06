//! Style layers over a region's vector tile archive: water, tunnels, roads, bridges, trees
//! and extruded buildings, bottom to top.

use earth3d_core::RegionManifest;
use serde_json::{Value, json};

use super::VECTOR_SOURCE;

/// Ground metres per pixel at zoom 0 on the equator, for 512-pixel tiles.
const EQUATOR_M_PER_PX_Z0: f64 = 78_271.516_964;
/// Zooms at which metre-scaled line widths are pinned; exponential base-2 interpolation
/// between them follows the map scale exactly.
const WIDTH_STOPS: [u8; 7] = [10, 12, 14, 16, 18, 20, 22];

/// `line-width` drawing `width_m` metres at true ground scale at latitude `lat`, widened by
/// `extra_px` and never thinner than `min_px` so the network stays legible when zoomed out.
fn metre_width(width_m: &Value, lat: f64, extra_px: f64, min_px: f64) -> Value {
    let mut expr = vec![
        json!("interpolate"),
        json!(["exponential", 2]),
        json!(["zoom"]),
    ];
    for zoom in WIDTH_STOPS {
        let px_per_m = f64::from(1_u32 << zoom) / (EQUATOR_M_PER_PX_Z0 * lat.to_radians().cos());
        let px_per_m = (px_per_m * 1e6).round() / 1e6;
        expr.push(json!(zoom));
        expr.push(json!([
            "max",
            min_px,
            ["+", extra_px, ["*", width_m, px_per_m]]
        ]));
    }
    Value::Array(expr)
}

fn width_attr() -> Value {
    json!(["coalesce", ["get", "width_m"], 4])
}

fn layer(id: &str, kind: &str, source_layer: &str) -> Value {
    json!({ "id": id, "type": kind, "source": VECTOR_SOURCE, "source-layer": source_layer })
}

fn with(mut layer: Value, entries: Value) -> Value {
    if let (Some(target), Value::Object(extra)) = (layer.as_object_mut(), entries) {
        target.extend(extra);
    }
    layer
}

fn water() -> Value {
    with(
        layer("water", "fill", "water"),
        json!({
            "paint": {
                "fill-color": ["match", ["get", "class"], "ocean", "#1f4e6b", "river", "#24566f", "#2a6078"],
                "fill-opacity": 0.55,
            },
        }),
    )
}

fn tunnels(lat: f64) -> Value {
    with(
        layer("tunnels", "line", "tunnels"),
        json!({
            "minzoom": 12,
            "layout": { "line-cap": "butt", "line-join": "round" },
            "paint": {
                "line-color": "#f4d58d",
                "line-opacity": 0.55,
                "line-dasharray": [2, 1.5],
                "line-width": metre_width(&width_attr(), lat, 0.0, 1.0),
            },
        }),
    )
}

/// Paving tone: tagged carriageways darken with their lane count, untagged ones keep one
/// lighter tone, so the share of lanes known from the source is visible on the map.
fn road_colour() -> Value {
    json!([
        "match",
        ["get", "class"],
        "pedestrian",
        "#b9b1a2",
        "rail",
        "#5d5148",
        [
            "case",
            ["==", ["get", "lanes_tagged"], true],
            [
                "interpolate",
                ["linear"],
                ["get", "lanes"],
                1,
                "#59616d",
                4,
                "#3b414a",
                8,
                "#22262c"
            ],
            "#7b8591"
        ]
    ])
}

/// Casing, paving and centre line for the roads matching `on_bridge`.
fn road_group(suffix: &str, on_bridge: bool, lat: f64) -> Vec<Value> {
    let side = json!(["==", ["get", "bridge"], on_bridge]);
    let round = json!({ "line-cap": "round", "line-join": "round" });
    vec![
        with(
            layer(&format!("roads-casing{suffix}"), "line", "roads"),
            json!({
                "filter": side,
                "layout": round,
                "paint": {
                    "line-color": if on_bridge { "#e7e2d6" } else { "#14171c" },
                    "line-width": metre_width(&width_attr(), lat, 2.0, 1.0),
                },
            }),
        ),
        with(
            layer(&format!("roads{suffix}"), "line", "roads"),
            json!({
                "filter": side,
                "layout": round,
                "paint": {
                    "line-color": road_colour(),
                    "line-width": metre_width(&width_attr(), lat, 0.0, 0.6),
                },
            }),
        ),
        with(
            layer(&format!("roads-centre{suffix}"), "line", "roads"),
            json!({
                "minzoom": 15,
                "filter": ["all",
                    side,
                    ["==", ["get", "oneway"], false],
                    [">=", ["get", "lanes"], 2],
                    ["!=", ["get", "class"], "pedestrian"],
                    ["!=", ["get", "class"], "rail"]
                ],
                "paint": {
                    "line-color": "#e3c44f",
                    "line-width": metre_width(&json!(0.3), lat, 0.0, 0.5),
                },
            }),
        ),
    ]
}

fn bridges(lat: f64) -> Value {
    with(
        layer("bridges", "line", "bridges"),
        json!({
            "layout": { "line-cap": "butt", "line-join": "round" },
            "paint": {
                "line-color": ["match", ["get", "material"], "stone", "#8a7e6c", "steel", "#546474", "#7a7872"],
                "line-width": metre_width(&width_attr(), lat, 3.0, 1.5),
            },
        }),
    )
}

fn tunnel_portals() -> Value {
    with(
        layer("tunnel-portals", "circle", "tunnel_portals"),
        json!({
            "minzoom": 13,
            "paint": {
                "circle-radius": ["interpolate", ["linear"], ["zoom"], 13, 2.5, 18, 9],
                "circle-color": "#f4d58d",
                "circle-stroke-color": "#14171c",
                "circle-stroke-width": 1.5,
            },
        }),
    )
}

fn trees() -> Value {
    with(
        layer("trees", "circle", "trees"),
        json!({
            "minzoom": 14,
            "paint": {
                "circle-radius": ["interpolate", ["exponential", 2], ["zoom"], 14, 1.2, 20, 60],
                "circle-color": "#2f6b3a",
                "circle-opacity": 0.75,
            },
        }),
    )
}

fn buildings() -> Value {
    with(
        layer("buildings", "fill-extrusion", "buildings"),
        json!({
            "paint": {
                "fill-extrusion-color": ["to-color", ["get", "facade_rgb"], "#9aa4b2"],
                "fill-extrusion-height": ["coalesce", ["get", "height"], 10],
                "fill-extrusion-base": ["coalesce", ["get", "min_height"], 0],
                "fill-extrusion-vertical-gradient": true,
                "fill-extrusion-opacity": 1.0,
            },
        }),
    )
}

/// Style layers for the vector layers `manifest` lists, bottom to top: bridge decks and the
/// roads on them are drawn above ground roads.
pub(super) fn vector_layers(manifest: &RegionManifest, lat: f64) -> Vec<Value> {
    let has = |id: &str| manifest.has_vector_layer(id);
    // A manifest without a layer list describes an archive holding only buildings.
    let has_buildings = has("buildings") || manifest.vector_layers.is_empty();
    let mut out = Vec::new();
    if has("water") {
        out.push(water());
    }
    if has("tunnels") {
        out.push(tunnels(lat));
    }
    if has("roads") {
        out.extend(road_group("", false, lat));
    }
    if has("trees") {
        out.push(trees());
    }
    if has("bridges") {
        out.push(bridges(lat));
    }
    if has("roads") {
        out.extend(road_group("-bridge", true, lat));
    }
    if has("tunnel_portals") {
        out.push(tunnel_portals());
    }
    if has_buildings {
        out.push(buildings());
    }
    out
}
