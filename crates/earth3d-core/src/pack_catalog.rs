//! S3/R2 global streaming catalog and EFB offline pack metadata (`no_std` + `alloc`).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::coverage::ReadinessLevel;

/// Download and streaming URLs for one regional pack in an S3/R2 bucket or GitHub Pages tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackUrls {
    /// Relative or absolute URL to `manifest.json`.
    pub manifest: String,
    /// Relative or absolute URL to `buildings.pmtiles`, if built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pmtiles: Option<String>,
    /// Relative or absolute URL to `3dtiles/tileset.json`, if built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tileset_3d: Option<String>,
    /// Relative or absolute URL to the single-file `.3tz` offline archive, if built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_3tz: Option<String>,
    /// Relative or absolute URL to `trees.json` canopy instances, if built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trees: Option<String>,
}

/// Offline availability state for a client EFB pack cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfflinePackStatus {
    /// Not cached offline; available on demand via S3/CDN streaming or download.
    NotDownloaded,
    /// Currently downloading and hashing pack artifacts.
    Downloading,
    /// Cached offline with matching SHA-256 verification.
    VerifiedReady,
    /// Remote catalog digest differs from cached pack; update available.
    UpdateAvailable,
}

/// Machine-readable S3/R2 catalog record for one coverage region.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PackCatalogEntry {
    /// Unique region slug matching `--region <id>` and `manifest.region_id`.
    pub id: String,
    /// Human-readable metro or corridor title.
    pub name: String,
    /// Country or territory name.
    pub country: String,
    /// Continent grouping.
    pub continent: String,
    /// Open-data readiness tier (`L0`..`L4`).
    pub level: ReadinessLevel,
    /// Human-readable pipeline status (`"Live Deployed"`, `"Built Ready"`, `"Source Indexed"`).
    pub status: String,
    /// Marker center `[lon, lat]` in WGS-84 degrees.
    pub center: [f64; 2],
    /// Bounding box `[min_lon, min_lat, max_lon, max_lat]`.
    pub bbox: [f64; 4],
    /// Whether compiled 3D artifacts are present and downloadable now.
    pub downloadable: bool,
    /// Fused building volume count (`0` if not yet compiled in this bucket).
    pub building_count: usize,
    /// Tallest structure height in meters (`0.0` if not yet compiled).
    pub max_height_m: f32,
    /// Total uncompressed `3dtiles/` payload bytes (`0` if uncompiled).
    pub tileset_size_bytes: u64,
    /// `buildings.pmtiles` byte length (`0` if absent).
    pub pmtiles_size_bytes: u64,
    /// Single-file `.3tz` archive byte length (`0` if absent).
    pub tz_size_bytes: u64,
    /// Lowercase SHA-256 digest of `buildings.pmtiles`, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pmtiles_sha256: Option<String>,
    /// Lowercase SHA-256 digest of `.3tz` archive, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz_sha256: Option<String>,
    /// Streaming and offline pack artifact URLs.
    pub urls: PackUrls,
    /// Reproducible `earth3d` CLI build command for any operator or CI runner.
    pub cli_command: String,
    /// Primary 3D building provenance string.
    pub building_sources: String,
    /// Aerial / satellite basemap source string.
    pub aerial_source: String,
    /// Bridges and tunnel infrastructure source string.
    pub bridge_source: String,
    /// Composite open license summary.
    pub license: String,
}

/// Top-level S3/R2 global pack index emitted as `data/catalog.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlobalPackCatalog {
    /// Schema version (`1`).
    pub schema_version: u8,
    /// Generation timestamp in RFC-3339 UTC.
    pub generated_utc: String,
    /// Base URL prefix used to form artifact URLs (`"."` or `"https://..."`).
    pub base_url: String,
    /// Sorted list of regions across all readiness tiers.
    pub entries: Vec<PackCatalogEntry>,
}

/// Returns the compact tier code `"L0"`..`"L4"` for a [`ReadinessLevel`].
#[must_use]
pub const fn level_code_str(level: ReadinessLevel) -> &'static str {
    match level {
        ReadinessLevel::L0SparseUnverified => "L0",
        ReadinessLevel::L1GlobalBaseline => "L1",
        ReadinessLevel::L2RegionalHighRes => "L2",
        ReadinessLevel::L3OpenLod2Ready => "L3",
        ReadinessLevel::L4PhotorealLod2 => "L4",
    }
}

