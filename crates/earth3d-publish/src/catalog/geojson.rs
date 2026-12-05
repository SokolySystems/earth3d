//! Catalog regions as `GeoJSON` for the coverage globe.

use earth3d_core::pack_catalog::{
    GlobalPackCatalog, PackCatalogEntry, RegionState, level_code_str,
};
use serde_json::{Value, json};

fn properties(entry: &PackCatalogEntry, feature_kind: &str) -> Value {
    let state = match entry.state {
        RegionState::Built => "built",
        RegionState::Candidate => "candidate",
    };
    let mut props = json!({
        "id": entry.id,
        "name": entry.name,
        "state": state,
        "feature_kind": feature_kind,
    });
    let Some(map) = props.as_object_mut() else {
        return props;
    };
    if let Some(built) = &entry.built {
        map.insert("building_count".to_string(), json!(built.building_count));
        map.insert("served_bytes".to_string(), json!(built.served_bytes()));
    }
    if let Some(candidate) = &entry.candidate {
        map.insert(
            "level_code".to_string(),
            json!(level_code_str(candidate.level)),
        );
    }
    props
}

/// Encodes every catalog region as two features: its footprint polygon (the clip ring or
/// bounds of a built pack, the preset rectangle of a candidate) and a marker point, each
/// tagged with `state` (`built` / `candidate`) and `feature_kind` (`footprint` / `marker`).
#[must_use]
pub fn coverage_regions_geojson(catalog: &GlobalPackCatalog) -> Value {
    let features: Vec<Value> = catalog
        .entries
        .iter()
        .flat_map(|entry| {
            [
                json!({
                    "type": "Feature",
                    "geometry": { "type": "Polygon", "coordinates": [entry.footprint] },
                    "properties": properties(entry, "footprint"),
                }),
                json!({
                    "type": "Feature",
                    "geometry": { "type": "Point", "coordinates": entry.center },
                    "properties": properties(entry, "marker"),
                }),
            ]
        })
        .collect();
    json!({ "type": "FeatureCollection", "features": features })
}
