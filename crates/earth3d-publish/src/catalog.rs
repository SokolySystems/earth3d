//! Compiles the pack catalog and everything a client derives from it: `data/catalog.json`
//! with its JSON Schema, `data/coverage_regions.geojson`, `styles/coverage_globe.json`, one
//! generated style and one `TileJSON` per built region, and the coverage tables of the book.
//!
//! The catalog is always compiled from the `manifest.json` of every region found, whether the
//! regions are directories on disk, prefixes of an S3-compatible store or paths under a public
//! base URL. Nothing is merged into an earlier catalog, so concurrent publishes of different
//! regions cannot drop each other's entries.

mod entry;
mod geojson;
mod markdown;
mod mirror;
mod remote;
mod schema;
mod store;
mod tilejson;
mod verified;

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use earth3d_core::pack_catalog::GlobalPackCatalog;
use earth3d_core::{ArtifactKind, GLOBAL_COVERAGE_CATALOG, RegionManifest};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::PublishError;
use crate::style::{coverage_globe_style, region_style};

pub use geojson::coverage_regions_geojson;
pub use markdown::coverage_markdown;
pub use mirror::mirror_catalog;
pub use remote::write_remote_catalog_bundle;
pub use schema::CATALOG_JSON_SCHEMA;
pub use store::write_store_catalog_bundle;
pub use tilejson::region_tilejson;
pub use verified::{MapDocuments, write_verified_catalog_bundle_blocking};

/// Files served beside a manifest: path relative to the region directory, and size in bytes.
pub(crate) type PackFiles = BTreeMap<String, u64>;

