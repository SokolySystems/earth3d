//! OGC 3D Tiles 1.1 spatial quadtree builder (`tileset.json` + `.glb` + `.3tz` archive).

mod archive;

use std::fs;
use std::path::Path;

use earth3d_core::{
    BoundingVolume, BridgeSpec, BuildingRecord, GeoBbox, TileContent, TilesetAsset, TilesetJson,
    TilesetTile, TunnelPortalSpec, WaterPolygon, enu_to_ecef_matrix,
};
use earth3d_geom::{
    generate_bridges_mesh, generate_tile_mesh, generate_tunnels_mesh, generate_water_tile_meshes,
};
use rayon::prelude::*;

use crate::error::PackError;
use crate::glb::encode_glb_quantized;
use crate::hash::hash_file_sha256;
use archive::write_3tz_archive;

/// Configuration for building an OGC 3D Tiles 1.1 bundle and `.3tz` archive.
#[derive(Clone, Debug)]
pub struct Tiles3dBuildConfig {
    /// Maximum buildings per leaf `.glb` tile before splitting a quadtree cell.
    pub max_buildings_per_tile: usize,
    /// Maximum quadtree recursion depth.
    pub max_depth: u8,
    /// Producer version string embedded in `tileset.json`.
    pub tileset_version: String,
}

impl Default for Tiles3dBuildConfig {
    fn default() -> Self {
        Self {
            max_buildings_per_tile: 300,
            max_depth: 7,
            tileset_version: "earth3d-0.1".to_string(),
        }
    }
}

/// Summary metrics of a compiled OGC 3D Tiles 1.1 bundle.
#[derive(Clone, Debug)]
pub struct Tiles3dBuildStats {
    /// Number of leaf `.glb` files emitted.
    pub glb_count: usize,
    /// `.3tz` archive size in bytes.
    pub tz_size_bytes: u64,
    /// `.3tz` lowercase SHA-256 hex digest.
    pub tz_sha256_hex: String,
    /// `tileset.json` size in bytes.
    pub tileset_size_bytes: u64,
    /// `tileset.json` lowercase SHA-256 hex digest.
    pub tileset_sha256_hex: String,
}

struct LeafTask<'a> {
    tile_rel_path: String,
    origin: (f64, f64, f64),
    buildings: Vec<&'a BuildingRecord>,
}

/// Compiles `buildings` into `exploded_dir/tileset.json` + `tiles/*.glb` AND a `.3tz` archive at `tz_path`.
///
/// # Errors
///
/// Returns [`PackError`] on encoding, ZIP packaging, or I/O failures.
pub fn build_3dtiles_bundle(
    buildings: &[BuildingRecord],
    bounds: GeoBbox,
    cfg: &Tiles3dBuildConfig,
    exploded_dir: &Path,
    tz_path: &Path,
) -> Result<Tiles3dBuildStats, PackError> {
    build_3dtiles_bundle_with_bridges(buildings, &[], bounds, cfg, exploded_dir, tz_path)
}

/// Compiles `buildings` plus structural 3D `bridges` into OGC 3D Tiles 1.1 (`tileset.json` + `.glb` + `.3tz`).
///
/// # Errors
///
/// Returns [`PackError`] on encoding, ZIP packaging, or I/O failures.
pub fn build_3dtiles_bundle_with_bridges(
    buildings: &[BuildingRecord],
    bridges: &[BridgeSpec],
    bounds: GeoBbox,
    cfg: &Tiles3dBuildConfig,
    exploded_dir: &Path,
    tz_path: &Path,
) -> Result<Tiles3dBuildStats, PackError> {
    build_3dtiles_bundle_full(
        buildings,
        bridges,
        &[],
        (2, 2),
        bounds,
        cfg,
        exploded_dir,
        tz_path,
    )
}

/// Compiles `buildings`, `bridges`, and `waters` into OGC 3D Tiles 1.1 (`tileset.json` + `.glb` + `.3tz`).
///
/// # Errors
///
/// Returns [`PackError`] on encoding, ZIP packaging, or I/O failures.
/// Builds OGC 3D Tiles 1.1 with buildings, 3D bridges, and gridded water tiles.
#[allow(clippy::too_many_arguments)]
pub fn build_3dtiles_bundle_full(
    buildings: &[BuildingRecord],
    bridges: &[BridgeSpec],
    waters: &[WaterPolygon],
    water_grid: (usize, usize),
    bounds: GeoBbox,
    cfg: &Tiles3dBuildConfig,
    exploded_dir: &Path,
    tz_path: &Path,
) -> Result<Tiles3dBuildStats, PackError> {
    build_3dtiles_bundle_with_tunnels(
        buildings,
        bridges,
        &[],
        waters,
        water_grid,
        bounds,
        cfg,
        exploded_dir,
        tz_path,
    )
}

