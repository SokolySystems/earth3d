//! Cloudflare R2 / S3-compatible publishing: the upload plan of a region with its content
//! types and cache policy, and a pure-Rust AWS SigV4 client that uploads, lists and prunes.

mod client;
mod listing;
mod sigv4;
mod sync;

use std::path::{Path, PathBuf};

use earth3d_core::RegionManifest;

use crate::region_list::ServeScope;

pub use client::{StoreClient, StoreCredentials};
pub use listing::StoredObject;
pub use sync::{SyncReport, sync_to_store, sync_to_store_reporting};

#[cfg(test)]
pub(crate) mod tests;

/// Tiles, archives and meshes live at stable keys that a rebuild overwrites, so they may
/// only be cached briefly; nothing published is content-addressed.
pub const CACHE_DATA: &str = "public, max-age=300";
/// Documents that name other objects (`manifest.json`, `tileset.json`, the catalog, styles)
/// are revalidated sooner than the data they point at.
pub const CACHE_POINTER: &str = "public, max-age=60";

/// Target Cloudflare R2 / S3 bucket configuration.
#[derive(Clone, Debug)]
pub struct R2Config {
    /// S3-compatible endpoint URL (e.g. `https://<account_id>.r2.cloudflarestorage.com`).
    pub endpoint: String,
    /// Target bucket name.
    pub bucket: String,
    /// Key prefix (e.g. `earth3d/nyc-corridor`).
    pub prefix: String,
    /// Signing region (`"auto"` for Cloudflare R2).
    pub region: String,
}

impl R2Config {
    /// Key of `rel` under the configured prefix.
    #[must_use]
    pub fn key(&self, rel: &str) -> String {
        let prefix = self.prefix.trim_matches('/');
        if prefix.is_empty() {
            rel.to_string()
        } else {
            format!("{prefix}/{rel}")
        }
    }
}

/// Planned R2 object upload entry with deterministic headers.
#[derive(Clone, Debug)]
pub struct R2UploadItem {
    /// Object key inside the bucket.
    pub key: String,
    /// Local file path.
    pub local_path: PathBuf,
    /// HTTP `Content-Type`.
    pub content_type: String,
    /// HTTP `Cache-Control`.
    pub cache_control: String,
    /// File byte size.
    pub size_bytes: u64,
    /// Lowercase SHA-256 hex digest.
    pub sha256_hex: String,
}

/// `Content-Type` and `Cache-Control` of a published file, by its path inside the prefix.
#[must_use]
pub fn object_headers(rel: &str) -> (&'static str, &'static str) {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let extension = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    match extension {
        "pmtiles" => ("application/vnd.pmtiles", CACHE_DATA),
        "3tz" => ("application/zip", CACHE_DATA),
        "glb" => ("model/gltf-binary", CACHE_DATA),
        "png" => ("image/png", CACHE_DATA),
        "jpg" | "jpeg" => ("image/jpeg", CACHE_DATA),
        "jsonl" => ("application/x-ndjson", CACHE_DATA),
        "geojson" => ("application/geo+json", CACHE_POINTER),
        "html" => ("text/html; charset=utf-8", CACHE_DATA),
        "json" if name == "trees.json" => ("application/json", CACHE_DATA),
        "json" => ("application/json", CACHE_POINTER),
        _ => ("application/octet-stream", CACHE_DATA),
    }
}

/// Plans the upload of the region in `dist_dir`: the manifest's artifacts,
/// `3dtiles/tiles/*.glb`, the city-model layers under `citymodel/`, `trees.json`,
/// `viewer.html` and `manifest.json`, as far as `scope` serves them.
#[must_use]
pub fn plan_r2_uploads(
    dist_dir: &Path,
    manifest: &RegionManifest,
    cfg: &R2Config,
    scope: ServeScope,
) -> Vec<R2UploadItem> {
    let mut items = Vec::new();
    for art in &manifest.artifacts {
        if !scope.serves(&art.path) {
            continue;
        }
        let (content_type, cache_control) = object_headers(&art.path);
        items.push(R2UploadItem {
            key: cfg.key(&art.path),
            local_path: dist_dir.join(&art.path),
            content_type: content_type.to_string(),
            cache_control: cache_control.to_string(),
            size_bytes: art.size_bytes,
            sha256_hex: art.sha256_hex.clone(),
        });
    }
    let mut others = tiles3d_glbs(dist_dir);
    others.extend(city_model_files(dist_dir));
    others.extend(["trees.json", "viewer.html", "manifest.json"].map(String::from));
    for rel in others.iter().filter(|rel| scope.serves(rel)) {
        append_file_if_present(dist_dir, rel, cfg, &mut items);
    }
    items
}

/// Plans the upload of every file under `dir`, keyed by its path relative to `dir`.
///
/// # Errors
///
/// Returns [`crate::PublishError::Io`] if a directory or file cannot be read.
pub fn plan_directory_uploads(
    dir: &Path,
    cfg: &R2Config,
) -> Result<Vec<R2UploadItem>, crate::PublishError> {
    let mut items = Vec::new();
    for rel in crate::catalog::local_files(dir)?.keys() {
        append_file_if_present(dir, rel, cfg, &mut items);
    }
    Ok(items)
}

/// Directory of a region holding its published city-model layers.
const CITY_MODEL_DIR: &str = "citymodel";

/// Every file of the city-model layers, which the manifest's viewer hints point at. Without
/// them in the plan a publish would leave the layers out and prune the ones already stored.
fn city_model_files(dist_dir: &Path) -> Vec<String> {
    crate::catalog::local_files(&dist_dir.join(CITY_MODEL_DIR))
        .map(|files| {
            files
                .keys()
                .map(|rel| format!("{CITY_MODEL_DIR}/{rel}"))
                .collect()
        })
        .unwrap_or_default()
}

fn tiles3d_glbs(dist_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dist_dir.join("3dtiles").join("tiles")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.ends_with(".glb")
                .then(|| format!("3dtiles/tiles/{name}"))
        })
        .collect();
    names.sort();
    names
}

fn append_file_if_present(
    dist_dir: &Path,
    rel: &str,
    cfg: &R2Config,
    items: &mut Vec<R2UploadItem>,
) {
    let full = dist_dir.join(rel);
    let (content_type, cache_control) = object_headers(rel);
    if let Ok((size_bytes, sha256_hex)) = crate::manifest::hash_file_sha256(&full) {
        items.push(R2UploadItem {
            key: cfg.key(rel),
            local_path: full,
            content_type: content_type.to_string(),
            cache_control: cache_control.to_string(),
            size_bytes,
            sha256_hex,
        });
    }
}
