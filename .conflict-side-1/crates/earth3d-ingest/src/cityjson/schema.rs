//! Serde views of the CityJSON subset the reader consumes.

use std::collections::HashMap;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub(super) struct CityJsonDoc {
    #[serde(default)]
    pub(super) transform: Option<CityTransform>,
    #[serde(default)]
    pub(super) metadata: Option<CityMetadata>,
    #[serde(default)]
    pub(super) vertices: Vec<[f64; 3]>,
    #[serde(rename = "CityObjects", default)]
    pub(super) city_objects: HashMap<String, CityObject>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub(super) struct CityTransform {
    pub(super) scale: [f64; 3],
    pub(super) translate: [f64; 3],
}

#[derive(Debug, Deserialize)]
pub(super) struct CityMetadata {
    #[serde(rename = "referenceSystem", default)]
    pub(super) reference_system: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct CityObject {
    #[serde(rename = "type")]
    pub(super) obj_type: String,
    #[serde(default)]
    pub(super) attributes: serde_json::Value,
    #[serde(default)]
    pub(super) parents: Vec<String>,
    #[serde(default)]
    pub(super) geometry: Vec<CityGeometry>,
}

#[derive(Debug, Deserialize)]
pub(super) struct CityGeometry {
    #[serde(rename = "type")]
    pub(super) geom_type: String,
    #[serde(default)]
    pub(super) lod: serde_json::Value,
    #[serde(default)]
    pub(super) boundaries: serde_json::Value,
    #[serde(default)]
    pub(super) semantics: Option<CitySemantics>,
}

#[derive(Debug, Deserialize)]
pub(super) struct CitySemantics {
    #[serde(default)]
    pub(super) surfaces: Vec<SemanticSurface>,
    #[serde(default)]
    pub(super) values: serde_json::Value,
}

#[derive(Debug, Deserialize)]
pub(super) struct SemanticSurface {
    #[serde(rename = "type")]
    pub(super) surf_type: String,
}
