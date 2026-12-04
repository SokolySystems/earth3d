//! Global S3/R2 pack catalog compiler emitting `catalog.json`, `coverage_regions.geojson`, and `coverage_globe.json`.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use earth3d_core::pack_catalog::{
    GlobalPackCatalog, PackCatalogEntry, PackUrls, coverage_globe_style_json,
    coverage_regions_geojson,
};
use earth3d_core::{
    ArtifactKind, CoverageRegion, GLOBAL_COVERAGE_CATALOG, ReadinessLevel, RegionManifest,
};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::PublishError;

/// Scans `dist_root` for compiled region manifests and merges them with [`GLOBAL_COVERAGE_CATALOG`]
/// into a single S3/R2-ready [`GlobalPackCatalog`].
///
/// # Errors
///
/// Returns [`PublishError`] if any existing `manifest.json` fails to parse or filesystem
/// metadata cannot be read.
pub fn build_global_catalog(
    dist_root: &Path,
    base_url: &str,
    pack_prefix: &str,
) -> Result<GlobalPackCatalog, PublishError> {
    let base = normalize_base_url(base_url);
    let pack_base = join_prefix(&base, pack_prefix);
    let mut entries = Vec::new();
    let mut seen_ids = HashSet::new();

    for region in GLOBAL_COVERAGE_CATALOG {
        seen_ids.insert(region.id.to_string());
        let region_dir = find_region_dir(dist_root, region.id);
        let entry = build_catalog_entry(region, region_dir.as_deref(), &pack_base)?;
        entries.push(entry);
    }

    if let Ok(dir_entries) = fs::read_dir(dist_root) {
        for item in dir_entries.flatten() {
            let path = item.path();
            if !path.is_dir() {
                continue;
            }
            let manifest_path = path.join("manifest.json");
            if !manifest_path.is_file() {
                continue;
            }
            let manifest = read_manifest(&manifest_path)?;
            if seen_ids.contains(&manifest.region_id) {
                continue;
            }
            seen_ids.insert(manifest.region_id.clone());
            entries.push(entry_from_manifest_only(&manifest, &path, &pack_base));
        }
    }

    entries.sort_by(|a, b| {
        b.downloadable
            .cmp(&a.downloadable)
            .then_with(|| b.level.code().cmp(&a.level.code()))
            .then_with(|| a.id.cmp(&b.id))
    });

    let generated_utc = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "2026-12-04T00:00:00Z".to_string());

    Ok(GlobalPackCatalog {
        schema_version: 1,
        generated_utc,
        base_url: base,
        entries,
    })
}

/// Builds the global catalog and writes `data/catalog.json`, `data/coverage_regions.geojson`,
/// and `styles/coverage_globe.json` under `out_dir`.
///
/// # Errors
///
/// Returns [`PublishError`] on catalog construction, JSON serialization, or file write failures.
pub fn write_catalog_bundle(
    dist_root: &Path,
    out_dir: &Path,
    base_url: &str,
    pack_prefix: &str,
) -> Result<GlobalPackCatalog, PublishError> {
    let catalog = build_global_catalog(dist_root, base_url, pack_prefix)?;
    let data_dir = out_dir.join("data");
    let styles_dir = out_dir.join("styles");
    create_dir(&data_dir)?;
    create_dir(&styles_dir)?;

    let catalog_bytes =
        serde_json::to_vec_pretty(&catalog).map_err(|err| PublishError::Json(err.to_string()))?;
    write_bytes(&data_dir.join("catalog.json"), &catalog_bytes)?;

    let geojson = coverage_regions_geojson(&catalog);
    write_bytes(
        &data_dir.join("coverage_regions.geojson"),
        geojson.as_bytes(),
    )?;

    let geojson_url = if catalog.base_url == "." {
        "../data/coverage_regions.geojson".to_string()
    } else {
        format!("{}/data/coverage_regions.geojson", catalog.base_url)
    };
    let style_json = coverage_globe_style_json(&geojson_url);
    write_bytes(
        &styles_dir.join("coverage_globe.json"),
        style_json.as_bytes(),
    )?;

    Ok(catalog)
}

fn find_region_dir(dist_root: &Path, region_id: &str) -> Option<std::path::PathBuf> {
    let sub = dist_root.join(region_id);
    if sub.join("manifest.json").is_file() {
        return Some(sub);
    }
    let flat_manifest = dist_root.join("manifest.json");
    if flat_manifest.is_file()
        && let Ok(m) = read_manifest(&flat_manifest)
        && m.region_id == region_id
    {
        return Some(dist_root.to_path_buf());
    }
    None
}

