//! Hilbert-ordered `PMTiles` v3 compiler for global/regional vector 3D building archives.

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use earth3d_core::{BuildingRecord, GeoBbox, LonLat};
use flate2::Compression as GzCompression;
use flate2::write::GzEncoder;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::FloatOverlay;
use pmtiles::{Compression, PmTilesWriter, TileCoord, TileId, TileType};
use rayon::prelude::*;

use crate::error::PackError;
use crate::hash::hash_file_sha256;
use crate::mvt::{
    AttributeValue, EncodedFeature, FeatureGeometry, MvtLayerInput, TilePolygon, encode_tile,
};

const TILE_EXTENT: f64 = 4_096.0;
const CLIP_BUFFER: f64 = 64.0;
const MAX_MERCATOR_LAT: f64 = 85.051_128_78;

/// Configuration for compiling a `PMTiles` v3 building archive.
#[derive(Clone, Debug)]
pub struct PmtilesBuildConfig {
    /// Minimum zoom level (e.g. `10`).
    pub min_zoom: u8,
    /// Maximum zoom level (e.g. `15`).
    pub max_zoom: u8,
    /// Archive title stored in TileJSON metadata.
    pub title: String,
    /// Attribution string stored in TileJSON metadata.
    pub attribution: String,
}

impl Default for PmtilesBuildConfig {
    fn default() -> Self {
        Self {
            min_zoom: 10,
            max_zoom: 15,
            title: "earth3d Open 3D Buildings".to_string(),
            attribution:
                "© Overture Maps Foundation, © OpenStreetMap contributors, NYC Open Data, USGS"
                    .to_string(),
        }
    }
}

/// Output metrics of a compiled `PMTiles` archive.
#[derive(Clone, Debug)]
pub struct PmtilesBuildStats {
    /// Number of non-empty MVT tiles written.
    pub tile_count: usize,
    /// Final `.pmtiles` file size in bytes.
    pub size_bytes: u64,
    /// Lowercase SHA-256 hex digest of the `.pmtiles` archive.
    pub sha256_hex: String,
}

struct ProjectedBuilding<'a> {
    rec: &'a BuildingRecord,
    feat_id: u64,
    min_mx: f64,
    min_my: f64,
    max_mx: f64,
    max_my: f64,
    exterior: Vec<[f64; 2]>,
    interiors: Vec<Vec<[f64; 2]>>,
}

/// Compiles `buildings` into a Hilbert-ordered, gzip-compressed `PMTiles` v3 archive at `out_path`.
///
/// # Errors
///
/// Returns [`PackError`] if tile encoding, writing, or hashing fails.
pub fn build_pmtiles_archive(
    buildings: &[BuildingRecord],
    bounds: GeoBbox,
    cfg: &PmtilesBuildConfig,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    let projected: Vec<ProjectedBuilding<'_>> = buildings
        .iter()
        .enumerate()
        .filter_map(|(i, b)| project_building(b, (i as u64).wrapping_add(1)))
        .collect();

    let mut tile_bins: BTreeMap<(u8, u32, u32), Vec<usize>> = BTreeMap::new();
    for zoom in cfg.min_zoom..=cfg.max_zoom {
        let min_h = zoom_min_height(zoom, cfg.max_zoom);
        for (b_idx, pb) in projected.iter().enumerate() {
            if pb.rec.height_m < min_h {
                continue;
            }
            if let Some((x0, y0, x1, y1)) =
                covered_tiles(pb.min_mx, pb.min_my, pb.max_mx, pb.max_my, zoom)
            {
                for tx in x0..=x1 {
                    for ty in y0..=y1 {
                        tile_bins.entry((zoom, tx, ty)).or_default().push(b_idx);
                    }
                }
            }
        }
    }

    let bin_vec: Vec<((u8, u32, u32), Vec<usize>)> = tile_bins.into_iter().collect();
    let mut encoded_tiles: Vec<(TileId, Vec<u8>)> = bin_vec
        .par_iter()
        .filter_map(|&((zoom, tx, ty), ref indices)| {
            let gz = encode_single_tile(zoom, tx, ty, indices, &projected)?;
            let coord = TileCoord::new(zoom, tx, ty).ok()?;
            Some((TileId::from(coord), gz))
        })
        .collect();

    encoded_tiles.sort_by_key(|(tid, _)| *tid);
    write_pmtiles_file(&encoded_tiles, bounds, cfg, out_path)
}