/// Builds OGC 3D Tiles 1.1 with buildings, 3D bridges, tunnel portals, and gridded water tiles.
#[allow(clippy::too_many_arguments)]
pub fn build_3dtiles_bundle_with_tunnels(
    buildings: &[BuildingRecord],
    bridges: &[BridgeSpec],
    tunnels: &[TunnelPortalSpec],
    waters: &[WaterPolygon],
    water_grid: (usize, usize),
    bounds: GeoBbox,
    cfg: &Tiles3dBuildConfig,
    exploded_dir: &Path,
    tz_path: &Path,
) -> Result<Tiles3dBuildStats, PackError> {
    let mut leaves: Vec<LeafTask<'_>> = Vec::new();
    let refs: Vec<&BuildingRecord> = buildings.iter().collect();
    let mut root_tile = partition_quadtree(
        &refs,
        bounds,
        0,
        cfg.max_buildings_per_tile,
        cfg.max_depth,
        &mut leaves,
    );

    let tiles_dir = exploded_dir.join("tiles");
    fs::create_dir_all(&tiles_dir).map_err(|source| PackError::Io {
        path: tiles_dir,
        source,
    })?;

    let mut glb_payloads: Vec<(String, Vec<u8>)> = leaves
        .par_iter()
        .filter_map(|leaf| {
            let mesh = generate_tile_mesh(&leaf.buildings, leaf.origin);
            let (glb, _) = encode_glb_quantized(&mesh).ok()?;
            Some((leaf.tile_rel_path.clone(), glb))
        })
        .collect();

    if let Some((rel, glb, tile)) = compile_bridges_leaf(bridges, bounds)? {
        glb_payloads.push((rel, glb));
        root_tile.children.push(tile);
    }
    if let Some((rel, glb, tile)) = compile_tunnels_leaf(tunnels, bounds)? {
        glb_payloads.push((rel, glb));
        root_tile.children.push(tile);
    }
    append_water_leaves(
        waters,
        water_grid,
        bounds,
        &mut glb_payloads,
        &mut root_tile,
    );

    write_tileset_and_3tz(
        root_tile,
        bounds,
        &cfg.tileset_version,
        &glb_payloads,
        exploded_dir,
        tz_path,
    )
}

