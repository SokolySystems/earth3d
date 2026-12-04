//! Generates a self-contained local MapLibre GL JS + PMTiles 3D building viewer (`viewer.html`).

use std::fs;
use std::path::Path;

use earth3d_core::RegionManifest;

use crate::error::CliError;

/// Writes `dist_dir/viewer.html` to inspect the compiled 3D `buildings.pmtiles` in a browser.
pub fn write_viewer_html(dist_dir: &Path, manifest: &RegionManifest) -> Result<(), CliError> {
    let center_lon = 0.5 * (manifest.bounds[0] + manifest.bounds[2]);
    let center_lat = 0.5 * (manifest.bounds[1] + manifest.bounds[3]);
    let html = format!(
        r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" /><meta name="viewport" content="width=device-width, initial-scale=1.0" /><meta name="color-scheme" content="dark" />
  <title>earth3d — {region}</title>
  <link href="https://unpkg.com/maplibre-gl@4.7.1/dist/maplibre-gl.css" rel="stylesheet" />
  <script src="https://unpkg.com/maplibre-gl@4.7.1/dist/maplibre-gl.js"></script>
  <script src="https://unpkg.com/pmtiles@3.2.0/dist/pmtiles.js"></script>
  <style>
    :root {{ color-scheme: dark; }}
    html, body, #map {{ margin: 0; padding: 0; width: 100%; height: 100%; font-family: system-ui, sans-serif; background: #0f141d; }}
    #hud {{ position: absolute; top: 12px; left: 12px; background: rgba(15,20,28,0.88); color: #f0f4f8; padding: 12px 16px; border-radius: 8px; max-width: 350px; font-size: 13px; line-height: 1.45; }}
    #hud h1 {{ margin: 0 0 6px; font-size: 15px; }}
  </style>
</head>
<body>
  <div id="map"></div>
  <div id="hud">
    <h1>earth3d: {region}</h1>
    <div>Buildings: <b>{count}</b> (Parts: {parts}, Max Height: {max_h:.1} m)</div>
    <div>Airport Clipped: {clipped} | PMTiles: {pm_tiles} | 3D GLBs: {glbs}</div>
    <div style="margin-top:6px; opacity:0.8; font-size:11px;">{attr}</div>
  </div>
  <script>
    const protocol = new pmtiles.Protocol();
    maplibregl.addProtocol("pmtiles", protocol.tile);
    const map = new maplibregl.Map({{
      container: "map", center: [{center_lon:.6}, {center_lat:.6}], zoom: 14.3, pitch: 60, bearing: -26,
      style: {{
        version: 8,
        sources: {{
          aerial: {{ type: "raster", tiles: ["https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer/tile/{{z}}/{{y}}/{{x}}"], tileSize: 256, maxzoom: 16 }},
          terrainSource: {{ type: "raster-dem", encoding: "terrarium", tiles: ["https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{{z}}/{{x}}/{{y}}.png"], tileSize: 256, maxzoom: 12 }},
          buildings: {{ type: "vector", url: "pmtiles://./buildings.pmtiles" }}
        }},
        terrain: {{ source: "terrainSource", exaggeration: 1.0 }},
        light: {{ anchor: "map", color: "#fff5e4", intensity: 0.45, position: [1.35, 215, 36] }},
        layers: [
          {{ id: "bg", type: "background", paint: {{ "background-color": "#162231" }} }},
          {{ id: "aerial", type: "raster", source: "aerial" }},
          {{
            id: "earth3d-buildings", type: "fill-extrusion", source: "buildings", "source-layer": "buildings",
            paint: {{
              "fill-extrusion-vertical-gradient": true,
              "fill-extrusion-color": ["to-color", ["coalesce", ["get", "facade_rgb"], ["get", "roof_rgb"]], "#9aa4b2"],
              "fill-extrusion-height": ["coalesce", ["get", "height"], 10],
              "fill-extrusion-base": ["coalesce", ["get", "min_height"], 0],
              "fill-extrusion-opacity": 1.0
            }}
          }}
        ]
      }}
    }});
  </script>
</body>
</html>
"##,
        region = manifest.region_id,
        count = manifest.stats.building_count,
        parts = manifest.stats.building_part_count,
        max_h = manifest.stats.max_height_m,
        clipped = manifest.stats.airport_clipped_count,
        pm_tiles = manifest.stats.pmtiles_tile_count,
        glbs = manifest.stats.tiles3d_glb_count,
        attr = manifest.attribution,
    );
    let path = dist_dir.join("viewer.html");
    fs::write(&path, html).map_err(|source| CliError::Io { path, source })
}
