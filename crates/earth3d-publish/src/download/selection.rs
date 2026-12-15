//! Install the MapLibre layers of a regional build independently of research and 3D Tiles outputs.

use std::io::{self, Read, Write};
use std::path::Path;

use earth3d_core::pack_catalog::PackUrls;
use earth3d_core::{ArtifactKind, ArtifactRecord, RegionManifest};
use tempfile::NamedTempFile;

use super::{download_url, open_source_blocking};
use crate::{PublishError, hash_file_sha256};

/// Files to install from a regional catalog.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DownloadScope {
    /// All artifacts named in the publisher's manifest.
    #[default]
    Full,
    /// Only the MVT archive.
    Vector,
    /// MVT plus the MLT building archive when advertised by the catalog.
    Compact,
}

fn selected(manifest: &RegionManifest, kind: ArtifactKind) -> Result<ArtifactRecord, PublishError> {
    let mut matching = manifest.artifacts.iter().filter(|a| a.kind == kind);
    let fail = |reason: &str| PublishError::Integrity {
        path: manifest.region_id.clone(),
        reason: format!("{kind:?}: {reason}"),
    };
    let Some(art) = matching.next() else {
        return Err(fail("missing manifest record"));
    };
    if matching.next().is_some() {
        return Err(fail("ambiguous manifest records"));
    }
    if art.sha256_hex.len() != 64 || !art.sha256_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(fail("invalid SHA-256"));
    }
    // Immutable filenames keep the active manifest usable until the whole selection verifies.
    let mut record = art.clone();
    record.path = format!("{}.pmtiles", art.sha256_hex);
    Ok(record)
}

fn io_error(path: &Path, source: io::Error) -> PublishError {
    PublishError::Io {
        path: path.to_owned(),
        source,
    }
}

fn install_archive_blocking(
    art: &ArtifactRecord,
    url: &str,
    out_dir: &Path,
) -> Result<(), PublishError> {
    let path = out_dir.join(&art.path);
    let valid = |(size, sha): (u64, String)| size == art.size_bytes && sha == art.sha256_hex;
    if path.is_file() && valid(hash_file_sha256(&path)?) {
        return Ok(());
    }

    let mut source = open_source_blocking(url)?.take(art.size_bytes.saturating_add(1));
    let mut file = NamedTempFile::new_in(out_dir).map_err(|e| io_error(out_dir, e))?;
    let size = io::copy(&mut source, &mut file).map_err(|e| io_error(&path, e))?;
    if size != art.size_bytes || !valid(hash_file_sha256(file.path())?) {
        return Err(PublishError::Integrity {
            path: art.path.clone(),
            reason: format!(
                "expected {} bytes with SHA-256 {}, received {size} bytes",
                art.size_bytes, art.sha256_hex
            ),
        });
    }
    file.persist(&path).map_err(|e| io_error(&path, e.error))?;
    Ok(())
}

pub(super) fn install_map_blocking(
    mut manifest: RegionManifest,
    urls: &PackUrls,
    root: &str,
    out_dir: &Path,
    scope: DownloadScope,
) -> Result<RegionManifest, PublishError> {
    let vector = urls
        .pmtiles
        .as_deref()
        .ok_or_else(|| PublishError::Catalog {
            url: urls.manifest.clone(),
            reason: format!("{} has no published vector archive", manifest.region_id),
        })?;
    let mut plan = vec![(selected(&manifest, ArtifactKind::Pmtiles)?, vector)];
    if scope == DownloadScope::Compact
        && let Some(mesh) = urls.mesh_pmtiles.as_deref()
    {
        plan.push((selected(&manifest, ArtifactKind::MeshPmtiles)?, mesh));
    }
    for (art, location) in &plan {
        install_archive_blocking(art, &download_url(root, location)?, out_dir)?;
    }

    manifest.artifacts = plan.into_iter().map(|(art, _)| art).collect();
    manifest.stats.tiles3d_glb_count = 0;
    if let Some(viewer) = &mut manifest.viewer {
        viewer.imagery.clear();
        viewer.city_model.clear();
    }
    let path = out_dir.join("manifest.json");
    let mut file = NamedTempFile::new_in(out_dir).map_err(|e| io_error(out_dir, e))?;
    let json =
        serde_json::to_vec_pretty(&manifest).map_err(|e| PublishError::Json(e.to_string()))?;
    file.write_all(&json).map_err(|e| io_error(&path, e))?;
    file.persist(&path).map_err(|e| io_error(&path, e.error))?;
    Ok(manifest)
}
