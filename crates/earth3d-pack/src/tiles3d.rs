//! OGC 3D Tiles 1.1 spatial quadtree builder (`tileset.json` + `.glb` + `.3tz` archive).

use std::fs;
use std::io::Write;
use std::path::Path;

use earth3d_core::{
    BoundingVolume, BuildingRecord, GeoBbox, TileContent, TilesetAsset, TilesetJson, TilesetTile,
    enu_to_ecef_matrix,
};
use earth3d_geom::generate_tile_mesh;
use md5::{Digest, Md5};
use rayon::prelude::*;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::PackError;
use crate::glb::encode_glb_quantized;
use crate::hash::hash_file_sha256;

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
            max_buildings_per_tile: 600,
            max_depth: 6,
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
    let mut leaves: Vec<LeafTask<'_>> = Vec::new();
    let refs: Vec<&BuildingRecord> = buildings.iter().collect();
    let root_tile = partition_quadtree(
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

    let glb_payloads: Vec<(String, Vec<u8>)> = leaves
        .par_iter()
        .filter_map(|leaf| {
            let mesh = generate_tile_mesh(&leaf.buildings, leaf.origin);
            let (glb, _) = encode_glb_quantized(&mesh).ok()?;
            Some((leaf.tile_rel_path.clone(), glb))
        })
        .collect();

    for (rel, bytes) in &glb_payloads {
        let path = exploded_dir.join(rel);
        fs::write(&path, bytes).map_err(|source| PackError::Io { path, source })?;
    }

    let tileset = TilesetJson {
        asset: TilesetAsset {
            version: "1.1".to_string(),
            tileset_version: Some(cfg.tileset_version.clone()),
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

    write_3tz_archive(&tileset_bytes, &glb_payloads, tz_path)?;
    let (tz_size_bytes, tz_sha256_hex) = hash_file_sha256(tz_path)?;

    Ok(Tiles3dBuildStats {
        glb_count: glb_payloads.len(),
        tz_size_bytes,
        tz_sha256_hex,
        tileset_size_bytes,
        tileset_sha256_hex,
    })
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

fn write_3tz_archive(
    tileset_bytes: &[u8],
    glbs: &[(String, Vec<u8>)],
    tz_path: &Path,
) -> Result<(), PackError> {
    if let Some(parent) = tz_path.parent() {
        fs::create_dir_all(parent).map_err(|source| PackError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let mut entries: Vec<(&str, &[u8])> = Vec::with_capacity(1 + glbs.len());
    entries.push(("tileset.json", tileset_bytes));
    for (rel, bytes) in glbs {
        entries.push((rel.as_str(), bytes.as_slice()));
    }

    let dummy_index = vec![0_u8; entries.len().saturating_mul(24)];
    let pass1_bytes = write_zip_bytes(&dummy_index, &entries, tz_path)?;
    let index_bytes = compute_3tz_index(&pass1_bytes, &entries, tz_path)?;
    let final_bytes = write_zip_bytes(&index_bytes, &entries, tz_path)?;

    let part_path = tz_path.with_extension("3tz.part");
    fs::write(&part_path, &final_bytes).map_err(|source| PackError::Io {
        path: part_path.clone(),
        source,
    })?;
    fs::rename(&part_path, tz_path).map_err(|source| PackError::Io {
        path: tz_path.to_path_buf(),
        source,
    })?;
    Ok(())
}

fn write_zip_bytes(
    index_bytes: &[u8],
    entries: &[(&str, &[u8])],
    tz_path: &Path,
) -> Result<Vec<u8>, PackError> {
    let cursor = std::io::Cursor::new(Vec::new());
    let mut zw = ZipWriter::new(cursor);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    zw.start_file("@3dtilesIndex1@", opts)
        .map_err(|err| PackError::Zip {
            path: tz_path.to_path_buf(),
            reason: err.to_string(),
        })?;
    zw.write_all(index_bytes).map_err(|source| PackError::Io {
        path: tz_path.to_path_buf(),
        source,
    })?;

    for &(name, data) in entries {
        zw.start_file(name, opts).map_err(|err| PackError::Zip {
            path: tz_path.to_path_buf(),
            reason: err.to_string(),
        })?;
        zw.write_all(data).map_err(|source| PackError::Io {
            path: tz_path.to_path_buf(),
            source,
        })?;
    }
    let finished = zw.finish().map_err(|err| PackError::Zip {
        path: tz_path.to_path_buf(),
        reason: err.to_string(),
    })?;
    Ok(finished.into_inner())
}

fn compute_3tz_index(
    zip_bytes: &[u8],
    entries: &[(&str, &[u8])],
    tz_path: &Path,
) -> Result<Vec<u8>, PackError> {
    let mut archive =
        ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|err| PackError::Zip {
            path: tz_path.to_path_buf(),
            reason: err.to_string(),
        })?;
    let mut rows: Vec<([u8; 16], u64)> = Vec::with_capacity(entries.len());
    for (idx, &(name, _)) in entries.iter().enumerate() {
        let zf = archive
            .by_index(idx.wrapping_add(1))
            .map_err(|err| PackError::Zip {
                path: tz_path.to_path_buf(),
                reason: err.to_string(),
            })?;
        let offset = zf.header_start();
        let hash: [u8; 16] = Md5::digest(name.as_bytes()).into();
        rows.push((hash, offset));
    }
    rows.sort_by_key(|a| a.0);

    let mut table = Vec::with_capacity(rows.len().saturating_mul(24));
    for (hash, offset) in rows {
        table.extend_from_slice(&hash);
        table.extend_from_slice(&offset.to_le_bytes());
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use earth3d_core::{BuildingClass, FootprintPolygon, LonLat, RoofShape, SourceTier};

    fn sample_test_building() -> BuildingRecord {
        BuildingRecord {
            id: "test_bldg".to_string(),
            parent_id: None,
            is_part: false,
            has_parts: false,
            tier: SourceTier::Tier1MunicipalLod2,
            source: "test".to_string(),
            footprint: FootprintPolygon {
                exterior: vec![
                    LonLat {
                        lon: -73.986,
                        lat: 40.748,
                    },
                    LonLat {
                        lon: -73.985,
                        lat: 40.748,
                    },
                    LonLat {
                        lon: -73.985,
                        lat: 40.749,
                    },
                    LonLat {
                        lon: -73.986,
                        lat: 40.749,
                    },
                ],
                interiors: Vec::new(),
            },
            height_m: 42.0,
            min_height_m: 0.0,
            ground_elev_m: 12.0,
            skirt_depth_m: 3.0,
            num_floors: Some(12),
            floor_height_m: 3.5,
            roof_shape: RoofShape::Gabled,
            roof_height_m: 3.5,
            roof_direction_deg: None,
            roof_rgb: [150, 120, 110],
            facade_rgb: None,
            facade_style_id: 2,
            class: BuildingClass::Commercial,
            explicit_lod2: None,
        }
    }

    #[test]
    fn builds_valid_3tz_with_sorted_md5_index() {
        let rec = sample_test_building();
        let bounds = GeoBbox::new(-73.99, 40.74, -73.98, 40.75).expect("bounds");
        let tmp_dir = std::env::temp_dir().join("earth3d_test_3tz");
        drop(fs::remove_dir_all(&tmp_dir));
        let tz_path = tmp_dir.join("out.3tz");
        let stats = build_3dtiles_bundle(
            &[rec],
            bounds,
            &Tiles3dBuildConfig::default(),
            &tmp_dir.join("3dtiles"),
            &tz_path,
        )
        .expect("build 3dtiles");
        assert_eq!(stats.glb_count, 1);

        let raw = fs::read(&tz_path).expect("read 3tz");
        let mut archive = ZipArchive::new(std::io::Cursor::new(&raw)).expect("zip");
        let mut idx_bytes = Vec::new();
        {
            use std::io::Read;
            archive
                .by_name("@3dtilesIndex1@")
                .expect("index entry")
                .read_to_end(&mut idx_bytes)
                .expect("read index");
        }
        assert_eq!(idx_bytes.len(), 2 * 24);
        let tileset_md5: [u8; 16] = Md5::digest(b"tileset.json").into();
        let entry = idx_bytes
            .as_chunks::<24>()
            .0
            .iter()
            .find(|c| c[..16] == tileset_md5)
            .expect("tileset entry in index");
        let off = u64::from_le_bytes(entry[16..24].try_into().expect("8 bytes")) as usize;
        assert_eq!(&raw[off..off + 4], b"PK\x03\x04");
        drop(fs::remove_dir_all(&tmp_dir));
    }
}
