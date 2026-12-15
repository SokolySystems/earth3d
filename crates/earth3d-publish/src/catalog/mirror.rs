//! A site that shows regions hosted elsewhere keeps a copy of the published catalog whose
//! URLs are absolute, so pages on the site's own origin reach the data on the store's.

use std::path::Path;

use earth3d_core::pack_catalog::GlobalPackCatalog;

use super::write_catalog_documents;
use crate::download::{fetch_bytes, resolve_catalog_root, resolve_url};
use crate::error::PublishError;

/// Rewrites every URL of `catalog`, which was read from `catalog_url`, to an absolute one.
pub(super) fn absolutize(catalog: &mut GlobalPackCatalog, catalog_url: &str) {
    let root = resolve_catalog_root(catalog_url);
    for urls in catalog.entries.iter_mut().filter_map(|e| e.urls.as_mut()) {
        for url in urls.each_mut() {
            *url = resolve_url(&root, url);
        }
    }
    if let Some(schema) = catalog.schema.as_mut() {
        *schema = resolve_url(&format!("{root}/data"), schema);
    }
    catalog.base_url = root;
}

/// Fetches the catalog published at `catalog_url` and writes a copy with absolute URLs to
/// `out_dir`, with the coverage `GeoJSON` and globe style derived from it. Region styles and
/// `TileJSON` stay where they are published; the copy links to them.
///
/// # Errors
///
/// Returns [`PublishError::Catalog`] if the document is not a schema-2 catalog or lists no
/// built region, and other [`PublishError`]s if it cannot be fetched or written.
pub fn mirror_catalog(
    catalog_url: &str,
    out_dir: &Path,
) -> Result<GlobalPackCatalog, PublishError> {
    let refuse = |reason: String| PublishError::Catalog {
        url: catalog_url.to_string(),
        reason,
    };
    let mut catalog: GlobalPackCatalog = serde_json::from_slice(&fetch_bytes(catalog_url)?)
        .map_err(|err| refuse(format!("not a catalog document: {err}")))?;
    if catalog.schema_version != 2 {
        return Err(refuse(format!(
            "schema_version {} is not 2",
            catalog.schema_version
        )));
    }
    if catalog.built().next().is_none() {
        return Err(refuse("the catalog lists no built region".to_string()));
    }
    absolutize(&mut catalog, catalog_url);
    // The coverage GeoJSON is written beside this copy, so the globe style finds it there.
    let store_root = std::mem::replace(&mut catalog.base_url, ".".to_string());
    let written = write_catalog_documents(&catalog, super::StyleMode::Online, out_dir);
    catalog.base_url = store_root;
    written?;
    super::write_json(&out_dir.join("data").join("catalog.json"), &catalog)?;
    Ok(catalog)
}
