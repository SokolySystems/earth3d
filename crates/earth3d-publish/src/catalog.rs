//! Compiles the pack catalog and everything a site derives from it: `data/catalog.json`,
//! `data/coverage_regions.geojson`, `styles/coverage_globe.json`, one generated style per
//! built region and the coverage tables of the book.

mod entry;
mod geojson;
mod markdown;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use earth3d_core::pack_catalog::GlobalPackCatalog;
use earth3d_core::{GLOBAL_COVERAGE_CATALOG, RegionManifest};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::PublishError;
use crate::style::{coverage_globe_style, region_style};

pub use geojson::coverage_regions_geojson;
pub use markdown::coverage_markdown;

/// A region directory holding a `manifest.json`.
pub(crate) struct BuiltPack {
    /// Directory on disk.
    pub dir: PathBuf,
    /// Directory name the pack is served under; `None` when the dist root itself is the pack.
    pub served_as: Option<String>,
    pub manifest: RegionManifest,
}

impl BuiltPack {
    /// File stem of the pack's generated style.
    fn style_name(&self) -> &str {
        self.served_as
            .as_deref()
            .unwrap_or(&self.manifest.region_id)
    }
}

/// Where the catalog's URLs point.
#[derive(Clone, Copy)]
struct CatalogTarget<'a> {
    /// Site base URL, or `"."` for URLs relative to the site root.
    base_url: &'a str,
    /// Path under the base that holds the region directories (e.g. `"data"`).
    pack_prefix: &'a str,
}

/// Packs under `dist_root`: the root itself when it holds a manifest, and every direct
/// subdirectory that does, in name order.
fn scan_built_packs(dist_root: &Path) -> Result<Vec<BuiltPack>, PublishError> {
    let mut packs = Vec::new();
    let root_manifest = dist_root.join("manifest.json");
    if root_manifest.is_file() {
        packs.push(BuiltPack {
            dir: dist_root.to_path_buf(),
            served_as: None,
            manifest: read_manifest(&root_manifest)?,
        });
    }
    let mut dirs: Vec<PathBuf> = fs::read_dir(dist_root)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    dirs.sort();
    for dir in dirs {
        let manifest_path = dir.join("manifest.json");
        let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if dir.is_dir() && manifest_path.is_file() {
            packs.push(BuiltPack {
                manifest: read_manifest(&manifest_path)?,
                served_as: Some(name),
                dir,
            });
        }
    }
    Ok(packs)
}

fn compile_catalog(packs: &[BuiltPack], target: CatalogTarget<'_>) -> GlobalPackCatalog {
    let base = normalize_base_url(target.base_url);
    let pack_base = join_prefix(&base, target.pack_prefix);
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for pack in packs {
        if seen.insert(pack.manifest.region_id.clone()) {
            let style_url = join_url(&base, &format!("styles/{}.json", pack.style_name()));
            entries.push(entry::built_entry(pack, &pack_base, style_url));
        }
    }
    let mut candidates: Vec<_> = GLOBAL_COVERAGE_CATALOG
        .iter()
        .filter(|region| !seen.contains(region.id))
        .map(entry::candidate_entry)
        .collect();
    candidates.sort_by(|a, b| {
        let level = |e: &earth3d_core::pack_catalog::PackCatalogEntry| {
            e.candidate.as_ref().map_or(0, |c| c.level.code())
        };
        level(b).cmp(&level(a)).then_with(|| a.id.cmp(&b.id))
    });
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    entries.extend(candidates);

    GlobalPackCatalog {
        schema_version: 2,
        generated_utc: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_default(),
        base_url: base,
        entries,
    }
}

/// Scans `dist_root` for built packs and lists them, followed by every preset of
/// [`GLOBAL_COVERAGE_CATALOG`] that has no built pack as a candidate.
///
/// # Errors
///
/// Returns [`PublishError`] if a `manifest.json` under `dist_root` cannot be read or parsed.
pub fn build_global_catalog(
    dist_root: &Path,
    base_url: &str,
    pack_prefix: &str,
) -> Result<GlobalPackCatalog, PublishError> {
    let target = CatalogTarget {
        base_url,
        pack_prefix,
    };
    Ok(compile_catalog(&scan_built_packs(dist_root)?, target))
}

/// Builds the catalog and writes `data/catalog.json`, `data/coverage_regions.geojson`,
/// `styles/coverage_globe.json` and `styles/<region>.json` for every built pack under
/// `out_dir`.
///
/// # Errors
///
/// Returns [`PublishError`] on manifest read, JSON serialization or file write failures.
pub fn write_catalog_bundle(
    dist_root: &Path,
    out_dir: &Path,
    base_url: &str,
    pack_prefix: &str,
) -> Result<GlobalPackCatalog, PublishError> {
    let target = CatalogTarget {
        base_url,
        pack_prefix,
    };
    let packs = scan_built_packs(dist_root)?;
    let catalog = compile_catalog(&packs, target);
    let data_dir = out_dir.join("data");
    let styles_dir = out_dir.join("styles");
    create_dir(&data_dir)?;
    create_dir(&styles_dir)?;

    write_json(&data_dir.join("catalog.json"), &catalog)?;
    write_json(
        &data_dir.join("coverage_regions.geojson"),
        &coverage_regions_geojson(&catalog),
    )?;
    let geojson_url = join_url(&catalog.base_url, "data/coverage_regions.geojson");
    write_json(
        &styles_dir.join("coverage_globe.json"),
        &coverage_globe_style(&style_relative(&geojson_url)),
    )?;
    for pack in &packs {
        let pmtiles_url = catalog
            .entries
            .iter()
            .find(|e| e.id == pack.manifest.region_id)
            .and_then(|e| e.urls.as_ref()?.pmtiles.as_deref());
        if let Some(url) = pmtiles_url {
            let style = region_style(&pack.manifest, &style_relative(url));
            write_json(
                &styles_dir.join(format!("{}.json", pack.style_name())),
                &style,
            )?;
        }
    }
    Ok(catalog)
}

/// Writes the generated coverage tables of `catalog` as Markdown to `path`.
///
/// # Errors
///
/// Returns [`PublishError::Io`] if the file or its parent directory cannot be written.
pub fn write_coverage_markdown(
    catalog: &GlobalPackCatalog,
    path: &Path,
) -> Result<(), PublishError> {
    if let Some(parent) = path.parent() {
        create_dir(parent)?;
    }
    write_bytes(path, coverage_markdown(catalog).as_bytes())
}

/// A site-root-relative URL as seen from a document in `styles/`; absolute URLs pass through.
fn style_relative(url: &str) -> String {
    url.strip_prefix("./")
        .map_or_else(|| url.to_string(), |rest| format!("../{rest}"))
}

pub(crate) fn dir_size_bytes(dir: &Path) -> u64 {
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

pub(crate) fn join_url(base: &str, rel: &str) -> String {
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
    serde_json::from_slice(&bytes)
        .map_err(|err| PublishError::Json(format!("{}: {err}", path.display())))
}

fn create_dir(path: &Path) -> Result<(), PublishError> {
    fs::create_dir_all(path).map_err(|source| PublishError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), PublishError> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|err| PublishError::Json(format!("{}: {err}", path.display())))?;
    write_bytes(path, &bytes)
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<(), PublishError> {
    fs::write(path, bytes).map_err(|source| PublishError::Io {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests;
