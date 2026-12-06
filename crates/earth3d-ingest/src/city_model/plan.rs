//! Walks a published 3D Tiles tileset, following nested tileset documents, and keeps the part
//! of its tile tree that intersects a region.

use earth3d_core::GeoBbox;
use serde::Deserialize;

use super::error::CityModelError;
use crate::http_cache::HttpCache;

#[derive(Deserialize)]
struct SourceTileset {
    #[serde(rename = "geometricError", default)]
    geometric_error: f64,
    root: SourceTile,
}

#[derive(Deserialize)]
struct SourceVolume {
    region: Option<[f64; 6]>,
}

#[derive(Deserialize)]
struct SourceContent {
    /// `url` is the spelling of tilesets written before 3D Tiles 1.0 was final.
    #[serde(alias = "url")]
    uri: String,
}

#[derive(Deserialize)]
struct SourceTile {
    #[serde(rename = "boundingVolume")]
    bounding_volume: SourceVolume,
    #[serde(rename = "geometricError", default)]
    geometric_error: f64,
    refine: Option<String>,
    transform: Option<Vec<f64>>,
    content: Option<SourceContent>,
    #[serde(default)]
    children: Vec<SourceTile>,
}

/// One kept tile of the source tree.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PlannedTile {
    /// `[west, south, east, north]` in radians, then minimum and maximum height in metres.
    pub region: [f64; 6],
    pub geometric_error: f64,
    pub refine: Option<String>,
    /// Absolute URL of the tile's renderable content.
    pub content_url: Option<String>,
    pub children: Vec<PlannedTile>,
}

impl PlannedTile {
    /// Geographic extent of the tile's region.
    pub(super) fn extent(&self) -> GeoBbox {
        let [w, s, e, n, ..] = self.region;
        GeoBbox {
            min_lon: w.to_degrees(),
            min_lat: s.to_degrees(),
            max_lon: e.to_degrees(),
            max_lat: n.to_degrees(),
        }
    }

    /// Every tile with content, depth first, flagged when it is the finest level kept, with
    /// its extent.
    pub(super) fn contents(&self) -> Vec<(&str, bool, GeoBbox)> {
        let mut out = Vec::new();
        let mut stack = vec![self];
        while let Some(tile) = stack.pop() {
            if let Some(url) = &tile.content_url {
                out.push((url.as_str(), tile.children.is_empty(), tile.extent()));
            }
            stack.extend(&tile.children);
        }
        out
    }
}

/// The kept tree of a tileset and the geometric error of its document.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TilesetPlan {
    pub geometric_error: f64,
    pub root: PlannedTile,
}

/// Resolves `reference` against the document at `base`.
pub(super) fn resolve_url(base: &str, reference: &str) -> String {
    if reference.contains("://") {
        return reference.to_string();
    }
    let (scheme_host, path) = match base.find("://").map(|i| i + 3) {
        Some(after) => match base.get(after..).and_then(|rest| rest.find('/')) {
            Some(slash) => base.split_at(after + slash),
            None => (base, "/"),
        },
        None => ("", base),
    };
    let path = path.split(['?', '#']).next().unwrap_or(path);
    let mut segments: Vec<&str> = if reference.starts_with('/') {
        Vec::new()
    } else {
        let mut dir: Vec<&str> = path.split('/').collect();
        dir.pop();
        dir
    };
    for part in reference.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                if segments.len() > 1 {
                    segments.pop();
                }
            }
            other => segments.push(other),
        }
    }
    let joined = segments.join("/");
    if joined.starts_with('/') {
        format!("{scheme_host}{joined}")
    } else {
        format!("{scheme_host}/{joined}")
    }
}

/// A tileset document names another tileset as content by a `.json` reference.
pub(super) fn is_tileset_reference(uri: &str) -> bool {
    uri.split(['?', '#'])
        .next()
        .is_some_and(|path| path.to_ascii_lowercase().ends_with(".json"))
}

