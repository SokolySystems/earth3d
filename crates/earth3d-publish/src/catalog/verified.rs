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
        packs.push(BuiltPack::from_selection(map.manifest()));
    }
    if packs.is_empty() {
        return Err(PublishError::Release(
            "no signed installations found".into(),
        ));
    }
    write_bundle(&packs, out_dir, target, StyleMode::Offline)
}

/// MapLibre documents for a verified library selection. URLs use the same
/// site-relative layout as a local catalog, without exposing library paths.
#[derive(serde::Serialize)]
pub struct MapDocuments {
    /// Built region including paths to the selected archives.
    pub entry: earth3d_core::pack_catalog::PackCatalogEntry,
    /// Regional style served at the entry's style URL.
    pub style: serde_json::Value,
    /// Vector layer schema served at the entry's TileJSON URL.
    pub tilejson: serde_json::Value,
}

impl crate::library::OpenMap {
    /// Create a local MapLibre entry and style. Mount the returned documents
    /// under one virtual origin and serve archive requests from this snapshot.
    /// MVT remains the default, even for clients with a mesh selection.
    ///
    /// # Errors
    ///
    /// Fails if the selection has no usable vector archive.
    pub fn documents(&self) -> Result<MapDocuments, PublishError> {
        let manifest = self.verified().manifest();
        let id = &manifest.region_id;
        let entry = super::entry::built_entry(
            &BuiltPack::from_selection(manifest),
            "./data",
            super::entry::DerivedUrls {
                style: format!("./styles/{id}.json"),
                tilejson: format!("./tilejson/{id}.json"),
            },
        );
        let url = entry
            .urls
            .as_ref()
            .and_then(|u| u.pmtiles.as_deref())
            .ok_or_else(|| PublishError::Release("missing vector archive".to_owned()))?;
        let relative = super::style_relative(url);
        let style = StyleMode::Offline.apply(
            crate::region_style(manifest, &relative),
            crate::style::VECTOR_SOURCE,
        );
        let tilejson = crate::region_tilejson(manifest, &relative);
        Ok(MapDocuments {
            entry,
            style,
            tilejson,
        })
    }
}

impl BuiltPack {
    fn from_selection(manifest: &earth3d_core::RegionManifest) -> Self {
        let files = manifest
            .artifacts
            .iter()
            .map(|a| (a.path.clone(), a.size_bytes))
            .collect();
        Self {
            files,
            served_as: Some(manifest.region_id.clone()),
            manifest: manifest.clone(),
        }
    }
}
