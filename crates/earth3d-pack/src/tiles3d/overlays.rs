//! Pinned overlay leaves (bridges, tunnels, gridded water and road tiles) attached to the root.

use earth3d_core::{
    BoundingVolume, BridgeSpec, GeoBbox, RoadSegment, TileContent, TilesetTile, TunnelPortalSpec,
    WaterPolygon, enu_to_ecef_matrix,
};
use earth3d_geom::{
    generate_bridges_mesh, generate_road_tile_meshes, generate_tunnels_mesh,
    generate_water_tile_meshes,
};

use super::bbox_to_region;
use crate::error::PackError;
use crate::glb::encode_glb_quantized;
use crate::road_glb::encode_road_glb;

/// Default road bin size; keeps each `roads_<n>.glb` to a few MB in dense downtowns.
pub const DEFAULT_ROAD_CELL_M: f64 = 1_500.0;

/// Non-building layers compiled into always-loaded (pinned) leaves of the tileset root.
#[derive(Clone, Copy, Debug)]
pub struct OverlayLayers<'a> {
    /// Structural 3D bridges (`tiles/bridges.glb`).
    pub bridges: &'a [BridgeSpec],
    /// Tunnel portals (`tiles/tunnels.glb`).
    pub tunnels: &'a [TunnelPortalSpec],
    /// Vector water polygons (`tiles/water_<n>.glb`).
    pub waters: &'a [WaterPolygon],
    /// Water grid `(cols, rows)`.
    pub water_grid: (usize, usize),
    /// Ground road/rail centrelines (`tiles/roads_<n>.glb`).
    pub roads: &'a [RoadSegment],
    /// Approximate road bin size in metres.
    pub road_cell_m: f64,
}

impl Default for OverlayLayers<'_> {
    fn default() -> Self {
        Self {
            bridges: &[],
            tunnels: &[],
            waters: &[],
            water_grid: (2, 2),
            roads: &[],
            road_cell_m: DEFAULT_ROAD_CELL_M,
        }
    }
}

fn pinned_tile(rel: &str, region: [f64; 6], origin: (f64, f64, f64)) -> TilesetTile {
    TilesetTile {
        bounding_volume: BoundingVolume { region },
        geometric_error: 0.0,
        refine: Some("ADD".to_string()),
        transform: Some(enu_to_ecef_matrix(origin.0, origin.1, origin.2)),
        content: Some(TileContent {
            uri: rel.to_string(),
        }),
        children: Vec::new(),
    }
}

pub(super) fn append_overlay_leaves(
    layers: &OverlayLayers<'_>,
    bounds: GeoBbox,
    glb_payloads: &mut Vec<(String, Vec<u8>)>,
    root_tile: &mut TilesetTile,
) -> Result<(), PackError> {
    if let Some((rel, glb, tile)) = compile_bridges_leaf(layers.bridges, bounds)? {
        glb_payloads.push((rel, glb));
        root_tile.children.push(tile);
    }
    if let Some((rel, glb, tile)) = compile_tunnels_leaf(layers.tunnels, bounds)? {
        glb_payloads.push((rel, glb));
        root_tile.children.push(tile);
    }
    append_water_leaves(
        layers.waters,
        layers.water_grid,
        bounds,
        glb_payloads,
        root_tile,
    );
    append_road_leaves(
        layers.roads,
        layers.road_cell_m,
        bounds,
        glb_payloads,
        root_tile,
    )
}

/// Road tiles carry bounding heights from their own geometry so hill towns are not culled.
fn append_road_leaves(
    roads: &[RoadSegment],
    cell_m: f64,
    bounds: GeoBbox,
    glb_payloads: &mut Vec<(String, Vec<u8>)>,
    root_tile: &mut TilesetTile,
) -> Result<(), PackError> {
    for (idx, tile) in generate_road_tile_meshes(roads, bounds, cell_m)
        .into_iter()
        .enumerate()
    {
        let glb = encode_road_glb(&tile.mesh)?;
        let rel = format!("tiles/roads_{idx}.glb");
        let region = bbox_to_region(tile.bounds, tile.height_range.0, tile.height_range.1);
        root_tile
            .children
            .push(pinned_tile(&rel, region, tile.origin));
        glb_payloads.push((rel, glb));
    }
    Ok(())
}

