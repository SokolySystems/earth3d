//! `MapLibre` style documents generated from build outputs: one per built region, derived
//! from its manifest, and the coverage globe.
//!
//! Region styles use only the `MapLibre` Style Specification, so any engine implementing it
//! can load them; a URL inside a style is absolute, or relative to the style document.

mod coverage;
mod layers;

use earth3d_core::{GeoBbox, ViewerHints};
use earth3d_core::{ImageryLayer, RegionManifest, imagery_layers_for_bbox};
use serde_json::{Map, Value, json};

pub use coverage::coverage_globe_style;

/// Terrarium-encoded elevation tiles (Mapzen / AWS Open Data), global.
const TERRARIUM_TILES: &str =
    "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png";
/// Deepest terrain zoom requested; the viewer drapes roads on the same level.
const TERRAIN_MAX_ZOOM: u8 = 13;
/// Source id of the region's vector tile archive.
pub(crate) const VECTOR_SOURCE: &str = "earth3d";
const TERRAIN_SOURCE: &str = "terrain";

/// Imagery the style draws: the layers the build verified, else the registry entries
/// covering the bounds.
fn imagery_for(manifest: &RegionManifest) -> Vec<ImageryLayer> {
    if let Some(ViewerHints { imagery, .. }) = &manifest.viewer {
        return imagery.clone();
    }
    let [w, s, e, n] = manifest.bounds;
    GeoBbox::new(w, s, e, n)
        .map(imagery_layers_for_bbox)
        .unwrap_or_default()
}

fn imagery_source_id(layer: &ImageryLayer) -> String {
    format!("imagery-{}", layer.id)
}

/// Zoom at which the longer side of `bounds` spans about a thousand pixels of 512-pixel tiles,
/// so the region fills most of a typical embed.
fn fit_zoom(bounds: [f64; 4]) -> f64 {
    let [w, s, e, n] = bounds;
    let mid_lat = ((s + n) * 0.5).to_radians();
    let span = (e - w).max((n - s) / mid_lat.cos().max(0.05)).max(1e-4);
    ((360.0 / span).log2() + 1.0).clamp(2.0, 17.0)
}

/// Compass bearing of the build's default camera preset, so the map opens on the same side
/// of the region as the 3D Tiles viewer.
fn default_bearing(manifest: &RegionManifest) -> f64 {
    let Some(preset) = manifest.viewer.as_ref().and_then(|v| v.presets.first()) else {
        return 0.0;
    };
    let lat = preset.target[1].to_radians();
    let east = (preset.target[0] - preset.camera[0]) * lat.cos();
    let north = preset.target[1] - preset.camera[1];
    if east.abs() < 1e-9 && north.abs() < 1e-9 {
        return 0.0;
    }
    (east.atan2(north).to_degrees() * 10.0).round() / 10.0
}

fn sources(manifest: &RegionManifest, imagery: &[ImageryLayer], pmtiles_url: &str) -> Value {
    let mut sources = Map::new();
    for layer in imagery {
        let mut source = json!({
            "type": "raster",
            "tiles": [layer.url_template],
            "tileSize": 256,
            "minzoom": layer.min_zoom,
            "maxzoom": layer.max_zoom,
            "attribution": layer.attribution,
        });
        if let (Some(bounds), Some(obj)) = (layer.bounds, source.as_object_mut()) {
            obj.insert("bounds".to_string(), json!(bounds));
        }
        sources.insert(imagery_source_id(layer), source);
    }
    sources.insert(
        TERRAIN_SOURCE.to_string(),
        json!({
            "type": "raster-dem",
            "encoding": "terrarium",
            "tiles": [TERRARIUM_TILES],
            "tileSize": 256,
            "maxzoom": TERRAIN_MAX_ZOOM,
            "attribution": "Terrarium DEM (Mapzen / AWS Open Data)",
        }),
    );
    sources.insert(
        VECTOR_SOURCE.to_string(),
        json!({
            "type": "vector",
            "url": format!("pmtiles://{pmtiles_url}"),
            "attribution": manifest.attribution,
        }),
    );
    Value::Object(sources)
}

/// Builds the `MapLibre` style of one built region from its manifest.
///
/// Imagery comes from the layers the build verified, terrain and hillshade from Terrarium
/// tiles, and one style layer group is emitted per vector layer the manifest lists, so a
/// region without roads gets no road layers. `pmtiles_url` is the archive's URL, absolute or
/// relative to where the style document is served.
#[must_use]
pub fn region_style(manifest: &RegionManifest, pmtiles_url: &str) -> Value {
    let imagery = imagery_for(manifest);
    let [w, s, e, n] = manifest.bounds;
    let mid_lat = (s + n) * 0.5;

    let mut style_layers = vec![json!({
        "id": "background",
        "type": "background",
        "paint": { "background-color": "#1d2a3a" },
    })];
    for layer in &imagery {
        style_layers.push(json!({
            "id": imagery_source_id(layer),
            "type": "raster",
            "source": imagery_source_id(layer),
            "paint": { "raster-opacity": 1.0 },
        }));
    }
    style_layers.push(json!({
        "id": "hillshade",
        "type": "hillshade",
        "source": TERRAIN_SOURCE,
        "paint": { "hillshade-shadow-color": "#1b2430", "hillshade-exaggeration": 0.2 },
    }));
    style_layers.extend(layers::vector_layers(manifest, mid_lat));

    json!({
        "version": 8,
        "name": format!("earth3d {}", manifest.region_id),
        "metadata": {
            "earth3d:region": manifest.region_id,
            "earth3d:created_utc": manifest.created_utc,
            "earth3d:vector_layers": manifest.vector_layers.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        },
        "center": [(w + e) * 0.5, mid_lat],
        "zoom": (fit_zoom(manifest.bounds) * 100.0).round() / 100.0,
        "pitch": 55,
        "bearing": default_bearing(manifest),
        "sources": sources(manifest, &imagery, pmtiles_url),
        "terrain": { "source": TERRAIN_SOURCE, "exaggeration": 1.0 },
        "sky": {
            "sky-color": "#6aa8e2",
            "horizon-color": "#dbe9f6",
            "fog-color": "#c8d9e8",
            "fog-ground-blend": 0.65,
            "horizon-fog-blend": 0.85,
            "sky-horizon-blend": 0.7,
            "atmosphere-blend": 0.75,
        },
        "light": {
            "anchor": "map",
            "color": "#fff5e4",
            "intensity": 0.45,
            "position": [1.35, 215, 36],
        },
        "layers": style_layers,
    })
}

#[cfg(test)]
mod tests;