fn build_catalog_entry(
    region: &CoverageRegion,
    region_dir: Option<&Path>,
    base_url: &str,
) -> Result<PackCatalogEntry, PublishError> {
    let (
        downloadable,
        building_count,
        max_height_m,
        tileset_size_bytes,
        pmtiles_size_bytes,
        tz_size_bytes,
        pmtiles_sha256,
        tz_sha256,
        urls,
        status,
    ) = if let Some(dir) = region_dir {
        let manifest = read_manifest(&dir.join("manifest.json"))?;
        inspect_built_pack(region.id, dir, &manifest, base_url, region.status)
    } else {
        let prefix = join_url(base_url, region.id);
        (
            false,
            0,
            0.0,
            0,
            0,
            0,
            None,
            None,
            PackUrls {
                manifest: format!("{prefix}/manifest.json"),
                pmtiles: None,
                tileset_3d: None,
                archive_3tz: None,
                trees: None,
            },
            region.status.to_string(),
        )
    };

    Ok(PackCatalogEntry {
        id: region.id.to_string(),
        name: region.name.to_string(),
        country: region.country.to_string(),
        continent: region.continent.to_string(),
        level: region.level,
        status,
        center: region.center,
        bbox: [
            region.bbox.min_lon,
            region.bbox.min_lat,
            region.bbox.max_lon,
            region.bbox.max_lat,
        ],
        downloadable,
        building_count,
        max_height_m,
        tileset_size_bytes,
        pmtiles_size_bytes,
        tz_size_bytes,
        pmtiles_sha256,
        tz_sha256,
        urls,
        cli_command: default_cli_command(region.id),
        building_sources: region.building_sources.to_string(),
        aerial_source: region.aerial_source.to_string(),
        bridge_source: region.bridge_source.to_string(),
        license: region.license.to_string(),
    })
}

fn entry_from_manifest_only(
    manifest: &RegionManifest,
    dir: &Path,
    base_url: &str,
) -> PackCatalogEntry {
    let id = &manifest.region_id;
    let (
        downloadable,
        building_count,
        max_height_m,
        tileset_size_bytes,
        pmtiles_size_bytes,
        tz_size_bytes,
        pmtiles_sha256,
        tz_sha256,
        urls,
        status,
    ) = inspect_built_pack(id, dir, manifest, base_url, "Built Ready");
    let [w, s, e, n] = manifest.bounds;
    PackCatalogEntry {
        id: id.clone(),
        name: id.clone(),
        country: "Custom".to_string(),
        continent: "Custom".to_string(),
        level: ReadinessLevel::L2RegionalHighRes,
        status,
        center: [(w + e) * 0.5, (s + n) * 0.5],
        bbox: manifest.bounds,
        downloadable,
        building_count,
        max_height_m,
        tileset_size_bytes,
        pmtiles_size_bytes,
        tz_size_bytes,
        pmtiles_sha256,
        tz_sha256,
        urls,
        cli_command: default_cli_command(id),
        building_sources: "Custom built pack".to_string(),
        aerial_source: "Imagery".to_string(),
        bridge_source: "Bridges / Tunnels".to_string(),
        license: manifest.license.clone(),
    }
}

type BuiltPackInspection = (
    bool,
    usize,
    f32,
    u64,
    u64,
    u64,
    Option<String>,
    Option<String>,
    PackUrls,
    String,
);

fn inspect_built_pack(
    region_id: &str,
    dir: &Path,
    manifest: &RegionManifest,
    base_url: &str,
    default_status: &str,
) -> BuiltPackInspection {
    let prefix = if region_id == "nyc-manhattan"
        && !dir
            .file_name()
            .is_some_and(|n| n.to_string_lossy() == region_id)
    {
        base_url.to_string()
    } else {
        join_url(base_url, region_id)
    };

    let mut pmtiles_size = 0_u64;
    let mut pmtiles_sha = None;
    let mut pmtiles_url = None;
    let mut tz_size = 0_u64;
    let mut tz_sha = None;
    let mut tz_url = None;
    let mut tileset_url = None;

    for art in &manifest.artifacts {
        match art.kind {
            ArtifactKind::Pmtiles => {
                pmtiles_size = art.size_bytes;
                pmtiles_sha = Some(art.sha256_hex.clone());
                if dir.join(&art.path).is_file() {
                    pmtiles_url = Some(join_url(&prefix, &art.path));
                }
            }
            ArtifactKind::Tileset3tz => {
                tz_size = art.size_bytes;
                tz_sha = Some(art.sha256_hex.clone());
                if dir.join(&art.path).is_file() {
                    tz_url = Some(join_url(&prefix, &art.path));
                }
            }
            ArtifactKind::TilesetJson => {
                if dir.join(&art.path).is_file() {
                    tileset_url = Some(join_url(&prefix, &art.path));
                }
            }
            ArtifactKind::MlGroundTruth => {}
        }
    }

    let tileset_dir = dir.join("3dtiles");
    let tileset_size = dir_size_bytes(&tileset_dir);
    if tileset_url.is_none() && tileset_dir.join("tileset.json").is_file() {
        tileset_url = Some(join_url(&prefix, "3dtiles/tileset.json"));
    }
    let trees_url = dir
        .join("trees.json")
        .is_file()
        .then(|| join_url(&prefix, "trees.json"));
    let downloadable = pmtiles_url.is_some() || tileset_url.is_some() || tz_url.is_some();

    (
        downloadable,
        manifest.stats.building_count,
        manifest.stats.max_height_m,
        tileset_size,
        pmtiles_size,
        tz_size,
        pmtiles_sha,
        tz_sha,
        PackUrls {
            manifest: join_url(&prefix, "manifest.json"),
            pmtiles: pmtiles_url,
            tileset_3d: tileset_url,
            archive_3tz: tz_url,
            trees: trees_url,
        },
        default_status.to_string(),
    )
}

