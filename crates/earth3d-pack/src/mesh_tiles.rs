//! Building solids as an MLT v2 `Meshes` layer in a `PMTiles` archive.
//!
//! A vector tile's `buildings` polygons can only be extruded; this archive carries the same
//! buildings as the triangles the 3D Tiles are made of, roofs included, for a map engine that
//! draws MLT v2 meshes. Each building is one feature in the tile holding its footprint's
//! first corner, with heights above the ground under it so the engine can seat it on its
//! own terrain. Every zoom of the archive holds every building whole: a pitched view asks for
//! distant tiles a few zooms coarser than near ones, and draws nothing where a source has
//! no tile at the zoom it asked for.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::Path;

use earth3d_core::{BuildingRecord, GeoBbox, LonLat, MeshSurfaceKind, RoadClass};
use earth3d_geom::{BuildingMesh, generate_tile_mesh};
use flate2::Compression as GzCompression;
use flate2::write::GzEncoder;
use geo_types::{Geometry, MultiPoint, Point};
use mlt_core::encoder::{EncoderConfig, Network, Profile, WireVersion};
use mlt_core::{HeightMode, MValue, MValueScope, PropKind, PropValue, TileLayer, ZAxis, ZStep};
use pmtiles::{TileCoord, TileId};

use crate::error::PackError;
use crate::pmtiles_out::{ArchiveDocument, PmtilesBuildStats, write_archive};

/// Name of the layer the meshes are written to.
pub const MESH_LAYER: &str = "landmarks";

/// Heights are written in centimetres.
const Z_STEP_EXPONENT: i8 = -2;
const Z_UNITS_PER_METRE: f32 = 100.0;
const EARTH_RADIUS_M: f64 = 6_378_137.0;

mod streets;

/// How a region's building meshes are tiled.
#[derive(Clone, Debug)]
pub struct MeshTilesConfig {
    /// Coarsest zoom level the archive holds.
    pub min_zoom: u8,
    /// Finest zoom level the archive holds; a map engine overzooms from it.
    pub zoom: u8,
    /// Tile-local units across one tile.
    pub extent: u32,
    /// Archive title.
    pub title: String,
    /// Credit line of the data the meshes were built from.
    pub attribution: String,
}

impl MeshTilesConfig {
    /// A finest zoom and extent that resolve about a decimetre on the ground, down to a zoom
    /// whose tiles a steeply pitched street-level view still asks for at its horizon.
    #[must_use]
    pub fn new(title: String, attribution: String) -> Self {
        Self {
            min_zoom: 12,
            zoom: 15,
            extent: 8192,
            title,
            attribution,
        }
    }
}

/// The buildings of one tile: feature id, record and mesh.
type TileBuildings<'a> = Vec<(u64, &'a BuildingRecord, TileMesh)>;

/// One building's welded triangles in tile-local units and centimetres above its ground.
struct TileMesh {
    points: Vec<Point<i32>>,
    z: Vec<i32>,
    triangles: Vec<[u32; 3]>,
    parts: Vec<&'static str>,
}

/// World pixel coordinates of a position at `zoom`, `extent` units to the tile.
fn world_units(lon: f64, lat: f64, zoom: u8, extent: u32) -> (f64, f64) {
    let scale = f64::from(extent) * f64::from(1_u32 << zoom.min(24));
    let x = (lon + 180.0) / 360.0;
    let sin_lat = lat.to_radians().sin().clamp(-0.9999, 0.9999);
    let y = 0.5 - ((1.0 + sin_lat) / (1.0 - sin_lat)).ln() / (4.0 * std::f64::consts::PI);
    (x * scale, y * scale)
}

fn part_name(kind: MeshSurfaceKind) -> &'static str {
    match kind {
        MeshSurfaceKind::Roof => "roof",
        MeshSurfaceKind::Wall => "wall",
        _ => "trim",
    }
}

/// A building's triangles in metres around its footprint's first corner, or `None` for a
/// building without a footprint.
fn building_mesh(rec: &BuildingRecord) -> Option<BuildingMesh> {
    let anchor = rec.footprint.exterior.first()?;
    let origin = (anchor.lon, anchor.lat, f64::from(rec.ground_elev_m));
    Some(generate_tile_mesh(&[rec], origin))
}

