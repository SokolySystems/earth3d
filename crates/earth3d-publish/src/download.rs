//! Offline regional pack downloader with temporary-file staging and SHA-256 verification.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use earth3d_core::RegionManifest;
use earth3d_core::pack_catalog::{GlobalPackCatalog, PackUrls};

use crate::error::PublishError;

pub mod release;
mod selection;
mod staging;
pub use selection::DownloadScope;

/// Downloads and cryptographically verifies a regional pack from `catalog_url` into `out_dir`.
///
/// `catalog_url` may be an `https://` / `http://` S3/R2/Pages URL or a local filesystem path
/// to `catalog.json` (used for air-gapped testing or mounted volumes).
///
/// # Errors
///
/// Returns [`PublishError`] when the catalog or region is missing, HTTP/file I/O fails, or any
/// downloaded artifact violates its manifest SHA-256 digest or byte length.
pub fn download_and_verify_pack(
    catalog_url: &str,
    region_id: &str,
    out_dir: &Path,
) -> Result<RegionManifest, PublishError> {
    download_pack_blocking(catalog_url, region_id, out_dir, DownloadScope::Full)
}

/// Installs a full pack or the published MapLibre archives. Map selections retain
/// attribution and source information and activate only after every selected digest
/// verifies. Earlier immutable archives stay available for reuse.
///
/// # Errors
///
/// Returns [`PublishError`] for missing or inconsistent metadata, I/O failures or
/// a size or SHA-256 mismatch.
pub fn download_pack_blocking(
    catalog_url: &str,
    region_id: &str,
    out_dir: &Path,
    scope: DownloadScope,
) -> Result<RegionManifest, PublishError> {
    if out_dir
        .join(release::LOCK)
        .try_exists()
        .map_err(|source| PublishError::Io {
            path: out_dir.to_owned(),
            source,
        })?
    {
        return Err(PublishError::Release(
            "use install-release for a signed installation".into(),
        ));
    }
    let catalog_bytes = fetch_bytes(catalog_url)?;
    let catalog: GlobalPackCatalog = serde_json::from_slice(&catalog_bytes)
        .map_err(|err| PublishError::Json(err.to_string()))?;

    let entry = catalog
        .entries
        .iter()
        .find(|e| e.id == region_id)
        .ok_or_else(|| PublishError::R2 {
            url: catalog_url.to_string(),
            reason: format!("region '{region_id}' not found in catalog"),
        })?;
    let Some(urls) = entry.urls.as_ref() else {
        return Err(PublishError::R2 {
            url: catalog_url.to_string(),
            reason: format!("region '{region_id}' is a candidate preset with no built artifacts"),
        });
    };

    fs::create_dir_all(out_dir).map_err(|source| PublishError::Io {
        path: out_dir.to_path_buf(),
        source,
    })?;

    let root_base = resolve_catalog_root(catalog_url);
    let manifest_url = download_url(&root_base, &urls.manifest)?;
    let manifest_bytes = fetch_bytes(&manifest_url)?;
    let manifest: RegionManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|err| PublishError::Json(err.to_string()))?;

    if manifest.region_id != region_id {
        return Err(PublishError::Catalog {
            url: manifest_url,
            reason: format!("requested {region_id}, received {}", manifest.region_id),
        });
    }
    if scope != DownloadScope::Full {
        return selection::install_map_blocking(manifest, urls, &root_base, out_dir, scope);
    }
    download_manifest_artifacts_blocking(&manifest, urls, &root_base, out_dir)?;
    staging::write_record_blocking(out_dir, "manifest.json", &manifest_bytes)?;
    Ok(manifest)
}

fn download_manifest_artifacts_blocking(
    manifest: &RegionManifest,
    urls: &PackUrls,
    root_base: &str,
    out_dir: &Path,
) -> Result<(), PublishError> {
    let pack_prefix = urls
        .manifest
        .trim_end_matches("manifest.json")
        .trim_end_matches('/');

    staging::validate_plan_blocking(out_dir, &manifest.artifacts)?;
    let trees = urls
        .trees
        .as_deref()
        .map(|path| download_url(root_base, path))
        .transpose()?;
    let mut pending = Vec::new();
    for art in &manifest.artifacts {
        let rel = if pack_prefix.is_empty() || pack_prefix == "." {
            format!("./{}", art.path)
        } else {
            format!("{pack_prefix}/{}", art.path)
        };
        let url = download_url(root_base, &rel)?;
        let file = staging::stage_artifact_blocking(art, &url, out_dir)?;
        pending.push((file, out_dir.join(&art.path)));
    }

    // A missing or corrupt later archive must not invalidate a working full pack.
    for (file, dest) in pending {
        staging::install_blocking(file, &dest)?;
    }
    if let Some(url) = trees
        && let Ok(bytes) = fetch_bytes(&url)
    {
        staging::write_record_blocking(out_dir, "trees.json", &bytes)?;
    }
    Ok(())
}

fn download_url(root: &str, location: &str) -> Result<String, PublishError> {
    let url = resolve_url(root, location);
    if (root.starts_with("https://") || root.starts_with("http://")) && url.starts_with("file://") {
        return Err(PublishError::Catalog {
            url: root.to_owned(),
            reason: "a remote catalog cannot reference local files".into(),
        });
    }
    Ok(url)
}

pub(crate) fn fetch_bytes(location: &str) -> Result<Vec<u8>, PublishError> {
    let mut bytes = Vec::new();
    open_source_blocking(location)?
        .read_to_end(&mut bytes)
        .map_err(|source| PublishError::Io {
            path: PathBuf::from(location),
            source,
        })?;
    Ok(bytes)
}

fn open_source_blocking(location: &str) -> Result<Box<dyn Read>, PublishError> {
    if location.starts_with("http://") || location.starts_with("https://") {
        let resp = ureq::get(location).call().map_err(|err| PublishError::R2 {
            url: location.to_string(),
            reason: err.to_string(),
        })?;
        return Ok(resp.into_reader());
    }
    let path = Path::new(location.strip_prefix("file://").unwrap_or(location));
    let file = fs::File::open(path).map_err(|source| PublishError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(Box::new(file))
}

pub(crate) fn resolve_catalog_root(catalog_url: &str) -> String {
    let trimmed = catalog_url.trim_end_matches('/');
    if trimmed == "data/catalog.json" {
        return ".".to_string();
    }
    if let Some(prefix) = trimmed.strip_suffix("/data/catalog.json") {
        return prefix.to_string();
    }
    if let Some(prefix) = trimmed.strip_suffix("/catalog.json") {
        return prefix.to_string();
    }
    Path::new(trimmed)
        .parent()
        .map_or_else(|| ".".to_string(), |p| p.to_string_lossy().to_string())
}

pub(crate) fn resolve_url(root_base: &str, rel_or_abs: &str) -> String {
    if rel_or_abs.starts_with("http://")
        || rel_or_abs.starts_with("https://")
        || rel_or_abs.starts_with("file://")
    {
        return rel_or_abs.to_string();
    }
    let clean_rel = rel_or_abs.trim_start_matches("./").trim_start_matches('/');
    let clean_base = root_base.trim_end_matches('/');
    if clean_base.is_empty() || clean_base == "." {
        clean_rel.to_string()
    } else {
        format!("{clean_base}/{clean_rel}")
    }
}

#[cfg(test)]
mod tests;
