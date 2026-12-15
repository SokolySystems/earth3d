//! Catalog entries: built packs described from their manifests, presets as candidates.

use earth3d_core::pack_catalog::{
    BuiltFacts, CandidateSources, PackCatalogEntry, PackUrls, RegionState, SourceUse,
};
use earth3d_core::{ArtifactKind, CoverageRegion, find_coverage_region};

use super::{BuiltPack, join_url};

/// Sizes, digests and URLs of the artifacts actually present beside a manifest.
struct ServedArtifacts {
    urls: PackUrls,
    pmtiles: (u64, Option<String>),
    archive: (u64, Option<String>),
    tileset_size_bytes: u64,
}

/// URLs of the documents generated per region beside the catalog.
pub(super) struct DerivedUrls {
    pub style: String,
    pub tilejson: String,
}

fn served_artifacts(pack: &BuiltPack, prefix: &str, derived: DerivedUrls) -> ServedArtifacts {
    let present = |rel: &str| pack.files.contains_key(rel).then(|| join_url(prefix, rel));
    let mut served = ServedArtifacts {
        urls: PackUrls {
            manifest: join_url(prefix, "manifest.json"),
            pmtiles: None,
            mesh_pmtiles: None,
            terrain_pmtiles: None,
            imagery_pmtiles: None,
            tileset_3d: present("3dtiles/tileset.json"),
            archive_3tz: None,
            trees: present("trees.json"),
            style: None,
            tilejson: None,
        },
        pmtiles: (0, None),
        archive: (0, None),
        tileset_size_bytes: pack
            .files
            .iter()
            .filter(|(rel, _)| rel.starts_with("3dtiles/"))
            .fold(0_u64, |total, (_, size)| total.saturating_add(*size)),
    };
    for art in &pack.manifest.artifacts {
        // An artifact the manifest lists but the site does not serve is not advertised.
        let Some(url) = present(&art.path) else {
            continue;
        };
        match art.kind {
            ArtifactKind::Pmtiles => {
                served.pmtiles = (art.size_bytes, Some(art.sha256_hex.clone()));
                served.urls.pmtiles = Some(url);
            }
            ArtifactKind::Tileset3tz => {
                served.archive = (art.size_bytes, Some(art.sha256_hex.clone()));
                served.urls.archive_3tz = Some(url);
            }
            ArtifactKind::MeshPmtiles => served.urls.mesh_pmtiles = Some(url),
            ArtifactKind::TerrainPmtiles => served.urls.terrain_pmtiles = Some(url),
            ArtifactKind::ImageryPmtiles => served.urls.imagery_pmtiles = Some(url),
            ArtifactKind::CoverPmtiles
            | ArtifactKind::IgbpPmtiles
            | ArtifactKind::TilesetJson
            | ArtifactKind::MlGroundTruth
            | ArtifactKind::Landmark => {}
        }
    }
    if served.urls.pmtiles.is_some()
        || (served.urls.terrain_pmtiles.is_some() && served.urls.imagery_pmtiles.is_some())
    {
        served.urls.style = Some(derived.style);
        served.urls.tilejson = Some(derived.tilejson);
    }
    served
}

/// Entry of a built pack: every fact comes from its manifest and the files beside it; a
/// preset with the same slug contributes only the display name and country.
pub(super) fn built_entry(
    pack: &BuiltPack,
    pack_base: &str,
    derived: DerivedUrls,
) -> PackCatalogEntry {
    let manifest = &pack.manifest;
    let prefix = pack
        .served_as
        .as_deref()
        .map_or_else(|| pack_base.to_string(), |name| join_url(pack_base, name));
    let served = served_artifacts(pack, &prefix, derived);
    let preset = find_coverage_region(&manifest.region_id);
    let [w, s, e, n] = manifest.bounds;
    let build = manifest.build.as_ref();
    PackCatalogEntry {
        id: manifest.region_id.clone(),
        name: preset.map_or_else(|| manifest.region_id.clone(), |p| p.name.to_string()),
        country: preset.map(|p| p.country.to_string()),
        state: RegionState::Built,
        center: [(w + e) * 0.5, (s + n) * 0.5],
        bbox: manifest.bounds,
        footprint: manifest.footprint_ring(),
        license: manifest.license.clone(),
        urls: Some(served.urls),
        built: Some(BuiltFacts {
            created_utc: manifest.created_utc.clone(),
            tool_version: build.map(|b| b.tool_version.clone()),
            commit: build.and_then(|b| b.commit.clone()),
            building_count: manifest.stats.building_count,
            max_height_m: manifest.stats.max_height_m,
            sources: manifest
                .sources
                .iter()
                .map(|s| SourceUse {
                    source: s.source.clone(),
                    license: s.license.clone(),
                    feature_count: s.feature_count,
                })
                .collect(),
            imagery: manifest
                .viewer
                .iter()
                .flat_map(|v| v.imagery.iter().map(|layer| layer.id.clone()))
                .collect(),
            attribution: manifest.attribution.clone(),
            network: manifest.stats.network,
            vector_layers: manifest
                .vector_layers
                .iter()
                .map(|l| l.id.clone())
                .collect(),
            pmtiles_size_bytes: served.pmtiles.0,
            tileset_size_bytes: served.tileset_size_bytes,
            tz_size_bytes: served.archive.0,
            pmtiles_sha256: served.pmtiles.1,
            tz_sha256: served.archive.1,
        }),
        candidate: None,
    }
}

/// Entry of a preset no build has produced.
pub(super) fn candidate_entry(region: &CoverageRegion) -> PackCatalogEntry {
    let b = region.bbox;
    PackCatalogEntry {
        id: region.id.to_string(),
        name: region.name.to_string(),
        country: Some(region.country.to_string()),
        state: RegionState::Candidate,
        center: region.center,
        bbox: [b.min_lon, b.min_lat, b.max_lon, b.max_lat],
        footprint: vec![
            [b.min_lon, b.min_lat],
            [b.max_lon, b.min_lat],
            [b.max_lon, b.max_lat],
            [b.min_lon, b.max_lat],
            [b.min_lon, b.min_lat],
        ],
        license: region.license.to_string(),
        urls: None,
        built: None,
        candidate: Some(CandidateSources {
            level: region.level,
            building_sources: region.building_sources.to_string(),
            aerial_source: region.aerial_source.to_string(),
            bridge_source: region.bridge_source.to_string(),
            cli_command: format!(
                "earth3d build-region --region {id} --sources \
                 overture,water,trees,bridges,tunnels,roads,dem,imagery --out-dir dist/{id}",
                id = region.id
            ),
        }),
    }
}
