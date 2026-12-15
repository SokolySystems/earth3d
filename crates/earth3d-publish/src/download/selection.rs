//! Install the MapLibre layers of a regional build independently of research and 3D Tiles outputs.

use std::path::Path;

use earth3d_core::pack_catalog::PackUrls;
use earth3d_core::{ArtifactKind, ArtifactRecord, RegionManifest};

use super::{download_url, staging};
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

pub(super) fn selected(
    manifest: &RegionManifest,
    kind: ArtifactKind,
) -> Result<ArtifactRecord, PublishError> {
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
    project(
        &mut manifest,
        plan.into_iter().map(|(art, _)| art).collect(),
    );
    let json =
        serde_json::to_vec_pretty(&manifest).map_err(|e| PublishError::Json(e.to_string()))?;
    staging::write_record_blocking(out_dir, "manifest.json", &json)?;
    Ok(manifest)
}

pub(super) fn project(manifest: &mut RegionManifest, artifacts: Vec<ArtifactRecord>) {
    manifest.artifacts = artifacts;
    manifest.stats.tiles3d_glb_count = 0;
    if let Some(viewer) = &mut manifest.viewer {
        viewer.imagery.clear();
        viewer.city_model.clear();
    }
}

pub(super) fn install_archive_blocking(
    art: &ArtifactRecord,
    url: &str,
    out_dir: &Path,
) -> Result<(), PublishError> {
    staging::validate_destination_blocking(out_dir, &art.path)?;
    let path = out_dir.join(&art.path);
    if path.is_file() {
        let (size, digest) = hash_file_sha256(&path)?;
        if size == art.size_bytes && digest == art.sha256_hex {
            return Ok(());
        }
    }
    let file = staging::stage_artifact_blocking(art, url, out_dir)?;
    staging::install_blocking(file, &path)
}
