//! Schema-v2 `manifest.json` assembly for `build-region`.

use earth3d_core::{
    ArtifactKind, ArtifactRecord, BuildInfo, BuildingRecord, GeoBbox, NetworkStats, RegionManifest,
    RegionStats, SourceProvenance, ViewerHints,
};
use earth3d_pack::{PmtilesBuildStats, Tiles3dBuildStats};

use super::vector::MESH_ARCHIVE;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Everything the manifest records about one region build.
pub(super) struct ManifestInputs<'a> {
    pub region_id: &'a str,
    pub bbox: GeoBbox,
    /// `(lon, lat)` ring the build was clipped to; empty when the region is its bbox.
    pub footprint: &'a [(f64, f64)],
    pub sources: Vec<SourceProvenance>,
    pub fused: &'a [BuildingRecord],
    pub airport_clipped: usize,
    pub network: NetworkStats,
    pub pm_stats: &'a PmtilesBuildStats,
    pub mesh_stats: Option<&'a PmtilesBuildStats>,
    pub tz_stats: &'a Tiles3dBuildStats,
    pub ml_size: u64,
    pub ml_sha: String,
    pub viewer: ViewerHints,
}

const OVERTURE: &str = "Overture Maps Foundation";
const OSM: &str = "OpenStreetMap contributors";
const NYC_OPEN_DATA: &str = "City of New York, Office of Technology and Innovation (NYC Open Data)";

/// Credits each provider requires, keyed by the exact provenance component id a reader emits
/// (combined sources such as `osm-overpass+overture-infrastructure` list every component).
/// Local `--cityjson` / `--citygml` files carry their own terms and add nothing here.
const PROVIDER_CREDITS: &[(&str, &[&str])] = &[
    (
        "overture-maps-buildings",
        &[
            OVERTURE,
            OSM,
            "Microsoft Building Footprints",
            "Google Open Buildings",
            "Esri Community Maps",
        ],
    ),
    ("overture-maps-transportation", &[OVERTURE, OSM]),
    ("overture-maps-water", &[OVERTURE, OSM]),
    (
        "overture-maps-landcover-trees",
        &[OVERTURE, OSM, "ESA WorldCover"],
    ),
    ("overture-maps-land-trees", &[OVERTURE, OSM]),
    ("overture-maps-landuse-trees", &[OVERTURE, OSM]),
    ("overture-maps-runways", &[OVERTURE, OSM]),
    ("overture-infrastructure", &[OVERTURE, OSM]),
    ("overture-segments", &[OVERTURE, OSM]),
    ("osm-overpass", &[OSM]),
    ("osm-pbf", &[OSM]),
    ("nyc-opendata-footprints", &[NYC_OPEN_DATA]),
    ("nyc-citygml-3d", &[NYC_OPEN_DATA]),
    ("3dbag", &["\u{a9} 3DBAG by tudelft3d and 3DGI (CC BY 4.0)"]),
    // The PLATEAU site policy asks for the source and, for processed data, a note saying so.
    (
        "plateau",
        &["国土交通省 Project PLATEAU (https://www.mlit.go.jp/plateau/) を加工して作成"],
    ),
];

const TERRARIUM_PREFIX: &str = "aws-terrarium-dem-z";
const TERRARIUM_CREDIT: &str = "Terrarium DEM (Mapzen / AWS Open Data)";

/// Credits for one provenance id.
fn credits_for(source_id: &str) -> Vec<&'static str> {
    source_id
        .split('+')
        .flat_map(|component| {
            if component.starts_with(TERRARIUM_PREFIX) {
                return vec![TERRARIUM_CREDIT];
            }
            PROVIDER_CREDITS
                .iter()
                .find(|(id, _)| *id == component)
                .map(|(_, c)| c.to_vec())
                .unwrap_or_default()
        })
        .collect()
}

/// Attribution line naming exactly the providers whose data was used (in order of first use)
/// plus the imagery the viewer shows, without duplicates.
pub(super) fn attribution_for(sources: &[SourceProvenance], viewer: &ViewerHints) -> String {
    let mut parts: Vec<String> = Vec::new();
    let credits = sources
        .iter()
        .flat_map(|s| credits_for(&s.source))
        .map(str::to_string)
        .chain(viewer.city_model.iter().map(|l| l.attribution.clone()))
        .chain(viewer.imagery.iter().map(|l| l.attribution.clone()));
    for credit in credits {
        if !credit.is_empty() && !parts.contains(&credit) {
            parts.push(credit);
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
    let mesh_artifact = inp.mesh_stats.map(|stats| {
        artifact(
            ArtifactKind::MeshPmtiles,
            MESH_ARCHIVE,
            stats.size_bytes,
            stats.sha256_hex.clone(),
        )
    });
    RegionManifest {
        schema_version: 2,
        region_id: inp.region_id.to_string(),
        created_utc,
        license: "AGPL-3.0-or-later AND ODbL-1.0".to_string(),
        attribution: attribution_for(&inp.sources, &inp.viewer),
        bounds: [bbox.min_lon, bbox.min_lat, bbox.max_lon, bbox.max_lat],
        footprint: inp.footprint.iter().map(|&(lon, lat)| [lon, lat]).collect(),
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
        ]
        .into_iter()
        .chain(mesh_artifact)
        .collect(),
        stats: RegionStats {
            building_count: inp.fused.len(),
            building_part_count: inp.fused.iter().filter(|b| b.is_part).count(),
            airport_clipped_count: inp.airport_clipped,
            max_height_m,
            pmtiles_tile_count: inp.pm_stats.tile_count,
            tiles3d_glb_count: inp.tz_stats.glb_count,
            network: inp.network,
        },
        vector_layers: inp.pm_stats.vector_layers.clone(),
        build: Some(BuildInfo {
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            // Compile-time, so a pack names the commit of the tool that built it.
            commit: option_env!("GITHUB_SHA").map(str::to_string),
        }),
        viewer: Some(inp.viewer),
    }
}

#[cfg(test)]
mod tests;