/// A region directory holding a `manifest.json`.
pub(crate) struct BuiltPack {
    /// Files actually served for the region, wherever it is hosted.
    pub files: PackFiles,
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
        // Region directories under the root are packs of their own, not files of this one.
        let mut files = local_files(dist_root)?;
        files.retain(|rel, _| {
            let top = rel.split('/').next().unwrap_or(rel);
            top == "3dtiles" || !rel.contains('/')
        });
        packs.push(BuiltPack {
            files,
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
                files: local_files(&dir)?,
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
            let derived = entry::DerivedUrls {
                style: join_url(&base, &format!("styles/{}.json", pack.style_name())),
                tilejson: join_url(&base, &format!("tilejson/{}.json", pack.style_name())),
            };
            entries.push(entry::built_entry(pack, &pack_base, derived));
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
        schema: Some(schema::CATALOG_SCHEMA_REF.to_string()),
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

/// Builds the catalog and writes `data/catalog.json`, `data/catalog.schema.json`,
/// `data/coverage_regions.geojson`, `styles/coverage_globe.json` and, for every built pack,
/// `styles/<region>.json` and `tilejson/<region>.json` under `out_dir`.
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
    write_bundle(
        &scan_built_packs(dist_root)?,
        out_dir,
        target,
        StyleMode::Online,
    )
}

fn offline_target(pack_prefix: &str) -> Result<CatalogTarget<'_>, PublishError> {
    if pack_prefix.starts_with('/')
        || pack_prefix.contains([':', '\\', '?', '#'])
        || pack_prefix.split('/').any(|part| part == "..")
    {
        return Err(PublishError::Catalog {
            url: pack_prefix.to_owned(),
            reason: "offline pack prefix must be a relative site path".into(),
        });
    }
    Ok(CatalogTarget {
        base_url: ".",
        pack_prefix,
    })
}

/// Generates site-relative styles for installed archives without external tile providers.
/// The client must serve `dist_root` at `pack_prefix` relative to the site root.
///
/// # Errors
///
/// Returns [`PublishError`] for invalid local prefixes, unreadable packs or unwritable files.
pub fn write_offline_catalog_bundle_blocking(
    dist_root: &Path,
    out_dir: &Path,
    pack_prefix: &str,
) -> Result<GlobalPackCatalog, PublishError> {
    let target = offline_target(pack_prefix)?;
    let mut packs = scan_built_packs(dist_root)?;
    for pack in &mut packs {
        // An installation may retain other revisions. A loose tileset.json also says
        // nothing about whether the GLBs it references were installed with it.
        let archives: HashSet<_> = pack
            .manifest
            .artifacts
            .iter()
            .filter(|art| {
                matches!(
                    art.kind,
                    ArtifactKind::Pmtiles
                        | ArtifactKind::MeshPmtiles
                        | ArtifactKind::TerrainPmtiles
                        | ArtifactKind::ImageryPmtiles
                        | ArtifactKind::CoverPmtiles
                        | ArtifactKind::IgbpPmtiles
                        | ArtifactKind::Tileset3tz
                )
            })
            .map(|art| art.path.as_str())
            .collect();
        pack.files
            .retain(|path, _| archives.contains(path.as_str()));
    }
    write_bundle(&packs, out_dir, target, StyleMode::Offline)
}

#[derive(Clone, Copy)]
enum StyleMode {
    Online,
    Offline,
}

impl StyleMode {
    fn apply(self, mut style: serde_json::Value, local_source: &str) -> serde_json::Value {
        if matches!(self, Self::Offline) {
            // Keep only sources installed with the bundle, including on the coverage globe.
            if let Some(obj) = style.as_object_mut() {
                for field in ["terrain", "sprite", "glyphs"] {
                    obj.remove(field);
                }
            }
            if let Some(sources) = style
                .get_mut("sources")
                .and_then(serde_json::Value::as_object_mut)
            {
                sources.retain(|name, _| name == local_source);
            }
            if let Some(layers) = style
                .get_mut("layers")
                .and_then(serde_json::Value::as_array_mut)
            {
                layers.retain(|l| l["type"] == "background" || l["source"] == local_source);
            }
        }
        style
    }
}

/// Writes the files every catalog carries, whatever hosts its regions.
fn write_catalog_documents(
    catalog: &GlobalPackCatalog,
    mode: StyleMode,
    out_dir: &Path,
) -> Result<(), PublishError> {
    let data_dir = out_dir.join("data");
    let styles_dir = out_dir.join("styles");
    create_dir(&data_dir)?;
    create_dir(&styles_dir)?;
    write_json(&data_dir.join("catalog.json"), catalog)?;
    write_bytes(
        &data_dir.join("catalog.schema.json"),
        CATALOG_JSON_SCHEMA.as_bytes(),
    )?;
    write_json(
        &data_dir.join("coverage_regions.geojson"),
        &coverage_regions_geojson(catalog),
    )?;
    let geojson_url = join_url(&catalog.base_url, "data/coverage_regions.geojson");
    write_json(
        &styles_dir.join("coverage_globe.json"),
        &mode.apply(
            coverage_globe_style(&style_relative(&geojson_url)),
            "coverage",
        ),
    )
}

fn write_bundle(
    packs: &[BuiltPack],
    out_dir: &Path,
    target: CatalogTarget<'_>,
    mode: StyleMode,
) -> Result<GlobalPackCatalog, PublishError> {
    let catalog = compile_catalog(packs, target);
    write_catalog_documents(&catalog, mode, out_dir)?;
    let tilejson_dir = out_dir.join("tilejson");
    create_dir(&tilejson_dir)?;
    for pack in packs {
        let Some(urls) = catalog
            .entries
            .iter()
            .find(|e| e.id == pack.manifest.region_id)
            .and_then(|e| e.urls.as_ref())
        else {
            continue;
        };
        if let Some((style, tilejson)) = region_documents(&pack.manifest, urls, mode) {
            let name = format!("{}.json", pack.style_name());
            write_json(&out_dir.join("styles").join(&name), &style)?;
            write_json(&tilejson_dir.join(&name), &tilejson)?;
        }
    }
    Ok(catalog)
}

fn region_documents(
    manifest: &RegionManifest,
    urls: &earth3d_core::pack_catalog::PackUrls,
    mode: StyleMode,
) -> Option<(serde_json::Value, serde_json::Value)> {
    if let Some(url) = urls.pmtiles.as_deref() {
        let url = style_relative(url);
        let style = mode.apply(region_style(manifest, &url), crate::style::VECTOR_SOURCE);
        return Some((style, region_tilejson(manifest, &url)));
    }
    // Standalone ground has no vector layers or remote basemap fallback.
    let dem = style_relative(urls.terrain_pmtiles.as_deref()?);
    let photo = style_relative(urls.imagery_pmtiles.as_deref()?);
    let style = serde_json::json!({
        "version":8,"name":manifest.region_id,
        "sources":{
            "ground":{"type":"raster-dem","url":format!("pmtiles://{dem}"),"encoding":"terrarium",
                "tileSize":256,"bounds":manifest.bounds,"attribution":manifest.attribution},
            "imagery":{"type":"raster","url":format!("pmtiles://{photo}"),
                "tileSize":256,"bounds":manifest.bounds,"attribution":manifest.attribution}
        },
        "terrain":{"source":"ground"},
        "layers":[{"id":"imagery","type":"raster","source":"imagery"}]
    });
    let tilejson = serde_json::json!({
        "tilejson":"3.0.0","name":manifest.region_id,"bounds":manifest.bounds,
        "scheme":"xyz","format":"jpg","pmtiles":photo,
        "tiles":[format!("pmtiles://{photo}/{{z}}/{{x}}/{{y}}")],
        "attribution":manifest.attribution,"license":manifest.license
    });
    Some((style, tilejson))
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

/// Every file under `dir`, keyed by its `/`-separated path relative to `dir`.
pub(crate) fn local_files(dir: &Path) -> Result<PackFiles, PublishError> {
    fn walk(dir: &Path, rel: &str, out: &mut PackFiles) -> Result<(), PublishError> {
        let io_error = |source| PublishError::Io {
            path: dir.to_path_buf(),
            source,
        };
        for entry in fs::read_dir(dir).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let child = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            let meta = entry.metadata().map_err(io_error)?;
            if meta.is_dir() {
                walk(&entry.path(), &child, out)?;
            } else {
                out.insert(child, meta.len());
            }
        }
        Ok(())
    }
    let mut files = PackFiles::new();
    walk(dir, "", &mut files)?;
    Ok(files)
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
    parse_manifest(&bytes, &path.display().to_string())
}

/// Parses the `manifest.json` found at `location`.
fn parse_manifest(bytes: &[u8], location: &str) -> Result<RegionManifest, PublishError> {
    serde_json::from_slice(bytes).map_err(|err| PublishError::Json(format!("{location}: {err}")))
}

fn create_dir(path: &Path) -> Result<(), PublishError> {
    fs::create_dir_all(path).map_err(|source| PublishError::Io {
        path: path.to_path_buf(),
        source,
    })
}

pub(super) fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), PublishError> {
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