fn default_cli_command(region_id: &str) -> String {
    if region_id == "nyc-manhattan" {
        return "earth3d build-region --region nyc-manhattan --clip-polygon manhattan-corridor --sources overture,nyc-opendata,nyc-citygml,water,trees,bridges,tunnels,dem,imagery --out-dir dist/nyc-manhattan".to_string();
    }
    format!(
        "earth3d build-region --region {region_id} --sources overture,water,trees,bridges,tunnels,dem,imagery --out-dir dist/{region_id}"
    )
}

fn dir_size_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0_u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            total = total.saturating_add(dir_size_bytes(&path));
        } else if let Ok(meta) = entry.metadata() {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

fn normalize_base_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        ".".to_string()
    } else {
        trimmed.to_string()
    }
}

fn join_prefix(base: &str, pack_prefix: &str) -> String {
    let clean = pack_prefix.trim().trim_matches('/');
    if clean.is_empty() {
        base.to_string()
    } else {
        join_url(base, clean)
    }
}

fn join_url(base: &str, rel: &str) -> String {
    let rel_clean = rel.trim_start_matches("./").trim_start_matches('/');
    if base == "." {
        format!("./{rel_clean}")
    } else {
        format!("{base}/{rel_clean}")
    }
}

fn read_manifest(path: &Path) -> Result<RegionManifest, PublishError> {
    let bytes = fs::read(path).map_err(|source| PublishError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_slice(&bytes).map_err(|err| PublishError::Json(err.to_string()))
}

fn create_dir(path: &Path) -> Result<(), PublishError> {
    fs::create_dir_all(path).map_err(|source| PublishError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<(), PublishError> {
    fs::write(path, bytes).map_err(|source| PublishError::Io {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use earth3d_core::{ArtifactRecord, RegionStats, SourceProvenance};

    #[test]
    fn write_catalog_bundle_includes_built_and_planned_regions() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!("earth3d_catalog_test_{stamp}"));
        let region_dir = root.join("nyc-manhattan");
        let tiles_dir = region_dir.join("3dtiles").join("tiles");
        let out_dir = root.join("site_out");

        fs::create_dir_all(&tiles_dir).ok();
        fs::write(tiles_dir.join("0.glb"), b"glb-bytes").ok();
        fs::write(region_dir.join("3dtiles").join("tileset.json"), b"{}").ok();
        fs::write(region_dir.join("buildings.pmtiles"), b"PMTiles").ok();
        fs::write(region_dir.join("trees.json"), b"[]").ok();

        let manifest = RegionManifest {
            schema_version: 2,
            region_id: "nyc-manhattan".to_string(),
            created_utc: "2026-12-04T00:00:00Z".to_string(),
            license: "ODbL-1.0".to_string(),
            attribution: "test".to_string(),
            bounds: [-74.028, 40.692, -73.908, 40.880],
            sources: vec![SourceProvenance {
                source: "nyc".to_string(),
                license: "ODbL-1.0".to_string(),
                reference: "test".to_string(),
                feature_count: 10,
            }],
            artifacts: vec![ArtifactRecord {
                kind: ArtifactKind::Pmtiles,
                path: "buildings.pmtiles".to_string(),
                size_bytes: 7,
                sha256_hex: "deadbeef".to_string(),
                ipfs_cid: None,
            }],
            stats: RegionStats {
                building_count: 42,
                building_part_count: 84,
                airport_clipped_count: 0,
                max_height_m: 541.3,
                pmtiles_tile_count: 1,
                tiles3d_glb_count: 1,
            },
        };
        if let Ok(json) = serde_json::to_vec_pretty(&manifest) {
            fs::write(region_dir.join("manifest.json"), json).ok();
        }

        let res = write_catalog_bundle(&root, &out_dir, ".", "");
        assert!(res.is_ok());
        if let Ok(cat) = res {
            assert!(cat.entries.len() >= 10);
            let nyc = cat.entries.iter().find(|e| e.id == "nyc-manhattan");
            assert!(nyc.is_some_and(|e| e.downloadable && e.building_count == 42));
            assert!(
                nyc.is_some_and(|e| e.urls.trees.as_deref() == Some("./nyc-manhattan/trees.json"))
            );
        }
        assert!(out_dir.join("data/catalog.json").is_file());
        assert!(out_dir.join("data/coverage_regions.geojson").is_file());
        assert!(out_dir.join("styles/coverage_globe.json").is_file());

        drop(fs::remove_dir_all(&root));
    }
}
