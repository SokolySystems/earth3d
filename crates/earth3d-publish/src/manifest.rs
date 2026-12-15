//! Schema-v2 `manifest.json` writer, `.sha256` sidecar emitter, and integrity verifier.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use earth3d_core::RegionManifest;
use sha2::{Digest, Sha256};

use crate::error::PublishError;

/// Writes `dist_dir/manifest.json`, `manifest.json.sha256`, and `<artifact>.sha256` sidecars.
///
/// # Errors
///
/// Returns [`PublishError`] on I/O or JSON serialization failure.
pub fn write_manifest_and_sidecars(
    dist_dir: &Path,
    manifest: &RegionManifest,
) -> Result<PathBuf, PublishError> {
    fs::create_dir_all(dist_dir).map_err(|source| PublishError::Io {
        path: dist_dir.to_path_buf(),
        source,
    })?;
    for art in &manifest.artifacts {
        let art_path = dist_dir.join(&art.path);
        if art_path.exists() {
            write_sha256_sidecar(&art_path, &art.sha256_hex)?;
        }
    }
    let manifest_path = dist_dir.join("manifest.json");
    let json = serde_json::to_string_pretty(manifest)
        .map_err(|err| PublishError::Json(err.to_string()))?;
    fs::write(&manifest_path, &json).map_err(|source| PublishError::Io {
        path: manifest_path.clone(),
        source,
    })?;
    let (_, manifest_sha) = hash_file_sha256(&manifest_path)?;
    write_sha256_sidecar(&manifest_path, &manifest_sha)?;
    Ok(manifest_path)
}

/// Verifies `dist_dir/manifest.json` against every artifact's size and SHA-256 on disk.
///
/// # Errors
///
/// Returns [`PublishError`] if `manifest.json` is missing, malformed, or any artifact digest mismatches.
pub fn verify_dist_manifest(dist_dir: &Path) -> Result<RegionManifest, PublishError> {
    let manifest_path = dist_dir.join("manifest.json");
    let raw = fs::read(&manifest_path).map_err(|source| PublishError::Io {
        path: manifest_path.clone(),
        source,
    })?;
    let manifest: RegionManifest =
        serde_json::from_slice(&raw).map_err(|err| PublishError::Json(err.to_string()))?;

    for art in &manifest.artifacts {
        let full = dist_dir.join(&art.path);
        let (actual_size, actual_sha) = hash_file_sha256(&full)?;
        if actual_size != art.size_bytes {
            return Err(PublishError::Integrity {
                path: art.path.clone(),
                reason: format!(
                    "expected size {} bytes, found {} bytes",
                    art.size_bytes, actual_size
                ),
            });
        }
        if actual_sha != art.sha256_hex {
            return Err(PublishError::Integrity {
                path: art.path.clone(),
                reason: format!("expected sha256 {}, found {}", art.sha256_hex, actual_sha),
            });
        }
    }
    Ok(manifest)
}

/// Streams `path` and returns `(size_bytes, lowercase_sha256_hex)`.
///
/// # Errors
///
/// Returns [`PublishError::Io`] if `path` cannot be opened or read.
pub fn hash_file_sha256(path: &Path) -> Result<(u64, String), PublishError> {
    let mut file = File::open(path).map_err(|source| PublishError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    hash_reader_blocking(&mut file, path)
}

pub(crate) fn hash_reader_blocking(
    file: &mut File,
    path: &Path,
) -> Result<(u64, String), PublishError> {
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 65_536];
    let mut total = 0_u64;
    loop {
        let n = file.read(&mut buf).map_err(|source| PublishError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if let Some(chunk) = buf.get(..n) {
            hasher.update(chunk);
        }
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok((total, hex))
}

fn write_sha256_sidecar(path: &Path, sha256_hex: &str) -> Result<(), PublishError> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("artifact");
    let mut os = path.as_os_str().to_os_string();
    os.push(".sha256");
    let sidecar = PathBuf::from(os);
    fs::write(&sidecar, format!("{sha256_hex}  {file_name}\n")).map_err(|source| PublishError::Io {
        path: sidecar,
        source,
    })
}
