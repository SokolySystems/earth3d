//! Layers whose tiles are copied unchanged into the store: which of the publisher's files a
//! region needs, where each lives inside the copy, and the region's index turned from the
//! publisher's URLs to the copy's.
//!
//! The copy keeps the publisher's paths, so the nested tileset documents can be copied byte
//! for byte and still name their tiles. Such a document also names tiles outside the region,
//! which the copy does not hold: a viewer keeps to the region the layer's manifest hint
//! states.

use std::collections::BTreeMap;
use std::path::Path;

use earth3d_core::{CityModelLayer, GeoBbox, TilesetJson, TilesetTile};

use super::error::{CityModelError, io_error};
use super::plan::{Nested, PlannedTile, plan_tileset};
use crate::http_cache::HttpCache;

/// One file of a publisher to copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RehostObject {
    /// Where the publisher serves it.
    pub url: String,
    /// Its path inside the copy: the publisher's path below the root tileset's directory.
    pub rel: String,
}

/// The publisher's files a region needs from a rehosted layer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RehostPlan {
    /// Tiles with a model.
    pub tile_count: usize,
    /// Nested tileset documents a viewer of the region's index fetches.
    pub document_count: usize,
    /// Every file, ordered by path.
    pub objects: Vec<RehostObject>,
}

/// Directory URL of a tileset document, without the trailing slash.
fn directory_of(tileset_url: &str) -> &str {
    let path = tileset_url.split(['?', '#']).next().unwrap_or(tileset_url);
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Path of `url` inside the copy of the tileset at `tileset_url`; `None` for a URL that is
/// not below the tileset's directory.
fn path_below<'a>(tileset_url: &str, url: &'a str) -> Option<&'a str> {
    let dir = directory_of(tileset_url);
    if dir.is_empty() {
        return None;
    }
    url.strip_prefix(dir)?.strip_prefix('/')
}

/// `url` up to its query or fragment.
fn without_query(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

/// Records that the copy holds the file at `url` under `rel`.
///
/// # Errors
///
/// [`CityModelError::Unsupported`] when another address with the same path and a different
/// query is already recorded: the copy would hold one of two files that may differ.
fn record(
    files: &mut BTreeMap<String, String>,
    rel: String,
    url: &str,
) -> Result<(), CityModelError> {
    match files.get(&rel) {
        Some(known) if known != url => Err(CityModelError::unsupported(
            url,
            format!(
                "a file that differs from {known} only in its query, which a rehosted copy cannot tell apart"
            ),
        )),
        _ => {
            files.insert(rel, url.to_string());
            Ok(())
        }
    }
}

/// A path the copy can keep as an object key and a relative URL at once: plain segments of
/// characters that mean the same in both. A plus sign is one of them, since a URL path, unlike
/// a query, reads it literally, and mesh exporters write signed grid numbers into file names.
fn is_plain_path(rel: &str) -> bool {
    !rel.is_empty()
        && rel.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        })
}

/// Path inside the copy of the publisher's file at `url`.
///
/// # Errors
///
/// [`CityModelError::Unsupported`] for a file outside the root tileset's directory, or whose
/// path carries a character that an object key and a relative URL read differently. Such a
/// file is never renamed: the documents copied beside it name it by its published path. A
/// query is left out of the path: a store of plain objects answers a request for the path
/// whatever query follows it, so the documents' references still reach the file.
fn rel_path(tileset_url: &str, url: &str) -> Result<String, CityModelError> {
    path_below(tileset_url, without_query(url))
        .filter(|rel| is_plain_path(rel))
        .map(str::to_string)
        .ok_or_else(|| {
            CityModelError::unsupported(
                url,
                format!(
                    "a file a rehosted copy cannot keep under its published path below {}/",
                    directory_of(tileset_url)
                ),
            )
        })
}

fn collect(
    tile: &PlannedTile,
    model_above: bool,
    tileset_url: &str,
    (tiles, documents): (&mut BTreeMap<String, String>, &mut BTreeMap<String, String>),
) -> Result<(), CityModelError> {
    if let Some(url) = &tile.content_url {
        record(tiles, rel_path(tileset_url, url)?, url)?;
    }
    // A document above every model is written into the region's index instead of being
    // referenced, so no viewer asks for it.
    if let Some(url) = tile.grafted_url.as_ref().filter(|_| model_above) {
        record(documents, rel_path(tileset_url, url)?, url)?;
    }
    let below = model_above || tile.content_url.is_some();
    for child in &tile.children {
        collect(child, below, tileset_url, (tiles, documents))?;
    }
    Ok(())
}

