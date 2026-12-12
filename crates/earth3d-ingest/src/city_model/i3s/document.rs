//! The scene-layer and node-page documents of an I3S service, and what of them a mirror
//! supports.

use earth3d_core::GeoBbox;
use serde::Deserialize;

use super::node::{Frame, Layout, NodeContent};
use crate::city_model::error::CityModelError;
use crate::http_cache::HttpCache;

const WGS84_WKID: u32 = 4326;
/// Web Mercator, under its current code and the one older services still state.
const WEB_MERCATOR_WKIDS: [u32; 2] = [3857, 102_100];

/// What a node's `lodThreshold` says about its bounding sphere on screen at the moment the
/// node gives way to its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LodMeasure {
    /// The sphere's area, in square pixels (`maxScreenThresholdSQ`).
    Area,
    /// The sphere's diameter, in pixels (`maxScreenThreshold`).
    Diameter,
}

impl LodMeasure {
    fn named(name: &str) -> Option<Self> {
        match name {
            "maxScreenThresholdSQ" => Some(Self::Area),
            "maxScreenThreshold" => Some(Self::Diameter),
            _ => None,
        }
    }

    /// The sphere's diameter on screen, in pixels, for a node stating `threshold`.
    pub(super) fn diameter_pixels(self, threshold: f64) -> f64 {
        match self {
            Self::Area => (threshold / (std::f64::consts::PI * 0.25)).sqrt(),
            Self::Diameter => threshold,
        }
    }
}

#[derive(Deserialize)]
struct LayerDoc {
    #[serde(rename = "layerType", default)]
    layer_type: String,
    #[serde(rename = "spatialReference")]
    spatial_reference: Option<SpatialReference>,
    #[serde(rename = "nodePages")]
    node_pages: Option<NodePages>,
    #[serde(rename = "geometryDefinitions", default)]
    geometry_definitions: Vec<GeometryDefinition>,
    #[serde(rename = "materialDefinitions", default)]
    material_definitions: Vec<MaterialDefinition>,
    #[serde(rename = "textureSetDefinitions", default)]
    texture_set_definitions: Vec<TextureSet>,
    #[serde(rename = "fullExtent")]
    full_extent: Option<FullExtent>,
}

#[derive(Deserialize)]
struct FullExtent {
    xmin: f64,
    ymin: f64,
    xmax: f64,
    ymax: f64,
}

#[derive(Deserialize)]
struct SpatialReference {
    wkid: Option<u32>,
    #[serde(rename = "latestWkid")]
    latest_wkid: Option<u32>,
}

#[derive(Deserialize)]
struct NodePages {
    #[serde(rename = "nodesPerPage")]
    nodes_per_page: usize,
    #[serde(rename = "lodSelectionMetricType", default)]
    lod_metric: String,
}

#[derive(Deserialize)]
struct GeometryDefinition {
    #[serde(rename = "geometryBuffers", default)]
    buffers: Vec<GeometryBuffer>,
}