/// The tile of `rec` at `zoom` and its `mesh` in that tile's units, or `None` for a building
/// without a footprint or triangles.
fn tile_mesh(
    rec: &BuildingRecord,
    mesh: &BuildingMesh,
    zoom: u8,
    cfg: &MeshTilesConfig,
) -> Option<((u32, u32), TileMesh)> {
    let anchor = rec.footprint.exterior.first()?;
    let extent = f64::from(cfg.extent);
    let (anchor_x, anchor_y) = world_units(anchor.lon, anchor.lat, zoom, cfg.extent);
    let tile = ((anchor_x / extent).floor(), (anchor_y / extent).floor());
    // Metres east and north of the anchor, as degrees on the sphere the tiles are cut from.
    let lat_rad = anchor.lat.to_radians();
    let per_m_lat = (1.0 / EARTH_RADIUS_M).to_degrees();
    let per_m_lon = per_m_lat / lat_rad.cos().max(1e-6);

    let mut welded: HashMap<(i32, i32, i32), u32> = HashMap::new();
    let mut out = TileMesh {
        points: Vec::new(),
        z: Vec::new(),
        triangles: Vec::new(),
        parts: Vec::new(),
    };
    let mut corner = |index: u32| -> Option<u32> {
        let [east, up, south] = *mesh.positions.get(index as usize)?;
        let lon = anchor.lon + f64::from(east) * per_m_lon;
        let lat = anchor.lat - f64::from(south) * per_m_lat;
        let (wx, wy) = world_units(lon, lat, zoom, cfg.extent);
        // Tile-local values of one building stay far inside an i32.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "bounded by the building's size"
        )]
        let key = (
            (wx - tile.0 * extent).round() as i32,
            (wy - tile.1 * extent).round() as i32,
            (up * Z_UNITS_PER_METRE).round() as i32,
        );
        if let Some(&at) = welded.get(&key) {
            return Some(at);
        }
        let at = u32::try_from(out.points.len()).ok()?;
        welded.insert(key, at);
        out.points.push(Point::new(key.0, key.1));
        out.z.push(key.2);
        Some(at)
    };
    let mut triangles = Vec::new();
    let mut parts = Vec::new();
    for (tri, kind) in mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .zip(&mesh.surface_kinds)
    {
        let (Some(a), Some(b), Some(c)) = (corner(tri[0]), corner(tri[1]), corner(tri[2])) else {
            continue;
        };
        // Welding to the grid can fold a sliver onto a line.
        if a == b || b == c || a == c {
            continue;
        }
        triangles.push([a, b, c]);
        parts.push(part_name(*kind));
    }
    out.triangles = triangles;
    out.parts = parts;
    if out.triangles.is_empty() {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "tile indices at this zoom are small and never negative"
    )]
    let tile = (tile.0.max(0.0) as u32, tile.1.max(0.0) as u32);
    Some((tile, out))
}

fn rgb_hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn mlt_error(tile: (u32, u32), err: &mlt_core::MltError) -> PackError {
    PackError::MeshTile {
        x: tile.0,
        y: tile.1,
        reason: err.to_string(),
    }
}

/// Encodes the buildings of one tile as an MLT v2 mesh layer.
fn encode_tile(
    tile: (u32, u32),
    meshes: TileBuildings<'_>,
    cfg: &MeshTilesConfig,
) -> Result<Vec<u8>, PackError> {
    let fail = |err: mlt_core::MltError| mlt_error(tile, &err);
    let mut layer = TileLayer::builder(MESH_LAYER, cfg.extent).map_err(fail)?;
    layer
        .set_meshes(ZAxis {
            step: ZStep::new(Z_STEP_EXPONENT).map_err(fail)?,
            mode: HeightMode::RelativeToGround,
        })
        .map_err(fail)?;
    let height = layer.add_property("height", PropKind::F32).map_err(fail)?;
    let roof = layer
        .add_property("roof_rgb", PropKind::Str)
        .map_err(fail)?;
    let facade = layer
        .add_property("facade_rgb", PropKind::Str)
        .map_err(fail)?;
    let windows = layer
        .add_property("window_v1", PropKind::Str)
        .map_err(fail)?;
    let part = layer
        .add_scoped_m_value("part", PropKind::Str, MValueScope::Triangle)
        .map_err(fail)?;
    for (id, rec, mesh) in meshes {
        let facade_rgb = rec
            .facade_rgb
            .unwrap_or_else(|| earth3d_core::style::default_facade_rgb(rec.facade_style_id));
        let mut feature = layer.feature(Geometry::MultiPoint(MultiPoint::new(mesh.points)));
        feature
            .id(Some(id))
            .property(height, PropValue::F32(Some(rec.height_m)))
            .map_err(fail)?
            .property(roof, PropValue::Str(Some(rgb_hex(rec.roof_rgb).into())))
            .map_err(fail)?
            .property(facade, PropValue::Str(Some(rgb_hex(facade_rgb).into())))
            .map_err(fail)?
            .property(
                windows,
                PropValue::Str(Some(crate::windows::profile(rec).into())),
            )
            .map_err(fail)?
            .z(mesh.z)
            .map_err(fail)?
            .triangles(mesh.triangles)
            .map_err(fail)?
            .m_value(
                part,
                MValue::Str(Some(mesh.parts.into_iter().map(Into::into).collect())),
            )
            .map_err(fail)?;
        feature.finish().map_err(fail)?;
    }
    let config = EncoderConfig::from_profile(Profile::Native(Network::Cellular4G))
        .with_wire_version(WireVersion::V02);
    layer.finish().encode(config).map_err(fail)
}