/// Nested documents deeper than this are a reference cycle, not a tileset.
const MAX_DOCUMENT_DEPTH: u8 = 16;

/// What to do with a tile whose content is another tileset document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Nested {
    /// Fetch it and graft its tree in, so the plan is the whole tree over the region.
    Inline,
    /// Graft documents in until a tile above the reference has a model; below that, keep
    /// the reference as the tile's content. A renderer then has something to draw while it
    /// follows the reference, and the plan stays as small as the publisher's coarse levels.
    ReferenceBelowModels,
}

/// Fetches the tileset at `url` and, with [`Nested::Inline`], the documents it nests, keeping
/// the tiles whose region intersects `bbox`.
///
/// # Errors
///
/// [`CityModelError`] when a document cannot be fetched or read, or when a kept tile uses a
/// bounding volume other than a region or a transform (neither is translated).
pub(super) fn plan_tileset(
    cache: &HttpCache,
    url: &str,
    bbox: GeoBbox,
    nested: Nested,
) -> Result<Option<TilesetPlan>, CityModelError> {
    let doc = fetch_document(cache, url)?;
    let walk = Walk {
        cache,
        bbox,
        nested,
    };
    let root = plan_tile(&walk, &doc.root, url, (0, false))?;
    Ok(root.map(|root| TilesetPlan {
        geometric_error: doc.geometric_error,
        root,
    }))
}

fn fetch_document(cache: &HttpCache, url: &str) -> Result<SourceTileset, CityModelError> {
    let bytes = cache.get_bytes(url)?;
    serde_json::from_slice(&bytes).map_err(|err| CityModelError::Tileset {
        url: url.to_string(),
        reason: err.to_string(),
    })
}

struct Walk<'a> {
    cache: &'a HttpCache,
    bbox: GeoBbox,
    nested: Nested,
}

fn plan_tile(
    walk: &Walk<'_>,
    tile: &SourceTile,
    document_url: &str,
    (depth, model_above): (u8, bool),
) -> Result<Option<PlannedTile>, CityModelError> {
    let Some(region) = tile.bounding_volume.region else {
        return Err(CityModelError::unsupported(
            document_url,
            "a bounding volume other than `region`",
        ));
    };
    let mut planned = PlannedTile {
        region,
        geometric_error: tile.geometric_error,
        refine: tile.refine.clone(),
        content_url: None,
        children: Vec::new(),
    };
    if !planned.extent().intersects(&walk.bbox) {
        return Ok(None);
    }
    if tile.transform.as_ref().is_some_and(|m| !is_identity(m)) {
        return Err(CityModelError::unsupported(
            document_url,
            "a tile transform",
        ));
    }
    if let Some(content) = &tile.content {
        let url = resolve_url(document_url, &content.uri);
        if is_tileset_reference(&content.uri) && (walk.nested == Nested::Inline || !model_above) {
            if depth >= MAX_DOCUMENT_DEPTH {
                return Err(CityModelError::Tileset {
                    url,
                    reason: "tileset documents nested too deeply".to_string(),
                });
            }
            // A tile that points at another document cannot have children of its own, so the
            // nested root takes that place and the tree stays one document.
            let nested = fetch_document(walk.cache, &url)?;
            let child = plan_tile(
                walk,
                &nested.root,
                &url,
                (depth.wrapping_add(1), model_above),
            )?;
            planned.children.extend(child);
        } else {
            planned.content_url = Some(url);
        }
    }
    let model_below = model_above || planned.content_url.is_some();
    for child in &tile.children {
        planned
            .children
            .extend(plan_tile(walk, child, document_url, (depth, model_below))?);
    }
    Ok(Some(planned))
}

fn is_identity(matrix: &[f64]) -> bool {
    matrix.len() == 16
        && matrix
            .iter()
            .enumerate()
            .all(|(i, v)| (v - if i % 5 == 0 { 1.0 } else { 0.0 }).abs() < 1e-12)
}
