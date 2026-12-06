//! Walks a published 3D Tiles tileset, following nested tileset documents, and keeps the part
//! of its tile tree that intersects a region.

use earth3d_core::GeoBbox;
use serde::Deserialize;

use super::error::CityModelError;
use super::frame::{IDENTITY, mul};
use super::volume::SourceVolume;
use crate::http_cache::HttpCache;

mod descent;

pub(super) use self::descent::{plan_descent, root_summary};

#[derive(Deserialize)]
struct SourceTileset {
    #[serde(default)]
    asset: SourceAsset,
    #[serde(rename = "geometricError", default)]
    geometric_error: f64,
    root: SourceTile,
}

#[derive(Default, Deserialize)]
struct SourceAsset {
    version: Option<String>,
    #[serde(rename = "gltfUpAxis")]
    gltf_up_axis: Option<String>,
}

/// The axis a tileset's glTF models point up along. Tiles are placed in a Z-up frame, so
/// every other axis is turned onto Z before the tile transform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UpAxis {
    X,
    /// What glTF itself specifies, and what a tileset that says nothing means.
    Y,
    Z,
}

impl UpAxis {
    fn of(asset: &SourceAsset, url: &str) -> Result<Self, CityModelError> {
        match asset.gltf_up_axis.as_deref().map(str::to_ascii_uppercase) {
            None => Ok(Self::Y),
            Some(axis) => match axis.as_str() {
                "X" => Ok(Self::X),
                "Y" => Ok(Self::Y),
                "Z" => Ok(Self::Z),
                other => Err(CityModelError::Tileset {
                    url: url.to_string(),
                    reason: format!("gltfUpAxis {other:?} is not an axis"),
                }),
            },
        }
    }

    /// The `asset.gltfUpAxis` value that states this axis; `None` for the default.
    pub(super) const fn declared(self) -> Option<&'static str> {
        match self {
            Self::X => Some("X"),
            Self::Y => None,
            Self::Z => Some("Z"),
        }
    }

    /// A model-space point in the Z-up frame its tile is placed in.
    pub(super) const fn to_z_up(self, p: [f64; 3]) -> [f64; 3] {
        match self {
            Self::X => [-p[2], p[1], p[0]],
            Self::Y => [p[0], -p[2], p[1]],
            Self::Z => p,
        }
    }
}

#[derive(Deserialize)]
#[serde(try_from = "ContentAddress")]
struct SourceContent {
    uri: String,
}

/// A content entry as publishers write it: `url` is the spelling of tilesets written before
/// 3D Tiles 1.0 was final, and some exporters write both spellings side by side.
#[derive(Deserialize)]
struct ContentAddress {
    uri: Option<String>,
    url: Option<String>,
}

impl TryFrom<ContentAddress> for SourceContent {
    type Error = &'static str;

    fn try_from(address: ContentAddress) -> Result<Self, Self::Error> {
        address
            .uri
            .or(address.url)
            .map(|uri| Self { uri })
            .ok_or("tile content names neither `uri` nor `url`")
    }
}

#[derive(Deserialize)]
struct SourceTile {
    #[serde(rename = "boundingVolume")]
    bounding_volume: SourceVolume,
    #[serde(rename = "geometricError", default)]
    geometric_error: f64,
    refine: Option<String>,
    transform: Option<[f64; 16]>,
    content: Option<SourceContent>,
    #[serde(default)]
    children: Vec<SourceTile>,
}

/// One kept tile of the source tree.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PlannedTile {
    /// `[west, south, east, north]` in radians, then minimum and maximum height in metres:
    /// the published region, or one containing the published sphere or box.
    pub region: [f64; 6],
    pub geometric_error: f64,
    pub refine: Option<String>,
    /// The tile's own transform as published, when it moves anything.
    pub transform: Option<[f64; 16]>,
    /// Product of the transforms from the root down to this tile: what places its content.
    pub world: [f64; 16],
    /// Absolute URL of the tile's renderable content.
    pub content_url: Option<String>,
    /// Absolute URL of the nested tileset document that was this tile's content and whose
    /// tree was grafted below it, whether or not any of that tree was kept.
    pub grafted_url: Option<String>,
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

/// The kept tree of a tileset, with the geometric error and model up-axis of its document.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TilesetPlan {
    pub geometric_error: f64,
    pub up_axis: UpAxis,
    pub root: PlannedTile,
}

