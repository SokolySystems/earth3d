//! Regions read over plain HTTP from a public base URL. A web server has no listing, so the
//! caller names the regions and each served file is found by probing.

use std::path::Path;

use earth3d_core::RegionManifest;
use earth3d_core::pack_catalog::GlobalPackCatalog;
use serde_json::Value;

use super::{BuiltPack, CatalogTarget, PackFiles, parse_manifest, write_bundle};
use crate::download::fetch_bytes;
use crate::error::PublishError;

/// Size of the resource at `url`, or `None` when the server does not have it.
fn probe_size(url: &str) -> Result<Option<u64>, PublishError> {
    match ureq::head(url).call() {
        Ok(response) => Ok(Some(
            response
                .header("Content-Length")
                .and_then(|len| len.trim().parse::<u64>().ok())
                .unwrap_or(0),
        )),
        Err(ureq::Error::Status(403 | 404, _)) => Ok(None),
        Err(err) => Err(PublishError::R2 {
            url: url.to_string(),
            reason: err.to_string(),
        }),
    }
}

/// `content.uri` of every tile in a `tileset.json` tree.
pub(super) fn tileset_content_uris(node: &Value, out: &mut Vec<String>) {
    if let Some(uri) = node.pointer("/content/uri").and_then(Value::as_str) {
        out.push(uri.to_string());
    }
    for child in node
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        tileset_content_uris(child, out);
    }
}

fn probe_pack_files(
    region_url: &str,
    manifest: &RegionManifest,
) -> Result<PackFiles, PublishError> {
    let mut files = PackFiles::new();
    let mut probe = |rel: &str| -> Result<bool, PublishError> {
        let size = probe_size(&format!("{region_url}/{rel}"))?;
        if let Some(size) = size {
            files.insert(rel.to_string(), size);
        }
        Ok(size.is_some())
    };
    probe("manifest.json")?;
    probe("trees.json")?;
    for art in &manifest.artifacts {
        probe(&art.path)?;
    }
    if probe("3dtiles/tileset.json")? {
        let location = format!("{region_url}/3dtiles/tileset.json");
        let tileset: Value = serde_json::from_slice(&fetch_bytes(&location)?)
            .map_err(|err| PublishError::Json(format!("{location}: {err}")))?;
        let mut uris = Vec::new();
        if let Some(root) = tileset.get("root") {
            tileset_content_uris(root, &mut uris);
        }
        for uri in uris {
            probe(&format!("3dtiles/{uri}"))?;
        }
    }
    Ok(files)
}

/// Compiles the catalog bundle of the regions `slugs` served under `remote_base` and writes
/// it to `out_dir`, with every URL absolute. Returns the catalog and the slugs that have no
/// `manifest.json` under the base, which are left out.
///
/// # Errors
///
/// Returns [`PublishError`] if a request fails for a reason other than a missing file, a
/// manifest cannot be parsed, or a file cannot be written.
pub fn write_remote_catalog_bundle(
    remote_base: &str,
    slugs: &[String],
    out_dir: &Path,
) -> Result<(GlobalPackCatalog, Vec<String>), PublishError> {
    let base = remote_base.trim().trim_end_matches('/');
    let mut packs = Vec::new();
    let mut missing = Vec::new();
    for slug in slugs {
        let region_url = format!("{base}/{slug}");
        let manifest_url = format!("{region_url}/manifest.json");
        if probe_size(&manifest_url)?.is_none() {
            missing.push(slug.clone());
            continue;
        }
        let manifest = parse_manifest(&fetch_bytes(&manifest_url)?, &manifest_url)?;
        packs.push(BuiltPack {
            files: probe_pack_files(&region_url, &manifest)?,
            served_as: Some(slug.clone()),
            manifest,
        });
    }
    let target = CatalogTarget {
        base_url: base,
        pack_prefix: "",
    };
    Ok((
        write_bundle(&packs, out_dir, target, super::StyleMode::Online)?,
        missing,
    ))
}
