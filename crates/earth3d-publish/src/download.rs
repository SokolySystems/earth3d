//! Offline regional pack downloader with atomic `.part` staging and SHA-256 verification.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use earth3d_core::RegionManifest;
use earth3d_core::pack_catalog::{GlobalPackCatalog, PackUrls};
use sha2::{Digest, Sha256};

use crate::error::PublishError;

mod selection;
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
    download_manifest_artifacts(&manifest, urls, &root_base, out_dir)?;
    write_atomic(&out_dir.join("manifest.json"), &manifest_bytes)?;
    Ok(manifest)
}

fn download_manifest_artifacts(
    manifest: &RegionManifest,
    urls: &PackUrls,
    root_base: &str,
    out_dir: &Path,
) -> Result<(), PublishError> {
    let pack_prefix = urls
        .manifest
        .trim_end_matches("manifest.json")
        .trim_end_matches('/');

    for art in &manifest.artifacts {
        let rel = if pack_prefix.is_empty() || pack_prefix == "." {
            format!("./{}", art.path)
        } else {
            format!("{pack_prefix}/{}", art.path)
        };
        let url = download_url(root_base, &rel)?;
        let bytes = fetch_bytes(&url)?;
        if (bytes.len() as u64) != art.size_bytes {
            return Err(PublishError::Integrity {
                path: art.path.clone(),
                reason: format!("expected {} bytes, got {}", art.size_bytes, bytes.len()),
            });
        }
        let digest = sha256_hex(&bytes);
        if digest != art.sha256_hex {
            return Err(PublishError::Integrity {
                path: art.path.clone(),
                reason: format!("expected sha256 {}, got {digest}", art.sha256_hex),
            });
        }
        write_atomic(&out_dir.join(&art.path), &bytes)?;
    }

    if let Some(trees_rel) = &urls.trees {
        let url = download_url(root_base, trees_rel)?;
        if let Ok(bytes) = fetch_bytes(&url) {
            write_atomic(&out_dir.join("trees.json"), &bytes)?;
        }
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

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), PublishError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| PublishError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let mut part_name = path.as_os_str().to_os_string();
    part_name.push(".part");
    let part_path = PathBuf::from(part_name);
    fs::write(&part_path, bytes).map_err(|source| PublishError::Io {
        path: part_path.clone(),
        source,
    })?;
    fs::rename(&part_path, path).map_err(|source| PublishError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[cfg(test)]
mod tests;