#[derive(Deserialize)]
struct GeometryBuffer {
    offset: Option<usize>,
    position: Option<Attribute>,
    normal: Option<Attribute>,
    uv0: Option<Attribute>,
    #[serde(rename = "uvRegion")]
    uv_region: Option<Attribute>,
    #[serde(rename = "compressedAttributes")]
    compressed: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Attribute {
    #[serde(rename = "type")]
    kind: String,
    component: usize,
}

impl Attribute {
    fn is_f32(&self, components: usize) -> bool {
        self.kind == "Float32" && self.component == components
    }
}

#[derive(Deserialize)]
struct MaterialDefinition {
    #[serde(rename = "pbrMetallicRoughness")]
    pbr: Option<Pbr>,
}

#[derive(Deserialize)]
struct Pbr {
    #[serde(rename = "baseColorTexture")]
    base_color: Option<TextureRef>,
}

#[derive(Deserialize)]
struct TextureRef {
    #[serde(rename = "textureSetDefinitionId")]
    set: usize,
}

#[derive(Deserialize)]
struct TextureSet {
    #[serde(default)]
    formats: Vec<TextureFormat>,
}

#[derive(Deserialize)]
struct TextureFormat {
    name: String,
    format: String,
}

#[derive(Deserialize)]
struct NodePage {
    #[serde(default)]
    nodes: Vec<Node>,
}

/// One entry of a node page.
#[derive(Clone, Deserialize)]
pub(super) struct Node {
    #[serde(rename = "lodThreshold")]
    pub lod_threshold: Option<f64>,
    pub obb: Obb,
    #[serde(default)]
    pub children: Vec<usize>,
    pub mesh: Option<Mesh>,
}

/// A node's oriented bounding box. A page hands it out as `[lon°, lat°, height]` with half
/// sizes in metres on the ground, whatever frame the layer writes it in.
#[derive(Clone, Deserialize)]
pub(super) struct Obb {
    pub center: [f64; 3],
    #[serde(rename = "halfSize")]
    half_size: [f64; 3],
    /// `[x, y, z, w]` turning the box's own axes into the layer's; none leaves them as they are.
    #[serde(default)]
    quaternion: Option<[f64; 4]>,
    /// The centre as the layer writes it, which the node's positions are offsets from.
    #[serde(skip)]
    native: [f64; 3],
}

impl Obb {
    /// The box as the walk reads it, from the box as a layer in `frame` writes it.
    fn located(self, frame: Frame) -> Self {
        let center = frame.place(self.center, [0.0; 3]);
        let [_, lat, _] = center;
        let scale = frame.ground_scale(lat);
        // Only the level part of each axis is in the frame's horizontal units; a turned box
        // may stand any of its axes upright.
        let upright = self.upright_parts();
        let half_size = [0, 1, 2].map(|axis: usize| {
            let half = self.half_size.get(axis).copied().unwrap_or(0.0);
            let up = upright.get(axis).copied().unwrap_or(0.0).clamp(-1.0, 1.0);
            half * (scale * scale * (1.0 - up * up) + up * up).sqrt()
        });
        Self {
            center,
            half_size,
            quaternion: self.quaternion,
            native: self.center,
        }
    }

    /// How much of each of the box's axes points up once the box is turned.
    fn upright_parts(&self) -> [f64; 3] {
        let Some([x, y, z, w]) = self.quaternion else {
            return [0.0, 0.0, 1.0];
        };
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ]
    }

    /// Radius of the sphere around the box, the size I3S measures on screen.
    pub(super) fn radius(&self) -> f64 {
        self.half_size.iter().map(|h| h * h).sum::<f64>().sqrt()
    }
}

#[derive(Clone, Deserialize)]
pub(super) struct Mesh {
    material: Option<Resource>,
    geometry: Geometry,
}

#[derive(Clone, Deserialize)]
struct Resource {
    definition: usize,
    /// Negative where the material has no files of its own.
    resource: i64,
}

#[derive(Clone, Deserialize)]
struct Geometry {
    definition: usize,
    resource: usize,
}

/// What a layer's definitions say about every node's files.
pub(super) struct LayerShape {
    pub nodes_per_page: usize,
    /// What the layer's nodes state as their threshold.
    pub lod: LodMeasure,
    /// The coordinates the layer's boxes and positions are written in.
    pub frame: Frame,
    /// The extent the layer states for itself, in degrees.
    pub extent: Option<GeoBbox>,
    /// Per geometry definition, the layout of its uncompressed buffer when it has one.
    layouts: Vec<Option<Layout>>,
    /// Per material definition, the name of its JPEG texture when it has one.
    textures: Vec<Option<String>>,
}

impl LayerShape {
    /// Where the model of the node boxed by `obb` is read from.
    pub(super) fn content(
        &self,
        layer_url: &str,
        obb: &Obb,
        mesh: &Mesh,
    ) -> Result<NodeContent, CityModelError> {
        let layout = self
            .layouts
            .get(mesh.geometry.definition)
            .copied()
            .flatten()
            .ok_or_else(|| {
                CityModelError::unsupported(
                    layer_url,
                    "geometry without an uncompressed buffer of float positions and texture coordinates",
                )
            })?;
        let texture_url = mesh.material.as_ref().and_then(|material| {
            let name = self.textures.get(material.definition)?.as_ref()?;
            let resource = u64::try_from(material.resource).ok()?;
            Some(format!("{layer_url}/nodes/{resource}/textures/{name}"))
        });
        Ok(NodeContent {
            center: obb.native,
            frame: self.frame,
            geometry_url: format!("{layer_url}/nodes/{}/geometries/0", mesh.geometry.resource),
            texture_url,
            layout,
        })
    }
}

