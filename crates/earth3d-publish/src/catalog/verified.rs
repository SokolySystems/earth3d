//! Derive the offline catalog from verified manifests only. Unselected files
//! in the same directory may belong to another release.

use std::{fs, path::Path};

use earth3d_core::pack_catalog::GlobalPackCatalog;

use super::{BuiltPack, PublishError, StyleMode, offline_target, write_bundle};
use crate::download::release::verify_installation_blocking;

/// Verify each installed region using `trust_dir/<region>.json` and build local
/// MapLibre styles. The directory name must match the verified region ID.
///
/// # Errors
///
/// Fails before exporting if any region manifest is unsigned, invalid, revoked,
/// or missing a selected archive. An empty root cannot replace a working catalog.
pub fn write_verified_catalog_bundle_blocking(
    dist_root: &Path,
    out_dir: &Path,
    pack_prefix: &str,
    trust_dir: &Path,
) -> Result<GlobalPackCatalog, PublishError> {
    let target = offline_target(pack_prefix)?;
    let io = |source| PublishError::Io {
        path: dist_root.to_owned(),
        source,
    };
    let mut packs = Vec::new();
    for entry in fs::read_dir(dist_root).map_err(io)? {
        let entry = entry.map_err(io)?;
        let path = entry.path();
        if !path.join("manifest.json").try_exists().map_err(io)? {
            continue;
        }
        let region = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type().map_err(io)?.is_dir()
            || !region
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(PublishError::Release(format!(
                "invalid region directory {region}"
            )));
        }
        let trust = trust_dir.join(format!("{region}.json"));
        let map = verify_installation_blocking(&path, &trust, &region)?;
        let manifest = map.manifest();
        let files = manifest
            .artifacts
            .iter()
            .map(|a| (a.path.clone(), a.size_bytes))
            .collect();
        packs.push(BuiltPack {
            files,
            served_as: Some(region),
            manifest: manifest.clone(),
        });
    }
    if packs.is_empty() {
        return Err(PublishError::Release(
            "no signed installations found".into(),
        ));
    }
    write_bundle(&packs, out_dir, target, StyleMode::Offline)
}
