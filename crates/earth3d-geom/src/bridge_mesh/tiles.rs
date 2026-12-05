//! Spatial binning of bridges into independently streamable tiles with tight bounding volumes.

use earth3d_core::{BridgeSpec, GeoBbox};

use super::{generate_bridges_mesh, interpolate_lonlat};
use crate::mesh::BuildingMesh;

/// Horizontal slack around the emitted vertices so rounding in the region box never clips a rail.
const EXTENT_PAD_M: f64 = 8.0;
const VERTICAL_PAD_M: f64 = 2.0;
const M_PER_DEG_LAT: f64 = 110_574.0;
const M_PER_DEG_LON_EQ: f64 = 111_320.0;
const MIN_CELL_M: f64 = 100.0;
const MAX_CELLS_PER_AXIS: f64 = 48.0;

/// One spatial chunk of bridges.
#[derive(Clone, Debug)]
pub struct BridgeTile {
    /// Lon/lat extent that covers every vertex of every bridge in the tile.
    pub bounds: GeoBbox,
    /// ENU origin `(lon, lat, alt_m)` of the mesh.
    pub origin: (f64, f64, f64),
    /// Minimum and maximum vertex height above the ellipsoid (metres).
    pub height_range: (f64, f64),
    /// Combined geometry of the tile's bridges.
    pub mesh: BuildingMesh,
}

/// Bins whole bridges (by the midpoint of their centreline) into a grid of roughly `cell_m` cells
/// over `bounds` and meshes each non-empty bin. A bridge is never cut at a cell edge; the tile's
/// bounds come from the emitted vertices so they cover the full structure.
#[must_use]
pub fn generate_bridge_tile_meshes(
    bridges: &[BridgeSpec],
    bounds: GeoBbox,
    cell_m: f64,
) -> Vec<BridgeTile> {
    let cell = cell_m.max(MIN_CELL_M);
    let cols = (bounds.width_m() / cell)
        .ceil()
        .clamp(1.0, MAX_CELLS_PER_AXIS) as usize;
    let rows = (bounds.height_m() / cell)
        .ceil()
        .clamp(1.0, MAX_CELLS_PER_AXIS) as usize;
    let span_lon = (bounds.max_lon - bounds.min_lon).max(1e-12);
    let span_lat = (bounds.max_lat - bounds.min_lat).max(1e-12);
    let mut bins: Vec<Vec<&BridgeSpec>> = vec![Vec::new(); cols * rows];
    for br in bridges {
        if br.centerline.len() < 2 {
            continue;
        }
        let mid = interpolate_lonlat(&br.centerline, 0.5);
        let cx = (((mid.lon - bounds.min_lon) / span_lon * cols as f64).floor() as isize)
            .clamp(0, cols as isize - 1) as usize;
        let cy = (((mid.lat - bounds.min_lat) / span_lat * rows as f64).floor() as isize)
            .clamp(0, rows as isize - 1) as usize;
        if let Some(bin) = bins.get_mut(cy * cols + cx) {
            bin.push(br);
        }
    }
    bins.iter()
        .filter(|bin| !bin.is_empty())
        .filter_map(|bin| mesh_bin(bin))
        .collect()
}

fn mesh_bin(bin: &[&BridgeSpec]) -> Option<BridgeTile> {
    let owned: Vec<BridgeSpec> = bin.iter().map(|b| (*b).clone()).collect();
    let (mut lo, mut hi) = (
        (f64::INFINITY, f64::INFINITY),
        (f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for p in owned.iter().flat_map(|b| &b.centerline) {
        lo = (lo.0.min(p.lon), lo.1.min(p.lat));
        hi = (hi.0.max(p.lon), hi.1.max(p.lat));
    }
    let origin = ((lo.0 + hi.0) * 0.5, (lo.1 + hi.1) * 0.5, 0.0);
    let mesh = generate_bridges_mesh(&owned, origin);
    if mesh.positions.is_empty() {
        return None;
    }
    let (mut min, mut max) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in &mesh.positions {
        for k in 0..3 {
            if let (Some(&v), Some(mn), Some(mx)) = (p.get(k), min.get_mut(k), max.get_mut(k)) {
                *mn = mn.min(v);
                *mx = mx.max(v);
            }
        }
    }
    let m_per_deg_lon = M_PER_DEG_LON_EQ * origin.1.to_radians().cos().max(0.05);
    let pad = EXTENT_PAD_M;
    // Positions are `[east, up, -north]` relative to the origin.
    let bounds = GeoBbox {
        min_lon: origin.0 + (f64::from(min[0]) - pad) / m_per_deg_lon,
        max_lon: origin.0 + (f64::from(max[0]) + pad) / m_per_deg_lon,
        min_lat: origin.1 + (-f64::from(max[2]) - pad) / M_PER_DEG_LAT,
        max_lat: origin.1 + (-f64::from(min[2]) + pad) / M_PER_DEG_LAT,
    };
    Some(BridgeTile {
        bounds,
        origin,
        height_range: (
            f64::from(min[1]) - VERTICAL_PAD_M,
            f64::from(max[1]) + VERTICAL_PAD_M,
        ),
        mesh,
    })
}

#[cfg(test)]
mod tests;