fn write_tileset_and_3tz(
    root_tile: TilesetTile,
    bounds: GeoBbox,
    tileset_version: &str,
    glb_payloads: &[(String, Vec<u8>)],
    exploded_dir: &Path,
    tz_path: &Path,
) -> Result<Tiles3dBuildStats, PackError> {
    for (rel, bytes) in glb_payloads {
        let path = exploded_dir.join(rel);
        fs::write(&path, bytes).map_err(|source| PackError::Io { path, source })?;
    }

    let tileset = TilesetJson {
        asset: TilesetAsset {
            version: "1.1".to_string(),
            tileset_version: Some(tileset_version.to_string()),
        },
        geometric_error: (bounds.width_m().max(bounds.height_m()) * 0.5).max(50.0),
        root: root_tile,
    };
    let tileset_bytes =
        serde_json::to_vec_pretty(&tileset).map_err(|err| PackError::Json(err.to_string()))?;
    let tileset_path = exploded_dir.join("tileset.json");
    fs::write(&tileset_path, &tileset_bytes).map_err(|source| PackError::Io {
        path: tileset_path.clone(),
        source,
    })?;
    let (tileset_size_bytes, tileset_sha256_hex) = hash_file_sha256(&tileset_path)?;

    write_3tz_archive(&tileset_bytes, glb_payloads, tz_path)?;
    let (tz_size_bytes, tz_sha256_hex) = hash_file_sha256(tz_path)?;

    Ok(Tiles3dBuildStats {
        glb_count: glb_payloads.len(),
        tz_size_bytes,
        tz_sha256_hex,
        tileset_size_bytes,
        tileset_sha256_hex,
    })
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

fn make_leaf_tile<'a>(
    buildings: &[&'a BuildingRecord],
    cell: GeoBbox,
    region: [f64; 6],
    min_h: f64,
    leaves: &mut Vec<LeafTask<'a>>,
) -> TilesetTile {
    if buildings.is_empty() {
        return TilesetTile {
            bounding_volume: BoundingVolume { region },
            geometric_error: 0.0,
            refine: Some("ADD".to_string()),
            transform: None,
            content: None,
            children: Vec::new(),
        };
    }
    let leaf_id = leaves.len();
    let rel = format!("tiles/{leaf_id}.glb");
    let center = cell.center();
    let origin = (center.lon, center.lat, min_h);
    let transform = enu_to_ecef_matrix(origin.0, origin.1, origin.2);
    leaves.push(LeafTask {
        tile_rel_path: rel.clone(),
        origin,
        buildings: buildings.to_vec(),
    });
    TilesetTile {
        bounding_volume: BoundingVolume { region },
        geometric_error: 0.0,
        refine: Some("ADD".to_string()),
        transform: Some(transform),
        content: Some(TileContent { uri: rel }),
        children: Vec::new(),
    }
}

fn partition_quadtree<'a>(
    buildings: &[&'a BuildingRecord],
    cell: GeoBbox,
    depth: u8,
    max_per_tile: usize,
    max_depth: u8,
    leaves: &mut Vec<LeafTask<'a>>,
) -> TilesetTile {
    let (min_h, max_h) = vertical_bounds(buildings);
    let region = bbox_to_region(cell, min_h, max_h);
    let geom_err = (cell.width_m().max(cell.height_m()) * 0.25).max(10.0);

    if buildings.len() <= max_per_tile || depth >= max_depth {
        return make_leaf_tile(buildings, cell, region, min_h, leaves);
    }

    let mid = cell.center();
    let quads = [
        GeoBbox {
            min_lon: cell.min_lon,
            min_lat: cell.min_lat,
            max_lon: mid.lon,
            max_lat: mid.lat,
        },
        GeoBbox {
            min_lon: mid.lon,
            min_lat: cell.min_lat,
            max_lon: cell.max_lon,
            max_lat: mid.lat,
        },
        GeoBbox {
            min_lon: cell.min_lon,
            min_lat: mid.lat,
            max_lon: mid.lon,
            max_lat: cell.max_lat,
        },
        GeoBbox {
            min_lon: mid.lon,
            min_lat: mid.lat,
            max_lon: cell.max_lon,
            max_lat: cell.max_lat,
        },
    ];
    let mut bins: [Vec<&'a BuildingRecord>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for &b in buildings {
        let Some(c) = b.footprint.centroid() else {
            continue;
        };
        let q_idx = usize::from(c.lon >= mid.lon) + usize::from(c.lat >= mid.lat) * 2;
        if let Some(bin) = bins.get_mut(q_idx) {
            bin.push(b);
        }
    }

    let mut children = Vec::new();
    for (q_idx, qbox) in quads.into_iter().enumerate() {
        if let Some(bin) = bins.get(q_idx)
            && !bin.is_empty()
        {
            children.push(partition_quadtree(
                bin,
                qbox,
                depth.wrapping_add(1),
                max_per_tile,
                max_depth,
                leaves,
            ));
        }
    }

    TilesetTile {
        bounding_volume: BoundingVolume { region },
        geometric_error: geom_err,
        refine: Some("ADD".to_string()),
        transform: None,
        content: None,
        children,
    }
}

fn vertical_bounds(buildings: &[&BuildingRecord]) -> (f64, f64) {
    if buildings.is_empty() {
        return (-10.0, 50.0);
    }
    let mut min_h = f64::INFINITY;
    let mut max_h = f64::NEG_INFINITY;
    for b in buildings {
        let bot = f64::from(b.ground_elev_m - b.skirt_depth_m);
        let top = f64::from(b.ground_elev_m + b.height_m);
        min_h = min_h.min(bot);
        max_h = max_h.max(top);
    }
    (min_h, max_h.max(min_h + 1.0))
}

fn bbox_to_region(bbox: GeoBbox, min_h: f64, max_h: f64) -> [f64; 6] {
    [
        bbox.min_lon.to_radians(),
        bbox.min_lat.to_radians(),
        bbox.max_lon.to_radians(),
        bbox.max_lat.to_radians(),
        min_h,
        max_h,
    ]
}

#[cfg(test)]
mod tests;