fn push_json_escaped(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_entry_props(out: &mut String, entry: &PackCatalogEntry, size_mb: f64, kind: &str) {
    out.push_str("\"properties\":{\"id\":");
    push_json_escaped(out, &entry.id);
    out.push_str(",\"name\":");
    push_json_escaped(out, &entry.name);
    out.push_str(",\"country\":");
    push_json_escaped(out, &entry.country);
    out.push_str(",\"level_code\":");
    push_json_escaped(out, level_code_str(entry.level));
    out.push_str(",\"color\":");
    push_json_escaped(out, entry.level.color_hex());
    out.push_str(",\"downloadable\":");
    out.push_str(if entry.downloadable { "true" } else { "false" });
    out.push_str(&format!(
        ",\"building_count\":{},\"size_mb\":{:.1},\"feature_kind\":",
        entry.building_count, size_mb
    ));
    push_json_escaped(out, kind);
    out.push_str(",\"status\":");
    push_json_escaped(out, &entry.status);
    out.push('}');
}

/// Encodes all catalog entries as a GeoJSON `FeatureCollection` (`Polygon` bbox + `Point` markers)
/// for consumption by the `maplibre-rs-experimental` WASM globe.
#[must_use]
pub fn coverage_regions_geojson(catalog: &GlobalPackCatalog) -> String {
    let mut out = String::with_capacity(catalog.entries.len().saturating_mul(640).max(256));
    out.push_str("{\"type\":\"FeatureCollection\",\"features\":[");
    let mut first = true;
    for entry in &catalog.entries {
        let total_bytes = entry
            .tz_size_bytes
            .max(entry.tileset_size_bytes)
            .saturating_add(entry.pmtiles_size_bytes);
        let size_mb = (total_bytes as f64) / 1_048_576.0;
        let [w, s, e, n] = entry.bbox;

        if !first {
            out.push(',');
        }
        first = false;
        out.push_str("{\"type\":\"Feature\",\"geometry\":{\"type\":\"Polygon\",\"coordinates\":[[");
        out.push_str(&format!(
            "[{w:.5},{s:.5}],[{e:.5},{s:.5}],[{e:.5},{n:.5}],[{w:.5},{n:.5}],[{w:.5},{s:.5}]]]"
        ));
        out.push_str("},");
        push_entry_props(&mut out, entry, size_mb, "bbox");
        out.push('}');

        out.push_str(",{\"type\":\"Feature\",\"geometry\":{\"type\":\"Point\",\"coordinates\":[");
        out.push_str(&format!("{:.5},{:.5}]}}", entry.center[0], entry.center[1]));
        out.push(',');
        push_entry_props(&mut out, entry, size_mb, "marker");
        out.push('}');
    }
    out.push_str("]}");
    out
}

/// Builds a `maplibre-rs-experimental` v8 globe stylesheet referencing `geojson_url`.
///
/// Uses explicit per-tier filter layers matching `globe_picker/style.rs` so `maplibre-rs`
/// parses vector continents and categorical region tiers reliably in WASM.
#[must_use]
pub fn coverage_globe_style_json(geojson_url: &str) -> String {
    let escaped_url = {
        let mut s = String::new();
        push_json_escaped(&mut s, geojson_url);
        s
    };
    let tiers = [
        ("L0", "#64748b", 0.14_f32, 5.5_f32),
        ("L1", "#eab308", 0.16_f32, 6.0_f32),
        ("L2", "#38bdf8", 0.22_f32, 6.5_f32),
        ("L3", "#22c55e", 0.24_f32, 7.0_f32),
        ("L4", "#00ffff", 0.30_f32, 8.5_f32),
    ];

    let mut layers = String::from(
        "[{\"id\":\"background\",\"type\":\"background\",\"paint\":{\"background-color\":\"#070b12\"}},\
         {\"id\":\"countries-fill\",\"type\":\"fill\",\"source\":\"basemap\",\"source-layer\":\"countries\",\
         \"paint\":{\"fill-color\":\"#121926\",\"fill-outline-color\":\"#243248\"}},\
         {\"id\":\"geolines\",\"type\":\"line\",\"source\":\"basemap\",\"source-layer\":\"geolines\",\
         \"paint\":{\"line-color\":\"#172233\",\"line-width\":0.7}}",
    );

    for &(code, color, fill_alpha, radius) in &tiers {
        layers.push_str(&format!(
            ",{{\"id\":\"coverage-fill-{code}\",\"type\":\"fill\",\"source\":\"coverage\",\"source-layer\":\"_geojson\",\
             \"filter\":[\"all\",[\"==\",\"feature_kind\",\"bbox\"],[\"==\",\"level_code\",\"{code}\"]],\
             \"paint\":{{\"fill-color\":\"{color}\",\"fill-opacity\":{fill_alpha}}}}},\
             {{\"id\":\"coverage-line-{code}\",\"type\":\"line\",\"source\":\"coverage\",\"source-layer\":\"_geojson\",\
             \"filter\":[\"all\",[\"==\",\"feature_kind\",\"bbox\"],[\"==\",\"level_code\",\"{code}\"]],\
             \"paint\":{{\"line-color\":\"{color}\",\"line-width\":1.8}}}},\
             {{\"id\":\"coverage-pin-{code}\",\"type\":\"circle\",\"source\":\"coverage\",\"source-layer\":\"_geojson\",\
             \"filter\":[\"all\",[\"==\",\"feature_kind\",\"marker\"],[\"==\",\"level_code\",\"{code}\"]],\
             \"paint\":{{\"circle-radius\":{radius},\"circle-color\":\"{color}\",\
             \"circle-stroke-color\":\"#070b12\",\"circle-stroke-width\":1.5}}}}"
        ));
    }
    layers.push(']');

    format!(
        "{{\"version\":8,\"name\":\"earth3d EFB Coverage Globe\",\
         \"projection\":{{\"type\":\"globe\"}},\
         \"center\":[-38.0,32.0],\"zoom\":1.75,\"pitch\":12.0,\"bearing\":0.0,\
         \"sources\":{{\"basemap\":{{\"type\":\"vector\",\
         \"url\":\"https://demotiles.maplibre.org/tiles/tiles.json\"}},\
         \"coverage\":{{\"type\":\"geojson\",\"data\":{escaped_url}}}}},\
         \"layers\":{layers}}}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;
    use alloc::vec;

    #[test]
    fn geojson_and_globe_style_encode_cleanly() {
        let catalog = GlobalPackCatalog {
            schema_version: 1,
            generated_utc: "2026-12-04T00:00:00Z".to_string(),
            base_url: ".".to_string(),
            entries: vec![PackCatalogEntry {
                id: "nyc-manhattan".to_string(),
                name: "Whole Manhattan \"Core\"".to_string(),
                country: "United States".to_string(),
                continent: "North America".to_string(),
                level: ReadinessLevel::L4PhotorealLod2,
                status: "Live Deployed".to_string(),
                center: [-73.968, 40.786],
                bbox: [-74.028, 40.692, -73.908, 40.880],
                downloadable: true,
                building_count: 50_000,
                max_height_m: 541.3,
                tileset_size_bytes: 180_000_000,
                pmtiles_size_bytes: 4_000_000,
                tz_size_bytes: 185_000_000,
                pmtiles_sha256: Some("abc".to_string()),
                tz_sha256: Some("def".to_string()),
                urls: PackUrls {
                    manifest: "./nyc-manhattan/manifest.json".to_string(),
                    pmtiles: Some("./nyc-manhattan/buildings.pmtiles".to_string()),
                    tileset_3d: Some("./nyc-manhattan/3dtiles/tileset.json".to_string()),
                    archive_3tz: Some("./nyc-manhattan/nyc-manhattan.3tz".to_string()),
                    trees: Some("./nyc-manhattan/trees.json".to_string()),
                },
                cli_command: "earth3d build-region --region nyc-manhattan".to_string(),
                building_sources: "CityGML + Overture".to_string(),
                aerial_source: "NYC 2024".to_string(),
                bridge_source: "7 Bridges".to_string(),
                license: "ODbL-1.0".to_string(),
            }],
        };

        let gj = coverage_regions_geojson(&catalog);
        assert!(gj.contains("\"FeatureCollection\""));
        assert!(gj.contains("Whole Manhattan \\\"Core\\\""));
        assert!(gj.contains("\"level_code\":\"L4\""));
        assert!(gj.contains("\"feature_kind\":\"bbox\""));
        assert!(gj.contains("\"feature_kind\":\"marker\""));

        let style = coverage_globe_style_json("data/coverage_regions.geojson");
        assert!(style.contains("\"projection\":{\"type\":\"globe\"}"));
        assert!(style.contains("\"coverage-pin-L4\""));
        assert!(style.contains("\"source-layer\":\"_geojson\""));
    }
}