/// Walks the whole tile tree of `layer` over `bbox`, through every nested document, and
/// lists what a copy for that region holds: every tile whose volume intersects `bbox`, and
/// every nested document the region's index refers to, directly or through another.
///
/// Returns `None` when the published tileset has no tile over `bbox`.
///
/// # Errors
///
/// [`CityModelError`] when a document cannot be fetched or read, or a file lies outside the
/// root tileset's directory.
pub fn plan_rehost(
    cache: &HttpCache,
    layer: &CityModelLayer,
    bbox: GeoBbox,
) -> Result<Option<RehostPlan>, CityModelError> {
    let Some(plan) = plan_tileset(cache, layer.tileset_url, bbox, Nested::Inline)? else {
        return Ok(None);
    };
    let (mut tiles, mut documents) = (BTreeMap::new(), BTreeMap::new());
    collect(
        &plan.root,
        false,
        layer.tileset_url,
        (&mut tiles, &mut documents),
    )?;
    let (tile_count, document_count) = (tiles.len(), documents.len());
    tiles.append(&mut documents);
    Ok(Some(RehostPlan {
        tile_count,
        document_count,
        objects: tiles
            .into_iter()
            .map(|(rel, url)| RehostObject { url, rel })
            .collect(),
    }))
}

fn point_tile(
    tile: &mut TilesetTile,
    tileset_url: &str,
    copy_base: &str,
    named: &mut Vec<String>,
) -> Result<(), CityModelError> {
    if let Some(content) = &mut tile.content
        && path_below(tileset_url, without_query(&content.uri)).is_some()
    {
        let rel = rel_path(tileset_url, &content.uri)?;
        content.uri = format!("{}/{rel}", copy_base.trim_end_matches('/'));
        named.push(rel);
    }
    for child in &mut tile.children {
        point_tile(child, tileset_url, copy_base, named)?;
    }
    Ok(())
}

/// Turns every content URI of `index` that names a file of the tileset at `tileset_url` into
/// `copy_base` + the file's path inside the copy, and returns those paths. URIs that name
/// anything else, as those of an index already turned do, are left alone.
///
/// # Errors
///
/// [`CityModelError::Unsupported`] when a named file has no path inside the copy.
pub fn point_index_at_copy(
    index: &mut TilesetJson,
    tileset_url: &str,
    copy_base: &str,
) -> Result<Vec<String>, CityModelError> {
    let mut named = Vec::new();
    point_tile(&mut index.root, tileset_url, copy_base, &mut named)?;
    Ok(named)
}

/// Rewrites `layer_dir/tileset.json`, an index of the tileset at `tileset_url`, to name the
/// copy at `copy_base` (a URL relative to the index, or an absolute one). Nothing is written
/// unless `copied` holds for every file the index names, so an index never points at a copy
/// that lacks one of them.
///
/// Returns how many content URIs were turned.
///
/// # Errors
///
/// [`CityModelError`] when the index cannot be read or written, or names a file that has no
/// path inside the copy or that `copied` does not hold for.
pub fn rehost_index(
    layer_dir: &Path,
    tileset_url: &str,
    copy_base: &str,
    copied: &dyn Fn(&str) -> bool,
) -> Result<usize, CityModelError> {
    let path = layer_dir.join("tileset.json");
    let unreadable = |reason: String| CityModelError::Tileset {
        url: path.display().to_string(),
        reason,
    };
    let bytes = std::fs::read(&path).map_err(io_error(&path))?;
    let mut index: TilesetJson =
        serde_json::from_slice(&bytes).map_err(|err| unreadable(err.to_string()))?;
    let named = point_index_at_copy(&mut index, tileset_url, copy_base)?;
    if let Some(missing) = named.iter().find(|rel| !copied(rel)) {
        return Err(unreadable(format!(
            "the index names {missing}, which the copy does not hold"
        )));
    }
    let bytes = serde_json::to_vec(&index).map_err(|err| unreadable(err.to_string()))?;
    // Replaced in one step, so a publish never reads half an index.
    let part = layer_dir.join("tileset.json.part");
    std::fs::write(&part, &bytes).map_err(io_error(&part))?;
    std::fs::rename(&part, &path).map_err(io_error(&path))?;
    Ok(named.len())
}
