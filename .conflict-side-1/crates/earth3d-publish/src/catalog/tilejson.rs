//! `TileJSON` 3.0.0 description of a region's vector tile archive, for clients that read
//! layer names and attributes without opening the archive or the manifest.

use earth3d_core::RegionManifest;
use serde_json::{Map, Value, json};

/// Builds the `TileJSON` of the archive at `pmtiles_url` (absolute, or relative to where the
/// document is served) from the region's manifest.
///
/// The archive is one file read with HTTP range requests, so `tiles` holds the
/// `pmtiles://<archive>/{z}/{x}/{y}` template the `PMTiles` protocol handlers of `MapLibre`
/// clients resolve; `pmtiles` repeats the plain archive URL for every other reader.
#[must_use]
pub fn region_tilejson(manifest: &RegionManifest, pmtiles_url: &str) -> Value {
    let [w, s, e, n] = manifest.bounds;
    let layers = &manifest.vector_layers;
    let minzoom = layers.iter().map(|l| l.minzoom).min().unwrap_or(0);
    let maxzoom = layers.iter().map(|l| l.maxzoom).max().unwrap_or(0);
    let vector_layers: Vec<Value> = layers
        .iter()
        .map(|layer| {
            let fields: Map<String, Value> = layer
                .fields
                .iter()
                .map(|f| (f.name.clone(), json!(f.kind.tilejson_name())))
                .collect();
            json!({
                "id": layer.id,
                "description": layer.description,
                "minzoom": layer.minzoom,
                "maxzoom": layer.maxzoom,
                "fields": fields,
            })
        })
        .collect();
    json!({
        "tilejson": "3.0.0",
        "name": format!("earth3d {}", manifest.region_id),
        "scheme": "xyz",
        "format": "pbf",
        "tiles": [format!("pmtiles://{pmtiles_url}/{{z}}/{{x}}/{{y}}")],
        "pmtiles": pmtiles_url,
        "bounds": [w, s, e, n],
        "center": [(w + e) * 0.5, (s + n) * 0.5, maxzoom],
        "minzoom": minzoom,
        "maxzoom": maxzoom,
        "attribution": manifest.attribution,
        "license": manifest.license,
        "vector_layers": vector_layers,
    })
}
