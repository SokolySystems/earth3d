//! Mitred, DEM-draped road/rail ribbons binned into a spatial grid for `tiles/roads_*.glb`.
//!
//! Vertex heights reproduce the viewer's ground formula (`max(dem − 0.05, 0.32)`) plus a
//! small lift, so ribbons sit just above the displaced terrain instead of z-fighting it.

mod carrier;
mod clip;
mod deck_seat;
mod overlap;
mod ribbon;
mod stations;

use earth3d_core::{GeoBbox, RoadSegment};

pub use carrier::carrier_decks;
pub(crate) use carrier::{DECK_GAP_M, EDGE_MARGIN_M};
pub use clip::{clip_roads_to_ring, drop_bridge_pieces_over_water};
pub use deck_seat::{DECK_MATCH_SLACK_M, seat_roads_on_decks, structures_decked_without};
pub use overlap::resolve_road_overlaps;
pub use ribbon::append_road_ribbon;

/// Lift above the viewer ground surface shared by every class (metres).
pub const ROAD_BASE_LIFT_M: f32 = 0.12;
/// Lowest land height the viewer's terrain is clamped to (metres).
pub const VIEWER_GROUND_FLOOR_M: f32 = 0.32;
/// Mitre length limit as a multiple of the half width; sharper joins are bevel-clamped.
pub const MITRE_LIMIT: f32 = 2.5;

/// Interleaved-free vertex streams of a road tile (glTF Y-up, `[east, up, -north]`).
#[derive(Clone, Debug, Default)]
pub struct RoadMesh {
    /// Vertex positions in metres.
    pub positions: Vec<[f32; 3]>,
    /// Unit normals.
    pub normals: Vec<[f32; 3]>,
    /// Class base tone, alpha 255.
    pub colors: Vec<[u8; 4]>,
    /// `TEXCOORD_0`: `(u, v)` metres; `u` across (negative = left of travel), `v` along.
    pub uv0: Vec<[f32; 2]>,
    /// `TEXCOORD_1`: `(half_width_m, paint code)`; see [`earth3d_core::RoadPaint::encode`].
    pub uv1: Vec<[f32; 2]>,
    /// `TEXCOORD_2`: `(lane code plus shared-edge bits, half width in metres of the marked
    /// travelled way)`; see [`earth3d_core::SharedEdges::lane_code`].
    pub uv2: Vec<[f32; 2]>,
    /// Triangle indices, counter-clockwise seen from above.
    pub indices: Vec<u32>,
}

/// One spatial chunk of road ribbons.
#[derive(Clone, Debug)]
pub struct RoadTile {
    /// Lon/lat extent of the geometry actually emitted (wider than the bin cell).
    pub bounds: GeoBbox,
    /// ENU origin `(lon, lat, alt_m)` of the mesh.
    pub origin: (f64, f64, f64),
    /// Minimum and maximum vertex height above the ellipsoid (metres).
    pub height_range: (f64, f64),
    /// Ribbon geometry.
    pub mesh: RoadMesh,
}

/// Viewer-consistent ground height for a raw DEM sample (`None` when built without DEM).
#[must_use]
pub fn viewer_ground_m(dem_m: Option<f32>) -> f32 {
    dem_m.map_or(0.0, |h| (h - 0.05).max(VIEWER_GROUND_FLOOR_M))
}

fn grid_dims(bounds: GeoBbox, cell_m: f64) -> (usize, usize) {
    let cell = cell_m.max(100.0);
    let cols = (bounds.width_m() / cell).ceil().clamp(1.0, 48.0) as usize;
    let rows = (bounds.height_m() / cell).ceil().clamp(1.0, 48.0) as usize;
    (cols, rows)
}

/// Bins whole segments (by their middle vertex) into a grid of roughly `cell_m` cells over
/// `bounds` and meshes each non-empty bin; segments are never cut at cell edges so `v` and
/// mitres stay continuous.
#[must_use]
pub fn generate_road_tile_meshes(
    roads: &[RoadSegment],
    bounds: GeoBbox,
    cell_m: f64,
) -> Vec<RoadTile> {
    let (cols, rows) = grid_dims(bounds, cell_m);
    let mut bins: Vec<Vec<&RoadSegment>> = vec![Vec::new(); cols * rows];
    let span_lon = (bounds.max_lon - bounds.min_lon).max(1e-12);
    let span_lat = (bounds.max_lat - bounds.min_lat).max(1e-12);
    for road in roads {
        let Some(mid) = road.points.get(road.points.len() / 2) else {
            continue;
        };
        let cx = (((mid.lon - bounds.min_lon) / span_lon * cols as f64).floor() as isize)
            .clamp(0, cols as isize - 1) as usize;
        let cy = (((mid.lat - bounds.min_lat) / span_lat * rows as f64).floor() as isize)
            .clamp(0, rows as isize - 1) as usize;
        if let Some(bin) = bins.get_mut(cy * cols + cx) {
            bin.push(road);
        }
    }
    bins.iter()
        .filter(|bin| !bin.is_empty())
        .filter_map(|bin| mesh_bin(bin))
        .collect()
}

fn mesh_bin(bin: &[&RoadSegment]) -> Option<RoadTile> {
    let mut ext = GeoBbox {
        min_lon: f64::INFINITY,
        min_lat: f64::INFINITY,
        max_lon: f64::NEG_INFINITY,
        max_lat: f64::NEG_INFINITY,
    };
    for p in bin.iter().flat_map(|r| &r.points) {
        ext.min_lon = ext.min_lon.min(p.lon);
        ext.min_lat = ext.min_lat.min(p.lat);
        ext.max_lon = ext.max_lon.max(p.lon);
        ext.max_lat = ext.max_lat.max(p.lat);
    }
    let center = ext.center();
    let origin = (center.lon, center.lat, 0.0);
    let mut mesh = RoadMesh::default();
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for road in bin {
        if let Some((a, b)) = append_road_ribbon(road, origin, &mut mesh) {
            lo = lo.min(f64::from(a));
            hi = hi.max(f64::from(b));
        }
    }
    if mesh.indices.is_empty() {
        return None;
    }
    // ~25 m of slack so ribbon half-widths past the outermost centreline stay inside.
    let pad = 25.0 / 111_320.0;
    let bounds = GeoBbox {
        min_lon: ext.min_lon - pad / center.lat.to_radians().cos().max(0.05),
        min_lat: ext.min_lat - pad,
        max_lon: ext.max_lon + pad / center.lat.to_radians().cos().max(0.05),
        max_lat: ext.max_lat + pad,
    };
    Some(RoadTile {
        bounds,
        origin,
        height_range: (lo - 2.0, hi + 2.0),
        mesh,
    })
}

#[cfg(test)]
mod tests;