fn layout_of(definition: &GeometryDefinition) -> Option<Layout> {
    let buffer = definition.buffers.first()?;
    if buffer.compressed.is_some() || buffer.uv_region.is_some() {
        return None;
    }
    let position = buffer.position.as_ref()?.is_f32(3);
    let uv = buffer.uv0.as_ref()?.is_f32(2);
    let normal = match &buffer.normal {
        Some(normal) if normal.is_f32(3) => true,
        Some(_) => return None,
        None => false,
    };
    (position && uv).then_some(Layout {
        header: buffer.offset.unwrap_or(0),
        normal,
    })
}

fn texture_of(material: &MaterialDefinition, sets: &[TextureSet]) -> Option<String> {
    let set = sets.get(material.pbr.as_ref()?.base_color.as_ref()?.set)?;
    set.formats
        .iter()
        .find(|f| f.format == "jpg")
        .map(|f| f.name.clone())
}

fn fetch<T: for<'de> Deserialize<'de>>(cache: &HttpCache, url: &str) -> Result<T, CityModelError> {
    let bytes = cache.get_bytes(url)?;
    serde_json::from_slice(&bytes).map_err(|err| CityModelError::Tileset {
        url: url.to_string(),
        reason: err.to_string(),
    })
}

/// Reads the layer document at `layer_url` and what it lets a mirror do.
///
/// # Errors
///
/// [`CityModelError::Unsupported`] naming the first thing the mirror does not read.
pub(super) fn read_layer(cache: &HttpCache, layer_url: &str) -> Result<LayerShape, CityModelError> {
    let doc: LayerDoc = fetch(cache, &format!("{layer_url}?f=json"))?;
    let refuse = |feature: &str| Err(CityModelError::unsupported(layer_url, feature));
    if doc.layer_type != "IntegratedMesh" {
        return refuse("a scene layer that is not an integrated mesh");
    }
    let wkid = doc
        .spatial_reference
        .and_then(|sr| sr.latest_wkid.or(sr.wkid));
    let frame = match wkid {
        Some(WGS84_WKID) => Frame::Degrees,
        Some(code) if WEB_MERCATOR_WKIDS.contains(&code) => Frame::WebMercator,
        _ => return refuse("a scene layer in neither WGS 84 degrees nor Web Mercator"),
    };
    let Some(pages) = doc.node_pages else {
        return refuse("a scene layer without node pages");
    };
    let Some(lod) = LodMeasure::named(&pages.lod_metric) else {
        return refuse("a level-of-detail measure that is not a screen size of the node's sphere");
    };
    let has_texture = doc
        .material_definitions
        .iter()
        .any(|m| m.pbr.as_ref().is_some_and(|p| p.base_color.is_some()));
    let textures: Vec<Option<String>> = doc
        .material_definitions
        .iter()
        .map(|m| texture_of(m, &doc.texture_set_definitions))
        .collect();
    if has_texture && textures.iter().all(Option::is_none) {
        return refuse("textures that are not offered as JPEG");
    }
    Ok(LayerShape {
        nodes_per_page: pages.nodes_per_page,
        lod,
        frame,
        extent: doc.full_extent.and_then(|e| {
            let [west, south, _] = frame.place([e.xmin, e.ymin, 0.0], [0.0; 3]);
            let [east, north, _] = frame.place([e.xmax, e.ymax, 0.0], [0.0; 3]);
            GeoBbox::new(west, south, east, north)
        }),
        layouts: doc.geometry_definitions.iter().map(layout_of).collect(),
        textures,
    })
}

/// Reads node page `page` of the layer, whose boxes are written in `frame`.
pub(super) fn read_page(
    cache: &HttpCache,
    layer_url: &str,
    page: usize,
    frame: Frame,
) -> Result<Vec<Node>, CityModelError> {
    let doc: NodePage = fetch(cache, &format!("{layer_url}/nodepages/{page}"))?;
    Ok(doc
        .nodes
        .into_iter()
        .map(|node| Node {
            obb: node.obb.located(frame),
            ..node
        })
        .collect())
}