fn append_water_leaves(
    waters: &[WaterPolygon],
    water_grid: (usize, usize),
    bounds: GeoBbox,
    glb_payloads: &mut Vec<(String, Vec<u8>)>,
    root_tile: &mut TilesetTile,
) {
    if waters.is_empty() {
        return;
    }
    let clip_box = GeoBbox::new(
        (bounds.min_lon - 0.025).max(-180.0),
        (bounds.min_lat - 0.025).max(-85.0),
        (bounds.max_lon + 0.025).min(180.0),
        (bounds.max_lat + 0.025).min(85.0),
    )
    .unwrap_or(bounds);
    let cells = generate_water_tile_meshes(waters, clip_box, water_grid.0, water_grid.1);
    for (idx, (cell_box, origin, mesh)) in cells.into_iter().enumerate() {
        let Ok((glb, _)) = encode_glb_quantized(&mesh) else {
            continue;
        };
        let rel = format!("tiles/water_{idx}.glb");
        let tile = TilesetTile {
            bounding_volume: BoundingVolume {
                region: bbox_to_region(cell_box, -2.0, 50.0),
            },
            geometric_error: 0.0,
            refine: Some("ADD".to_string()),
            transform: Some(enu_to_ecef_matrix(origin.0, origin.1, origin.2)),
            content: Some(TileContent { uri: rel.clone() }),
            children: Vec::new(),
        };
        glb_payloads.push((rel, glb));
        root_tile.children.push(tile);
    }
}

fn compile_bridges_leaf(
    bridges: &[BridgeSpec],
    bounds: GeoBbox,
) -> Result<Option<(String, Vec<u8>, TilesetTile)>, PackError> {
    if bridges.is_empty() {
        return Ok(None);
    }
    let center = bounds.center();
    let mesh = generate_bridges_mesh(bridges, (center.lon, center.lat, 0.0));
    if mesh.positions.is_empty() {
        return Ok(None);
    }
    let (glb, _) = encode_glb_quantized(&mesh)?;
    let max_h = bridges
        .iter()
        .map(|b| f64::from(b.tower_height_m.max(b.deck_clearance_m)))
        .fold(50.0_f64, f64::max);
    let rel = "tiles/bridges.glb".to_string();
    let tile = TilesetTile {
        bounding_volume: BoundingVolume {
            region: bbox_to_region(bounds, -5.0, max_h),
        },
        geometric_error: 0.0,
        refine: Some("ADD".to_string()),
        transform: Some(enu_to_ecef_matrix(center.lon, center.lat, 0.0)),
        content: Some(TileContent { uri: rel.clone() }),
        children: Vec::new(),
    };
    Ok(Some((rel, glb, tile)))
}

fn compile_tunnels_leaf(
    tunnels: &[TunnelPortalSpec],
    bounds: GeoBbox,
) -> Result<Option<(String, Vec<u8>, TilesetTile)>, PackError> {
    if tunnels.is_empty() {
        return Ok(None);
    }
    let center = bounds.center();
    let mesh = generate_tunnels_mesh(tunnels, (center.lon, center.lat, 0.0));
    if mesh.positions.is_empty() {
        return Ok(None);
    }
    let (glb, _) = encode_glb_quantized(&mesh)?;
    let max_h = tunnels
        .iter()
        .map(|t| f64::from(t.vent_tower_height_m.max(t.height_m + 8.0)))
        .fold(40.0_f64, f64::max);
    let rel = "tiles/tunnels.glb".to_string();
    let tile = TilesetTile {
        bounding_volume: BoundingVolume {
            region: bbox_to_region(bounds, -10.0, max_h),
        },
        geometric_error: 0.0,
        refine: Some("ADD".to_string()),
        transform: Some(enu_to_ecef_matrix(center.lon, center.lat, 0.0)),
        content: Some(TileContent { uri: rel.clone() }),
        children: Vec::new(),
    };
    Ok(Some((rel, glb, tile)))
}
