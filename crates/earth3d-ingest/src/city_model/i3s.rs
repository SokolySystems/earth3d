//! Reads an OGC I3S integrated-mesh scene layer as the tree of tiles a mirror writes.
//!
//! Only what open city meshes are served as is read: a node-page index in WGS 84 degrees,
//! uncompressed geometry buffers and JPEG textures. Anything else is refused by name, so a
//! layer is either mirrored whole or not at all.

mod document;
mod node;

use std::collections::HashMap;
use std::f64::consts::PI;

use earth3d_core::GeoBbox;

use self::document::{LayerShape, Node, read_layer, read_page};
use super::error::CityModelError;
use super::frame::translation_matrix;
use super::plan::{PlannedTile, TilesetPlan, UpAxis};
use crate::http_cache::HttpCache;

pub(super) use self::node::{NodeContent, convert_node};

/// The screen error, in pixels, at which 3D Tiles viewers replace a tile with its children.
/// I3S states when to replace a node as a size on screen; the two meet at this figure.
const SCREEN_ERROR_PIXELS: f64 = 16.0;
const EQUATORIAL_RADIUS_M: f64 = 6_378_137.0;

/// What each kept node's model is read from, by the content address the plan gives it.
pub(super) type I3sNodes = HashMap<String, NodeContent>;

/// The kept tree of a scene layer and where its models come from.
pub(super) struct I3sPlan {
    pub plan: TilesetPlan,
    pub nodes: I3sNodes,
}

/// A sphere of `radius` metres around `[lon°, lat°, height]` as a region in radians.
fn sphere_region(center: [f64; 3], radius: f64) -> [f64; 6] {
    let [lon, lat, height] = center;
    let d_lat = radius / EQUATORIAL_RADIUS_M;
    let d_lon = d_lat / lat.to_radians().cos().abs().max(1e-6);
    [
        lon.to_radians() - d_lon,
        lat.to_radians() - d_lat,
        lon.to_radians() + d_lon,
        lat.to_radians() + d_lat,
        height - radius,
        height + radius,
    ]
}

fn union(a: [f64; 6], b: [f64; 6]) -> [f64; 6] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
        a[4].min(b[4]),
        a[5].max(b[5]),
    ]
}

fn over(region: [f64; 6], bbox: GeoBbox) -> bool {
    let [w, s, e, n, ..] = region;
    w.to_degrees() <= bbox.max_lon
        && e.to_degrees() >= bbox.min_lon
        && s.to_degrees() <= bbox.max_lat
        && n.to_degrees() >= bbox.min_lat
}

/// The 3D Tiles geometric error of a node that gives way to its children once its bounding
/// sphere covers `threshold` square pixels. A viewer refines a tile when its error, scaled
/// to the screen, passes [`SCREEN_ERROR_PIXELS`]; the sphere's diameter scales the same way,
/// so the error is the diameter in the ratio of that figure to the stated diameter on
/// screen. A node that states no size is always replaced.
fn geometric_error(radius: f64, threshold: Option<f64>) -> f64 {
    let diameter_pixels = threshold
        .filter(|t| t.is_finite() && *t > 0.0)
        .map_or(1.0, |t| (t / (PI * 0.25)).sqrt());
    SCREEN_ERROR_PIXELS * 2.0 * radius / diameter_pixels.max(1.0)
}

struct Walk<'a> {
    cache: &'a HttpCache,
    layer_url: &'a str,
    bbox: GeoBbox,
    shape: LayerShape,
    pages: HashMap<usize, Vec<Node>>,
    nodes: I3sNodes,
}

impl Walk<'_> {
    fn node(&mut self, index: usize) -> Result<Node, CityModelError> {
        let per_page = self.shape.nodes_per_page.max(1);
        let page = index / per_page;
        if !self.pages.contains_key(&page) {
            let nodes = read_page(self.cache, self.layer_url, page)?;
            self.pages.insert(page, nodes);
        }
        self.pages
            .get(&page)
            .and_then(|nodes| nodes.get(index % per_page))
            .cloned()
            .ok_or_else(|| CityModelError::Tileset {
                url: self.layer_url.to_string(),
                reason: format!("node {index} is not in node page {page}"),
            })
    }

    /// The tile of node `index` and of what is kept below it, or nothing when the node lies
    /// outside the box.
    fn visit(&mut self, index: usize) -> Result<Option<PlannedTile>, CityModelError> {
        let node = self.node(index)?;
        let radius = node.obb.radius();
        let mut region = sphere_region(node.obb.center, radius);
        if !over(region, self.bbox) {
            return Ok(None);
        }
        let mut children = Vec::new();
        for child in &node.children {
            if let Some(tile) = self.visit(*child)? {
                region = union(region, tile.region);
                children.push(tile);
            }
        }
        let content_url = match &node.mesh {
            Some(mesh) => {
                let url = format!("{}/nodes/{index}", self.layer_url);
                let content = self.shape.content(self.layer_url, node.obb.center, mesh)?;
                self.nodes.insert(url.clone(), content);
                Some(url)
            }
            None => None,
        };
        Ok(Some(PlannedTile {
            region,
            geometric_error: if children.is_empty() {
                0.0
            } else {
                geometric_error(radius, node.lod_threshold)
            },
            refine: None,
            transform: None,
            world: translation_matrix([0.0; 3]),
            content_url,
            grafted_url: None,
            children,
        }))
    }
}

/// Plans the nodes of the scene layer at `layer_url` that lie over `bbox`. Returns `None`
/// when no node with a model does.
///
/// # Errors
///
/// [`CityModelError`] when the layer or a node page cannot be fetched or read, and
/// [`CityModelError::Unsupported`] for a layer that is not an integrated mesh in WGS 84
/// degrees with uncompressed geometry, JPEG textures and node pages.
pub(super) fn plan_i3s(
    cache: &HttpCache,
    layer_url: &str,
    bbox: GeoBbox,
) -> Result<Option<I3sPlan>, CityModelError> {
    let layer_url = layer_url.trim_end_matches('/');
    let mut walk = Walk {
        cache,
        layer_url,
        bbox,
        shape: read_layer(cache, layer_url)?,
        pages: HashMap::new(),
        nodes: HashMap::new(),
    };
    let Some(mut root) = walk.visit(0)? else {
        return Ok(None);
    };
    if walk.nodes.is_empty() {
        return Ok(None);
    }
    root.refine = Some("REPLACE".to_string());
    Ok(Some(I3sPlan {
        plan: TilesetPlan {
            geometric_error: root.geometric_error,
            up_axis: UpAxis::Y,
            root,
        },
        nodes: walk.nodes,
    }))
}
