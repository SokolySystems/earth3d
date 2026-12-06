//! One path through a published tileset, from its root document to a tile with a model. A
//! probe of a publisher's service reads a path where a build reads a region, so the documents
//! it fetches grow with the depth of the tree, not with its size.

use earth3d_core::GeoBbox;

use super::{
    Above, Keep, Nested, PlannedTile, SourceTile, TilesetPlan, UpAxis, Walk, fetch_document,
    is_tileset_reference, mirrorable, plan_tile, tile_region,
};
use crate::city_model::error::CityModelError;
use crate::city_model::frame::{IDENTITY, mul};
use crate::http_cache::HttpCache;

/// What a tileset's root document says about the whole tileset.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::city_model) struct RootSummary {
    /// Extent of the root tile.
    pub extent: GeoBbox,
    /// `asset.version` as published.
    pub version: Option<String>,
}

/// Reads the root document of the tileset at `url` and nothing below it.
///
/// # Errors
///
/// [`CityModelError`] when the document cannot be fetched or read, or its root tile's
/// bounding volume is not a region, sphere or box.
pub(in crate::city_model) fn root_summary(
    cache: &HttpCache,
    url: &str,
) -> Result<RootSummary, CityModelError> {
    let doc = fetch_document(cache, url)?;
    UpAxis::of(&doc.asset, url)?;
    let world = doc.root.transform.unwrap_or(IDENTITY);
    let [w, s, e, n, ..] = tile_region(&doc.root, &world, url)?;
    Ok(RootSummary {
        extent: GeoBbox {
            min_lon: w.to_degrees(),
            min_lat: s.to_degrees(),
            max_lon: e.to_degrees(),
            max_lat: n.to_degrees(),
        },
        version: doc.asset.version,
    })
}

/// Plans one path of the tileset at `url`, grafting every nested document on it: below each
/// tile, the child nearest `(lon°, lat°)` whose subtree has a model. With `mirror`, the path
/// must also be one a mirror can rewrite.
///
/// # Errors
///
/// As [`super::plan_tileset`] or, with `mirror`, [`super::plan_mirror`], for the tiles on the
/// path.
pub(in crate::city_model) fn plan_descent(
    cache: &HttpCache,
    url: &str,
    target: (f64, f64),
    mirror: bool,
) -> Result<TilesetPlan, CityModelError> {
    let doc = fetch_document(cache, url)?;
    let up_axis = UpAxis::of(&doc.asset, url)?;
    let walk = Walk {
        cache,
        keep: Keep::Toward(target),
        nested: Nested::Inline,
        up_axis,
    };
    let above = Above {
        depth: 0,
        model: false,
        world: IDENTITY,
    };
    let root = plan_tile(&walk, &doc.root, url, above)?.ok_or_else(|| CityModelError::Tileset {
        url: url.to_string(),
        reason: "the root tile was not planned".to_string(),
    })?;
    let plan = TilesetPlan {
        geometric_error: doc.geometric_error,
        up_axis,
        root,
    };
    if mirror {
        mirrorable(&plan, url)?;
    }
    Ok(plan)
}

/// Children tried below one tile before the tile is taken to lead nowhere, so a tree of empty
/// branches cannot turn a probe into a crawl.
const DESCENT_TRIES: usize = 3;

fn has_model(tile: &PlannedTile) -> bool {
    tile.content_url
        .as_deref()
        .is_some_and(|url| !is_tileset_reference(url))
        || tile.children.iter().any(has_model)
}

/// The planned subtree of the child nearest `target` that has a model, if one of the first
/// [`DESCENT_TRIES`] does.
pub(super) fn nearest_with_model(
    walk: &Walk<'_>,
    children: &[SourceTile],
    document_url: &str,
    (below, target): (Above, (f64, f64)),
) -> Result<Option<PlannedTile>, CityModelError> {
    for child in nearest_first(children, &below.world, target)
        .into_iter()
        .take(DESCENT_TRIES)
    {
        if let Some(planned) = plan_tile(walk, child, document_url, below)?
            && has_model(&planned)
        {
            return Ok(Some(planned));
        }
    }
    Ok(None)
}

/// `children` ordered by how far their regions lie from `(lon°, lat°)`; among those
/// containing the point, the one centred nearest it first. A child whose volume cannot be
/// read sorts last and is refused by [`plan_tile`] if the walk reaches it.
fn nearest_first<'a>(
    children: &'a [SourceTile],
    parent_world: &[f64; 16],
    (lon, lat): (f64, f64),
) -> Vec<&'a SourceTile> {
    let distances = |child: &SourceTile| {
        let world = child
            .transform
            .map_or(*parent_world, |m| mul(parent_world, &m));
        let [w, s, e, n, ..] = child.bounding_volume.region(&world)?;
        let (w, s) = (w.to_degrees(), s.to_degrees());
        let (e, n) = (e.to_degrees(), n.to_degrees());
        let outside = (w - lon)
            .max(lon - e)
            .max(0.0)
            .hypot((s - lat).max(lat - n).max(0.0));
        let off_centre = ((w + e) / 2.0 - lon).hypot((s + n) / 2.0 - lat);
        Some((outside, off_centre))
    };
    let mut ranked: Vec<((f64, f64), &SourceTile)> = children
        .iter()
        .map(|child| (distances(child).unwrap_or((f64::MAX, f64::MAX)), child))
        .collect();
    ranked.sort_by(|(a, _), (b, _)| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    ranked.into_iter().map(|(_, child)| child).collect()
}
