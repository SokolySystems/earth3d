//! Schema-v2 `manifest.json` assembly for `build-region`.

use earth3d_core::{
    ArtifactKind, ArtifactRecord, BuildingRecord, GeoBbox, RegionManifest, RegionStats,
    SourceProvenance, ViewerHints,
};
use earth3d_pack::{PmtilesBuildStats, Tiles3dBuildStats};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Everything the manifest records about one region build.
pub(super) struct ManifestInputs<'a> {
    pub region_id: &'a str,
    pub bbox: GeoBbox,
    pub sources: Vec<SourceProvenance>,
    pub fused: &'a [BuildingRecord],
    pub airport_clipped: usize,
    pub pm_stats: &'a PmtilesBuildStats,
    pub tz_stats: &'a Tiles3dBuildStats,
    pub ml_size: u64,
    pub ml_sha: String,
    pub viewer: ViewerHints,
}

/// Attribution naming only providers whose data (or imagery shown by the viewer) is used.
pub(super) fn attribution_for(sources: &[SourceProvenance], viewer: &ViewerHints) -> String {
    let mut parts: Vec<String> = vec![
        "Overture Maps Foundation".to_string(),
        "OpenStreetMap contributors".to_string(),
    ];
    if sources.iter().any(|s| s.source.starts_with("nyc-")) {
        parts.push("NYC Open Data".to_string());
    }
    if sources.iter().any(|s| s.source.contains("terrarium")) {
        parts.push("Terrarium DEM (Mapzen / AWS Open Data)".to_string());
    }
    for layer in &viewer.imagery {
        if !parts.contains(&layer.attribution) {
            parts.push(layer.attribution.clone());
        }
    }
    parts.join(", ")
}

fn artifact(kind: ArtifactKind, path: &str, size_bytes: u64, sha256_hex: String) -> ArtifactRecord {
    ArtifactRecord {
        kind,
        path: path.to_string(),
        size_bytes,
        sha256_hex,
        ipfs_cid: None,
    }
}

pub(super) fn build_region_manifest(inp: ManifestInputs<'_>) -> RegionManifest {
    let created_utc = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string());
    let max_height_m = inp.fused.iter().map(|b| b.height_m).fold(0.0_f32, f32::max);
    let bbox = inp.bbox;
    RegionManifest {
        schema_version: 2,
        region_id: inp.region_id.to_string(),
        created_utc,
        license: "AGPL-3.0-or-later AND ODbL-1.0".to_string(),
        attribution: attribution_for(&inp.sources, &inp.viewer),
        bounds: [bbox.min_lon, bbox.min_lat, bbox.max_lon, bbox.max_lat],
        sources: inp.sources,
        artifacts: vec![
            artifact(
                ArtifactKind::Pmtiles,
                "buildings.pmtiles",
                inp.pm_stats.size_bytes,
                inp.pm_stats.sha256_hex.clone(),
            ),
            artifact(
                ArtifactKind::Tileset3tz,
                "buildings.3tz",
                inp.tz_stats.tz_size_bytes,
                inp.tz_stats.tz_sha256_hex.clone(),
            ),
            artifact(
                ArtifactKind::TilesetJson,
                "3dtiles/tileset.json",
                inp.tz_stats.tileset_size_bytes,
                inp.tz_stats.tileset_sha256_hex.clone(),
            ),
            artifact(
                ArtifactKind::MlGroundTruth,
                "ml_ground_truth.jsonl",
                inp.ml_size,
                inp.ml_sha,
            ),
        ],
        stats: RegionStats {
            building_count: inp.fused.len(),
            building_part_count: inp.fused.iter().filter(|b| b.is_part).count(),
            airport_clipped_count: inp.airport_clipped,
            max_height_m,
            pmtiles_tile_count: inp.pm_stats.tile_count,
            tiles3d_glb_count: inp.tz_stats.glb_count,
        },
        viewer: Some(inp.viewer),
    }
}