fn zoom_min_height(zoom: u8, max_zoom: u8) -> f32 {
    if zoom >= max_zoom.saturating_sub(2) {
        0.0
    } else if zoom == max_zoom.saturating_sub(3) {
        15.0
    } else if zoom == max_zoom.saturating_sub(4) {
        35.0
    } else {
        70.0
    }
}

fn encode_single_tile(
    zoom: u8,
    tx: u32,
    ty: u32,
    indices: &[usize],
    projected: &[ProjectedBuilding<'_>],
) -> Option<Vec<u8>> {
    let mut features = Vec::with_capacity(indices.len());
    for &idx in indices {
        let pb = projected.get(idx)?;
        let clipped = clip_building_to_tile(pb, zoom, tx, ty);
        if clipped.is_empty() {
            continue;
        }
        features.push(EncodedFeature {
            id: pb.feat_id,
            attributes: building_attributes(pb.rec),
            geometry: FeatureGeometry::Polygons(clipped),
        });
    }
    if features.is_empty() {
        return None;
    }
    let raw_mvt = encode_tile(&[MvtLayerInput {
        name: "buildings".to_string(),
        extent: TILE_EXTENT as u32,
        features,
    }]);
    if raw_mvt.is_empty() {
        return None;
    }
    let mut encoder = GzEncoder::new(Vec::new(), GzCompression::fast());
    encoder.write_all(&raw_mvt).ok()?;
    encoder.finish().ok()
}

fn building_attributes(rec: &BuildingRecord) -> Vec<(String, AttributeValue)> {
    let roof_hex = format!(
        "#{:02x}{:02x}{:02x}",
        rec.roof_rgb[0], rec.roof_rgb[1], rec.roof_rgb[2]
    );
    let f_rgb = rec
        .facade_rgb
        .unwrap_or_else(|| earth3d_core::style::default_facade_rgb(rec.facade_style_id));
    let facade_hex = format!("#{:02x}{:02x}{:02x}", f_rgb[0], f_rgb[1], f_rgb[2]);
    let s = |k: &str, v: String| (k.to_string(), AttributeValue::String(v));
    let f = |k: &str, v: f32| (k.to_string(), AttributeValue::Double(f64::from(v)));
    let i = |k: &str, v: i64| (k.to_string(), AttributeValue::Int(v));
    vec![
        s("id", rec.id.clone()),
        i("tier", i64::from(rec.tier as u8)),
        f("height", rec.height_m),
        f("min_height", rec.min_height_m),
        f("base_elev", rec.ground_elev_m),
        f("skirt_m", rec.skirt_depth_m),
        s("roof_shape", rec.roof_shape.as_tag().to_string()),
        f("roof_height", rec.roof_height_m),
        s("roof_rgb", roof_hex),
        s("facade_rgb", facade_hex),
        i("style_id", i64::from(rec.facade_style_id)),
        f("floor_h", rec.floor_height_m),
        s("class", rec.class.as_tag().to_string()),
    ]
}

fn clip_building_to_tile(
    pb: &ProjectedBuilding<'_>,
    zoom: u8,
    tile_x: u32,
    tile_y: u32,
) -> Vec<TilePolygon> {
    let n = f64::from(1_u32 << zoom);
    let ext_tile: Vec<[f64; 2]> = pb
        .exterior
        .iter()
        .map(|&[mx, my]| {
            [
                (mx * n - f64::from(tile_x)) * TILE_EXTENT,
                (my * n - f64::from(tile_y)) * TILE_EXTENT,
            ]
        })
        .collect();
    if ext_tile.len() < 3 {
        return Vec::new();
    }
    let mut shape = Vec::with_capacity(1 + pb.interiors.len());
    shape.push(ext_tile);
    for hole in &pb.interiors {
        let hole_tile: Vec<[f64; 2]> = hole
            .iter()
            .map(|&[mx, my]| {
                [
                    (mx * n - f64::from(tile_x)) * TILE_EXTENT,
                    (my * n - f64::from(tile_y)) * TILE_EXTENT,
                ]
            })
            .collect();
        if hole_tile.len() >= 3 {
            shape.push(hole_tile);
        }
    }
    let clip_min = -CLIP_BUFFER;
    let clip_max = TILE_EXTENT + CLIP_BUFFER;
    let clip_rect = vec![
        [clip_min, clip_min],
        [clip_max, clip_min],
        [clip_max, clip_max],
        [clip_min, clip_max],
    ];
    let clipped = FloatOverlay::with_subj_and_clip(&[shape], &clip_rect)
        .overlay(OverlayRule::Intersect, FillRule::EvenOdd);

    let mut out = Vec::with_capacity(clipped.len());
    for s in clipped {
        let Some((ext_f, holes_f)) = s.split_first() else {
            continue;
        };
        let exterior = quantize_ring(ext_f);
        if exterior.len() < 3 {
            continue;
        }
        let interiors = holes_f
            .iter()
            .map(|h| quantize_ring(h))
            .filter(|h| h.len() >= 3)
            .collect();
        out.push(TilePolygon {
            exterior,
            interiors,
        });
    }
    out
}

fn quantize_ring(pts: &[[f64; 2]]) -> Vec<(i32, i32)> {
    pts.iter()
        .map(|&[x, y]| (x.round() as i32, y.round() as i32))
        .collect()
}

fn project_building(rec: &BuildingRecord, feat_id: u64) -> Option<ProjectedBuilding<'_>> {
    let exterior = project_ring(&rec.footprint.exterior);
    let &[fx, fy] = exterior.first()?;
    if exterior.len() < 3 {
        return None;
    }
    let (mut min_mx, mut min_my, mut max_mx, mut max_my) = (fx, fy, fx, fy);
    for &[mx, my] in &exterior {
        min_mx = min_mx.min(mx);
        max_mx = max_mx.max(mx);
        min_my = min_my.min(my);
        max_my = max_my.max(my);
    }
    let interiors = rec
        .footprint
        .interiors
        .iter()
        .map(|h| project_ring(h))
        .filter(|h| h.len() >= 3)
        .collect();
    Some(ProjectedBuilding {
        rec,
        feat_id,
        min_mx,
        min_my,
        max_mx,
        max_my,
        exterior,
        interiors,
    })
}

