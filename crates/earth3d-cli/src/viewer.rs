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
  <meta charset="utf-8" />
  <title>earth3d — {region}</title>
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <link href="https://unpkg.com/maplibre-gl@4.7.1/dist/maplibre-gl.css" rel="stylesheet" />
  <script src="https://unpkg.com/maplibre-gl@4.7.1/dist/maplibre-gl.js"></script>
  <script src="https://unpkg.com/pmtiles@3.2.0/dist/pmtiles.js"></script>
  <style>
    html, body, #map {{ margin: 0; padding: 0; width: 100%; height: 100%; font-family: system-ui, sans-serif; }}
    #hud {{ position: absolute; top: 12px; left: 12px; background: rgba(15,20,28,0.88); color: #f0f4f8; padding: 12px 16px; border-radius: 8px; max-width: 340px; font-size: 13px; line-height: 1.45; }}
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
      container: "map",
      center: [{center_lon:.6}, {center_lat:.6}],
      zoom: 14.2,
      pitch: 58,
      bearing: -24,
      style: {{
        version: 8,
        sources: {{
          buildings: {{ type: "vector", url: "pmtiles://./buildings.pmtiles" }}
        }},
        layers: [
          {{ id: "bg", type: "background", paint: {{ "background-color": "#10161e" }} }},
          {{
            id: "earth3d-buildings",
            type: "fill-extrusion",
            source: "buildings",
            "source-layer": "buildings",
            paint: {{
              "fill-extrusion-color": ["coalesce", ["get", "roof_rgb"], "#8c929c"],
              "fill-extrusion-height": ["coalesce", ["get", "height"], 10],
              "fill-extrusion-base": ["coalesce", ["get", "min_height"], 0],
              "fill-extrusion-opacity": 0.94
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