/// A tile's zoom, column and row.
pub type MeshTileKey = (u8, u32, u32);

/// The MLT v2 mesh tiles of `buildings`, uncompressed, by zoom, tile column and row.
///
/// # Errors
///
/// [`PackError::MeshTile`] when a tile's layer cannot be encoded.
pub fn encode_mesh_tiles(
    buildings: &[BuildingRecord],
    cfg: &MeshTilesConfig,
) -> Result<BTreeMap<MeshTileKey, Vec<u8>>, PackError> {
    let mut by_tile: BTreeMap<MeshTileKey, TileBuildings<'_>> = BTreeMap::new();
    for (index, rec) in buildings.iter().enumerate() {
        let Some(mesh) = building_mesh(rec) else {
            continue;
        };
        // Feature ids match the `buildings` vector layer of the same region.
        let id = (index as u64).wrapping_add(1);
        for zoom in cfg.min_zoom.min(cfg.zoom)..=cfg.zoom {
            if let Some(((x, y), tiled)) = tile_mesh(rec, &mesh, zoom, cfg) {
                by_tile
                    .entry((zoom, x, y))
                    .or_default()
                    .push((id, rec, tiled));
            }
        }
    }
    by_tile
        .into_iter()
        .map(|(key, meshes)| Ok((key, encode_tile((key.1, key.2), meshes, cfg)?)))
        .collect()
}

/// Writes the building meshes of a region as a `PMTiles` archive of MLT v2 tiles at
/// `out_path`.
///
/// # Errors
///
/// [`PackError`] when a tile cannot be encoded or the archive cannot be written or hashed.
pub fn build_mesh_archive(
    buildings: &[BuildingRecord],
    bounds: GeoBbox,
    cfg: &MeshTilesConfig,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    build_mesh_archive_with_lights(buildings, &[], bounds, cfg, out_path)
}

/// Encodes curb lights beside meshes so both style layers share a single range read.
///
/// # Errors
///
/// Returns [`PackError`] on encoding, file I/O or hashing failure.
pub fn build_mesh_archive_with_lights(
    buildings: &[BuildingRecord],
    lights: &[(LonLat, RoadClass)],
    bounds: GeoBbox,
    cfg: &MeshTilesConfig,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    let mut encoded = encode_mesh_tiles(buildings, cfg)?;
    let layers = streets::append(&mut encoded, lights, cfg)?;
    let mut tiles = Vec::new();
    for ((zoom, x, y), raw) in encoded {
        let coord = TileCoord::new(zoom, x, y).map_err(|err| PackError::MeshTile {
            x,
            y,
            reason: err.to_string(),
        })?;
        let mut encoder = GzEncoder::new(Vec::new(), GzCompression::fast());
        let gzip = |err: std::io::Error| PackError::MeshTile {
            x,
            y,
            reason: err.to_string(),
        };
        encoder.write_all(&raw).map_err(gzip)?;
        tiles.push((TileId::from(coord), encoder.finish().map_err(gzip)?));
    }
    tiles.sort_by_key(|(id, _)| id.value());
    let document = ArchiveDocument {
        title: &cfg.title,
        attribution: &cfg.attribution,
        format: "mlt",
        encoding: None,
        // The archive format predates MLT and has no code for it.
        tile_type: pmtiles::TileType::Unknown,
        min_zoom: cfg.min_zoom.min(cfg.zoom),
        max_zoom: cfg.zoom,
    };
    write_archive(&tiles, layers, bounds, &document, out_path)
}

#[cfg(test)]
mod tests;
