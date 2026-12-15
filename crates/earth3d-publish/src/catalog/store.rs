//! Regions read from an S3-compatible store: the listing says which regions exist and which
//! files each one serves, so the catalog describes the store as it is.

use std::path::Path;

use earth3d_core::pack_catalog::GlobalPackCatalog;

use super::{BuiltPack, CatalogTarget, PackFiles, parse_manifest, write_bundle};
use crate::error::PublishError;
use crate::r2::{StoreClient, StoredObject};
use crate::region_list::RESERVED_SLUGS;

/// Files of the region directory `dir_prefix` (ending in `/`) among `objects`.
pub(super) fn pack_files(objects: &[StoredObject], dir_prefix: &str) -> PackFiles {
    objects
        .iter()
        .filter_map(|object| {
            let rel = object.key.strip_prefix(dir_prefix)?;
            (!rel.is_empty()).then(|| (rel.to_string(), object.size_bytes))
        })
        .collect()
}

/// `root` as a key prefix: empty for the bucket root, else ending in exactly one `/`.
pub(super) fn directory_prefix(root: &str) -> String {
    let trimmed = root.trim_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}/")
    }
}

fn packs_from_store(client: &StoreClient, root: &str) -> Result<Vec<BuiltPack>, PublishError> {
    let root = directory_prefix(root);
    let mut names = client.list_directories(&root)?;
    names.sort();
    let mut packs = Vec::new();
    // No region is named like a directory of the prefix itself, and the rehosted city models
    // among them hold tens of thousands of objects that a listing would page through.
    let regions = names
        .into_iter()
        .filter(|name| !RESERVED_SLUGS.contains(&name.as_str()));
    for name in regions {
        let dir_prefix = format!("{root}{name}/");
        let files = pack_files(&client.list_objects(&dir_prefix)?, &dir_prefix);
        // A directory without a manifest is not a region: the catalog's own `data/` and
        // `styles/`, or a region whose first publish has not reached its manifest.
        if !files.contains_key("manifest.json") {
            continue;
        }
        let manifest_key = format!("{dir_prefix}manifest.json");
        let manifest = parse_manifest(&client.get_object(&manifest_key)?, &manifest_key)?;
        packs.push(BuiltPack {
            files,
            served_as: Some(name),
            manifest,
        });
    }
    Ok(packs)
}

/// Compiles the catalog bundle of every region published under `root` in the store and writes
/// it to `out_dir`. `base_url` is the public URL of `root`, or `"."` for a catalog whose URLs
/// are relative to wherever `root` is served.
///
/// # Errors
///
/// Returns [`PublishError`] if the store cannot be listed, a manifest cannot be fetched or
/// parsed, or a file cannot be written.
pub fn write_store_catalog_bundle(
    client: &StoreClient,
    root: &str,
    out_dir: &Path,
    base_url: &str,
) -> Result<GlobalPackCatalog, PublishError> {
    let target = CatalogTarget {
        base_url,
        pack_prefix: "",
    };
    write_bundle(
        &packs_from_store(client, root)?,
        out_dir,
        target,
        super::StyleMode::Online,
    )
}