fn project_ring(pts: &[LonLat]) -> Vec<[f64; 2]> {
    pts.iter()
        .map(|pt| {
            let x = (pt.lon + 180.0) / 360.0;
            let lat_rad = pt
                .lat
                .clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT)
                .to_radians();
            let y = (1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / PI) * 0.5;
            [x, y]
        })
        .collect()
}

fn covered_tiles(
    min_mx: f64,
    min_my: f64,
    max_mx: f64,
    max_my: f64,
    zoom: u8,
) -> Option<(u32, u32, u32, u32)> {
    let n = 1_u32 << zoom;
    let nf = f64::from(n);
    let pad = CLIP_BUFFER / TILE_EXTENT;
    let x0 = ((min_mx * nf - pad).floor() as i64).clamp(0, i64::from(n) - 1) as u32;
    let x1 = ((max_mx * nf + pad).floor() as i64).clamp(0, i64::from(n) - 1) as u32;
    let y0 = ((min_my * nf - pad).floor() as i64).clamp(0, i64::from(n) - 1) as u32;
    let y1 = ((max_my * nf + pad).floor() as i64).clamp(0, i64::from(n) - 1) as u32;
    (x0 <= x1 && y0 <= y1).then_some((x0, y0, x1, y1))
}

fn write_pmtiles_file(
    tiles: &[(TileId, Vec<u8>)],
    bounds: GeoBbox,
    cfg: &PmtilesBuildConfig,
    out_path: &Path,
) -> Result<PmtilesBuildStats, PackError> {
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|source| PackError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let part_path = out_path.with_extension("pmtiles.part");
    let file = File::create(&part_path).map_err(|source| PackError::Io {
        path: part_path.clone(),
        source,
    })?;
    let center = bounds.center();
    let center_zoom = cfg.min_zoom.midpoint(cfg.max_zoom);
    let metadata = serde_json::json!({
        "name": cfg.title,
        "attribution": cfg.attribution,
        "format": "pbf",
        "vector_layers": [{
            "id": "buildings",
            "minzoom": cfg.min_zoom,
            "maxzoom": cfg.max_zoom,
            "fields": {
                "id": "String", "tier": "Number", "height": "Number",
                "min_height": "Number", "base_elev": "Number", "skirt_m": "Number",
                "roof_shape": "String", "roof_height": "Number", "roof_rgb": "String",
                "facade_rgb": "String", "style_id": "Number", "floor_h": "Number",
                "class": "String"
            }
        }]
    });
    let mut writer = PmTilesWriter::new(TileType::Mvt)
        .internal_compression(Compression::Gzip)
        .tile_compression(Compression::Gzip)
        .min_zoom(cfg.min_zoom)
        .max_zoom(cfg.max_zoom)
        .bounds(
            bounds.min_lon,
            bounds.min_lat,
            bounds.max_lon,
            bounds.max_lat,
        )
        .center(center.lon, center.lat)
        .center_zoom(center_zoom)
        .metadata(&metadata.to_string())
        .create(file)
        .map_err(|err| PackError::Pmtiles {
            path: part_path.clone(),
            reason: err.to_string(),
        })?;
    for (tid, payload) in tiles {
        writer
            .add_raw_tile(TileCoord::from(*tid), payload)
            .map_err(|err| PackError::Pmtiles {
                path: part_path.clone(),
                reason: err.to_string(),
            })?;
    }
    writer.finalize().map_err(|err| PackError::Pmtiles {
        path: part_path.clone(),
        reason: err.to_string(),
    })?;
    fs::rename(&part_path, out_path).map_err(|source| PackError::Io {
        path: out_path.to_path_buf(),
        source,
    })?;
    let (size_bytes, sha256_hex) = hash_file_sha256(out_path)?;
    Ok(PmtilesBuildStats {
        tile_count: tiles.len(),
        size_bytes,
        sha256_hex,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use earth3d_core::{BuildingClass, FootprintPolygon, RoofShape, SourceTier};

    #[test]
    fn builds_and_reads_pmtiles_v3() {
        let p = |lon, lat| LonLat { lon, lat };
        let rec = BuildingRecord {
            id: "ov_test".to_string(),
            parent_id: None,
            is_part: false,
            has_parts: false,
            tier: SourceTier::Tier1MunicipalLod2,
            source: "test".to_string(),
            footprint: FootprintPolygon {
                exterior: vec![
                    p(-73.986, 40.748),
                    p(-73.985, 40.748),
                    p(-73.985, 40.749),
                    p(-73.986, 40.749),
                ],
                interiors: Vec::new(),
            },
            height_m: 120.0,
            min_height_m: 0.0,
            ground_elev_m: 10.0,
            skirt_depth_m: 3.0,
            num_floors: Some(32),
            floor_height_m: 3.7,
            roof_shape: RoofShape::Flat,
            roof_height_m: 0.0,
            roof_direction_deg: None,
            roof_rgb: [140, 145, 150],
            facade_rgb: None,
            facade_style_id: 1,
            class: BuildingClass::Skyscraper,
            explicit_lod2: None,
        };
        let bounds = GeoBbox::new(-73.99, 40.74, -73.98, 40.75).expect("bounds");
        let tmp = std::env::temp_dir().join("earth3d_test_buildings.pmtiles");
        drop(fs::remove_file(&tmp));
        let cfg = PmtilesBuildConfig {
            min_zoom: 12,
            max_zoom: 14,
            ..PmtilesBuildConfig::default()
        };
        let stats = build_pmtiles_archive(&[rec], bounds, &cfg, &tmp).expect("build pmtiles");
        assert!(stats.tile_count >= 3);
        assert!(stats.size_bytes > 127);
        let bytes = fs::read(&tmp).expect("read pmtiles");
        assert_eq!(bytes.get(..7), Some(b"PMTiles".as_slice()));
        assert_eq!(bytes.get(7).copied(), Some(3));
        let off_bytes: [u8; 8] = bytes
            .get(56..64)
            .expect("data_offset")
            .try_into()
            .expect("8 bytes");
        let data_off = usize::try_from(u64::from_le_bytes(off_bytes)).expect("usize");
        let tile_slice = bytes.get(data_off..).expect("tile data slice");
        assert_eq!(tile_slice.get(..2), Some([0x1f_u8, 0x8b].as_slice()));
        let mut gz = flate2::read::GzDecoder::new(tile_slice);
        let mut mvt = Vec::new();
        std::io::Read::read_to_end(&mut gz, &mut mvt).expect("gunzip single MVT");
        assert_ne!(mvt.get(..2), Some([0x1f_u8, 0x8b].as_slice()));
        assert!(mvt.windows(9).any(|w| w == b"buildings"));
        assert!(mvt.windows(8).any(|w| w == b"roof_rgb"));
        assert!(mvt.windows(10).any(|w| w == b"facade_rgb"));
        drop(fs::remove_file(&tmp));
    }
}
