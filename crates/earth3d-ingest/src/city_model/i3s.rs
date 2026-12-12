//! Reads an OGC I3S integrated-mesh scene layer as the tree of tiles a mirror writes.
//!
//! Only what open city meshes are served as is read: a node-page index in WGS 84 degrees or
//! Web Mercator, uncompressed geometry buffers and JPEG textures. Anything else is refused by name, so a
//! layer is either mirrored whole or not at all.

mod document;
mod node;

use std::collections::HashMap;

use earth3d_core::GeoBbox;

use self::document::{LayerShape, LodMeasure, Node, read_layer, read_page};
use super::error::CityModelError;
use super::frame::translation_matrix;
use super::plan::{PlannedTile, TilesetPlan, UpAxis};
use super::survey::{ground_of, survey_level};
use crate::http_cache::HttpCache;

pub(super) use self::node::{NodeContent, convert_node, node_vertices};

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
/// sphere reaches the size `threshold` states in `measure`. A viewer refines a tile when its error, scaled
/// to the screen, passes [`SCREEN_ERROR_PIXELS`]; the sphere's diameter scales the same way,
/// so the error is the diameter in the ratio of that figure to the stated diameter on
/// screen. A node that states no size is always replaced.
fn geometric_error(radius: f64, threshold: Option<f64>, measure: LodMeasure) -> f64 {
    let diameter_pixels = threshold
        .filter(|t| t.is_finite() && *t > 0.0)
        .map_or(1.0, |t| measure.diameter_pixels(t));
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
            let nodes = read_page(self.cache, self.layer_url, page, self.shape.frame)?;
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
                let content = self.shape.content(self.layer_url, &node.obb, mesh)?;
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
                geometric_error(radius, node.lod_threshold, self.shape.lod)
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

/// Ground height of the planned scene, measured as the build's height survey measures a
/// tileset: on the few nodes of the deepest level that covers the region with a handful.
///
/// # Errors
///
/// [`CityModelError`] when one of those nodes cannot be fetched or read.
pub(super) fn scene_ground(
    cache: &HttpCache,
    plan: &TilesetPlan,
    nodes: &I3sNodes,
) -> Result<Option<f64>, CityModelError> {
    let mut vertices = Vec::new();
    for tile in survey_level(&plan.root) {
        if let Some(node) = tile.content_url.as_deref().and_then(|url| nodes.get(url)) {
            vertices.extend(node_vertices(cache, node)?);
        }
    }
    Ok(ground_of(&vertices))
}

/// One node with a model, reached from the root of a scene layer.
pub(super) struct SceneLeaf {
    /// The extent the layer states, or the root node's when it states none.
    pub extent: GeoBbox,
    /// Nodes between the root and this one.
    pub depth: usize,
    pub url: String,
    pub content: NodeContent,
}

fn metres_between(a: [f64; 3], (lon, lat): (f64, f64)) -> f64 {
    let east = (a[0] - lon).to_radians() * a[1].to_radians().cos();
    let north = (a[1] - lat).to_radians();
    EQUATORIAL_RADIUS_M * east.hypot(north)
}

/// Walks the scene layer at `layer_url` from its root toward the centre of its extent and
/// returns the last node with a model on the way. Below each node the walk takes the
/// largest child whose sphere holds the centre, or the nearest when none does, so it ends
/// on a node of ordinary size and not on a sliver.
///
/// # Errors
///
/// As [`plan_i3s`], and [`CityModelError::Unsupported`] when no node on the way has a model.
pub(super) fn descend_scene(
    cache: &HttpCache,
    layer_url: &str,
) -> Result<SceneLeaf, CityModelError> {
    let layer_url = layer_url.trim_end_matches('/');
    let world = GeoBbox {
        min_lon: -180.0,
        min_lat: -90.0,
        max_lon: 180.0,
        max_lat: 90.0,
    };
    let mut walk = Walk {
        cache,
        layer_url,
        bbox: world,
        shape: read_layer(cache, layer_url)?,
        pages: HashMap::new(),
        nodes: HashMap::new(),
    };
    let root = walk.node(0)?;
    let extent = walk
        .shape
        .extent
        .unwrap_or_else(|| region_extent(sphere_region(root.obb.center, root.obb.radius())));
    let centre = extent.center();
    let target = (centre.lon, centre.lat);
    let (mut index, mut node, mut depth) = (0, root, 0_usize);
    let mut found = None;
    loop {
        if let Some(mesh) = &node.mesh {
            let content = walk.shape.content(layer_url, &node.obb, mesh)?;
            found = Some((depth, format!("{layer_url}/nodes/{index}"), content));
        }
        let mut next: Option<(usize, Node, (bool, f64))> = None;
        for child in &node.children {
            let candidate = walk.node(*child)?;
            let away = metres_between(candidate.obb.center, target);
            let radius = candidate.obb.radius();
            // Holding the centre beats not holding it; then the larger sphere, or the nearer.
            let rank = if away <= radius {
                (true, radius)
            } else {
                (false, -away)
            };
            if next.as_ref().is_none_or(|(_, _, best)| rank > *best) {
                next = Some((*child, candidate, rank));
            }
        }
        let Some((child, candidate, _)) = next else {
            break;
        };
        (index, node, depth) = (child, candidate, depth.wrapping_add(1));
    }
    let (depth, url, content) = found.ok_or_else(|| {
        CityModelError::unsupported(layer_url, "a scene layer with no model toward its centre")
    })?;
    Ok(SceneLeaf {
        extent,
        depth,
        url,
        content,
    })
}

fn region_extent(region: [f64; 6]) -> GeoBbox {
    GeoBbox {
        min_lon: region[0].to_degrees(),
        min_lat: region[1].to_degrees(),
        max_lon: region[2].to_degrees(),
        max_lat: region[3].to_degrees(),
    }
}

/// The extent the scene layer at `layer_url` states for itself, in degrees.
///
/// # Errors
///
/// [`CityModelError`] when the layer cannot be fetched, and [`CityModelError::Unsupported`]
/// for a layer the mirror does not read.
pub(super) fn scene_extent(
    cache: &HttpCache,
    layer_url: &str,
) -> Result<Option<GeoBbox>, CityModelError> {
    Ok(read_layer(cache, layer_url.trim_end_matches('/'))?.extent)
}

/// Plans the nodes of the scene layer at `layer_url` that lie over `bbox`. Returns `None`
/// when no node with a model does.
///
/// # Errors
///
/// [`CityModelError`] when the layer or a node page cannot be fetched or read, and
/// [`CityModelError::Unsupported`] for a layer that is not an integrated mesh in WGS 84
/// degrees or Web Mercator with uncompressed geometry, JPEG textures and node pages.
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