impl TilesetPlan {
    /// Whether any kept tile is moved by a transform.
    pub(super) fn is_transformed(&self) -> bool {
        let mut stack = vec![&self.root];
        while let Some(tile) = stack.pop() {
            if tile.transform.is_some() {
                return true;
            }
            stack.extend(&tile.children);
        }
        false
    }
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
/// [`CityModelError`] when a document cannot be fetched or read, a tile's bounding volume is
/// not a region, sphere or box, or a grafted document's models point up along another axis
/// than the root document's.
pub(super) fn plan_tileset(
    cache: &HttpCache,
    url: &str,
    bbox: GeoBbox,
    nested: Nested,
) -> Result<Option<TilesetPlan>, CityModelError> {
    let doc = fetch_document(cache, url)?;
    let up_axis = UpAxis::of(&doc.asset, url)?;
    let walk = Walk {
        cache,
        keep: Keep::Over(bbox),
        nested,
        up_axis,
    };
    let above = Above {
        depth: 0,
        model: false,
        world: IDENTITY,
    };
    let root = plan_tile(&walk, &doc.root, url, above)?;
    Ok(root.map(|root| TilesetPlan {
        geometric_error: doc.geometric_error,
        up_axis,
        root,
    }))
}

/// Plans the whole tree of the tileset at `url` over `bbox` for a mirror, which rewrites
/// every tile as a Y-up glTF placed by a translation of its own.
///
/// # Errors
///
/// As [`plan_tileset`], and when a kept tile is moved by a tile transform or the models
/// point up along another axis than Y: a mirror translates neither.
pub(super) fn plan_mirror(
    cache: &HttpCache,
    url: &str,
    bbox: GeoBbox,
) -> Result<Option<TilesetPlan>, CityModelError> {
    let plan = plan_tileset(cache, url, bbox, Nested::Inline)?;
    if let Some(plan) = &plan {
        mirrorable(plan, url)?;
    }
    Ok(plan)
}

fn mirrorable(plan: &TilesetPlan, url: &str) -> Result<(), CityModelError> {
    if plan.is_transformed() {
        return Err(CityModelError::unsupported(url, "a tile transform"));
    }
    if plan.up_axis != UpAxis::Y {
        return Err(CityModelError::unsupported(
            url,
            "glTF models that are not Y-up",
        ));
    }
    Ok(())
}

fn fetch_document(cache: &HttpCache, url: &str) -> Result<SourceTileset, CityModelError> {
    let bytes = cache.get_bytes(url)?;
    serde_json::from_slice(&bytes).map_err(|err| CityModelError::Tileset {
        url: url.to_string(),
        reason: err.to_string(),
    })
}

/// Which tiles of the tree a walk keeps.
#[derive(Clone, Copy)]
enum Keep {
    /// Every tile whose region intersects the box.
    Over(GeoBbox),
    /// One path: below each tile, the child nearest the point `(lon°, lat°)` whose subtree
    /// has a model.
    Toward((f64, f64)),
}

struct Walk<'a> {
    cache: &'a HttpCache,
    keep: Keep,
    nested: Nested,
    up_axis: UpAxis,
}

/// What a tile inherits from the tiles above it.
#[derive(Clone, Copy)]
struct Above {
    /// Documents grafted so far.
    depth: u8,
    /// Whether a tile above has a model.
    model: bool,
    /// Accumulated transform of the parent.
    world: [f64; 16],
}

fn plan_tile(
    walk: &Walk<'_>,
    tile: &SourceTile,
    document_url: &str,
    above: Above,
) -> Result<Option<PlannedTile>, CityModelError> {
    let transform = tile.transform.filter(|m| !is_identity(m));
    let world = transform.map_or(above.world, |m| mul(&above.world, &m));
    let region = tile_region(tile, &world, document_url)?;
    let mut planned = PlannedTile {
        region,
        geometric_error: tile.geometric_error,
        refine: tile.refine.clone(),
        transform,
        world,
        content_url: None,
        grafted_url: None,
        children: Vec::new(),
    };
    if let Keep::Over(bbox) = walk.keep
        && !planned.extent().intersects(&bbox)
    {
        return Ok(None);
    }
    let (depth, model_above) = (above.depth, above.model);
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
            if UpAxis::of(&nested.asset, &url)? != walk.up_axis {
                // The grafted tiles would be read with the root document's axis.
                return Err(CityModelError::unsupported(
                    &url,
                    "a nested tileset whose gltfUpAxis differs from its parent's",
                ));
            }
            let below = Above {
                depth: depth.wrapping_add(1),
                model: model_above,
                world,
            };
            planned
                .children
                .extend(plan_tile(walk, &nested.root, &url, below)?);
            planned.grafted_url = Some(url);
        } else {
            planned.content_url = Some(url);
        }
    }
    let below = Above {
        depth,
        model: model_above || planned.content_url.is_some(),
        world,
    };
    match walk.keep {
        Keep::Over(_) => {
            for child in &tile.children {
                planned
                    .children
                    .extend(plan_tile(walk, child, document_url, below)?);
            }
        }
        Keep::Toward(target) => planned.children.extend(descent::nearest_with_model(
            walk,
            &tile.children,
            document_url,
            (below, target),
        )?),
    }
    Ok(Some(planned))
}

fn tile_region(
    tile: &SourceTile,
    world: &[f64; 16],
    document_url: &str,
) -> Result<[f64; 6], CityModelError> {
    tile.bounding_volume.region(world).ok_or_else(|| {
        CityModelError::unsupported(
            document_url,
            "a bounding volume other than `region`, `sphere` or `box`",
        )
    })
}

fn is_identity(matrix: &[f64; 16]) -> bool {
    matrix
        .iter()
        .zip(&IDENTITY)
        .all(|(v, identity)| (v - identity).abs() < 1e-12)
}
