//! Multi-tier building fusion, `building_part` deduplication, and height fallback resolution.

use std::collections::{HashMap, HashSet};

use earth3d_core::{BuildingClass, BuildingRecord, GeoBbox, LonLat, RoofShape, SourceTier};

/// Summary metrics emitted by [`fuse_buildings`].
#[derive(Clone, Debug, Default)]
pub struct FusionReport {
    /// Total input records before fusion.
    pub input_count: usize,
    /// Coarse parent buildings suppressed because child `building_part`s exist.
    pub suppressed_parents: usize,
    /// Base footprints enriched or deduplicated against municipal records.
    pub municipal_merged: usize,
    /// Total fused records emitted.
    pub output_count: usize,
    /// Count of `building_part` sub-volumes emitted.
    pub part_count: usize,
}

const GRID_DEG: f64 = 0.0004;

/// Fuses multi-source building records (`Tier0`..`Tier3`) into a deduplicated, height-complete set.
#[must_use]
pub fn fuse_buildings(records: Vec<BuildingRecord>) -> (Vec<BuildingRecord>, FusionReport) {
    let mut report = FusionReport {
        input_count: records.len(),
        ..FusionReport::default()
    };

    let parent_ids_with_parts: HashSet<String> = records
        .iter()
        .filter(|r| r.is_part)
        .filter_map(|r| r.parent_id.clone())
        .collect();

    let mut tier1_municipal: Vec<BuildingRecord> = Vec::new();
    let mut tier_other: Vec<BuildingRecord> = Vec::new();

    for rec in records {
        if !rec.is_part && (rec.has_parts && parent_ids_with_parts.contains(&rec.id)) {
            report.suppressed_parents = report.suppressed_parents.saturating_add(1);
            continue;
        }
        if !rec.is_part && rec.tier == SourceTier::Tier1MunicipalLod2 {
            tier1_municipal.push(rec);
        } else {
            tier_other.push(rec);
        }
    }

    let (merged_municipal_flags, mut fused) =
        merge_municipal_into_base(&mut tier_other, &tier1_municipal, &mut report);

    for (idx, mrec) in tier1_municipal.into_iter().enumerate() {
        if !merged_municipal_flags.get(idx).copied().unwrap_or(false) {
            fused.push(mrec);
        }
    }

    fused = suppress_overlapped_parts_under_lod2(fused);

    for rec in &mut fused {
        apply_height_and_roof_fallbacks(rec);
        if rec.is_part {
            report.part_count = report.part_count.saturating_add(1);
        }
    }

    report.output_count = fused.len();
    (fused, report)
}

fn merge_municipal_into_base(
    base: &mut Vec<BuildingRecord>,
    municipal: &[BuildingRecord],
    report: &mut FusionReport,
) -> (Vec<bool>, Vec<BuildingRecord>) {
    let grid = build_spatial_grid(municipal);
    let mut matched = vec![false; municipal.len()];

    for rec in base.iter_mut() {
        if rec.is_part || rec.tier < SourceTier::Tier3GlobalBase {
            continue;
        }
        let Some(center) = rec.footprint.centroid() else {
            continue;
        };
        let Some(pbox) = rec.footprint.bbox() else {
            continue;
        };
        if let Some(m_idx) = find_best_municipal_match(center, pbox, municipal, &grid, &matched)
            && let (Some(flag), Some(mrec)) = (matched.get_mut(m_idx), municipal.get(m_idx))
        {
            *flag = true;
            report.municipal_merged = report.municipal_merged.saturating_add(1);
            if let Some(lod2) = &mrec.explicit_lod2 {
                if rec.height_m <= mrec.height_m * 1.35 {
                    rec.explicit_lod2 = Some(lod2.clone());
                    if mrec.height_m > 0.5 {
                        rec.height_m = mrec.height_m;
                    }
                }
            } else if mrec.height_m > 0.5
                && (rec.height_m <= 0.5 || mrec.height_m > rec.height_m * 0.7)
            {
                rec.height_m = mrec.height_m;
            }
            if mrec.ground_elev_m.abs() > 0.01 {
                rec.ground_elev_m = mrec.ground_elev_m;
            }
            rec.tier = SourceTier::Tier1MunicipalLod2;
            if rec.class == BuildingClass::Unknown && mrec.class != BuildingClass::Unknown {
                rec.class = mrec.class;
            }
        }
    }

    (matched, std::mem::take(base))
}

fn build_spatial_grid(records: &[BuildingRecord]) -> HashMap<(i32, i32), Vec<usize>> {
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (idx, rec) in records.iter().enumerate() {
        let Some(center) = rec.footprint.centroid() else {
            continue;
        };
        let cell = grid_cell(center);
        grid.entry(cell).or_default().push(idx);
    }
    grid
}

fn grid_cell(pt: LonLat) -> (i32, i32) {
    (
        (pt.lon / GRID_DEG).floor() as i32,
        (pt.lat / GRID_DEG).floor() as i32,
    )
}

fn find_best_municipal_match(
    center: LonLat,
    pbox: GeoBbox,
    municipal: &[BuildingRecord],
    grid: &HashMap<(i32, i32), Vec<usize>>,
    matched: &[bool],
) -> Option<usize> {
    let (cx, cy) = grid_cell(center);
    let mut best_idx = None;
    let mut best_dist_sq = 0.000_25_f64 * 0.000_25_f64;

    for dx in -1..=1 {
        for dy in -1..=1 {
            let Some(bucket) = grid.get(&(cx.wrapping_add(dx), cy.wrapping_add(dy))) else {
                continue;
            };
            for &m_idx in bucket {
                if matched.get(m_idx).copied().unwrap_or(true) {
                    continue;
                }
                let Some(mrec) = municipal.get(m_idx) else {
                    continue;
                };
                let Some(mbox) = mrec.footprint.bbox() else {
                    continue;
                };
                if !pbox.intersects(&mbox) {
                    continue;
                }
                let Some(mc) = mrec.footprint.centroid() else {
                    continue;
                };
                let d_lon = center.lon - mc.lon;
                let d_lat = center.lat - mc.lat;
                let dist_sq = d_lon * d_lon + d_lat * d_lat;
                if dist_sq < best_dist_sq {
                    best_dist_sq = dist_sq;
                    best_idx = Some(m_idx);
                }
            }
        }
    }
    best_idx
}

fn apply_height_and_roof_fallbacks(rec: &mut BuildingRecord) {
    if rec.height_m <= 0.5 {
        if let Some(floors) = rec.num_floors {
            rec.height_m = (f32::from(floors) * rec.floor_height_m).max(3.0);
        } else {
            let area = rec.footprint.area_m2();
            rec.height_m = match rec.class {
                BuildingClass::Skyscraper => 110.0,
                BuildingClass::Commercial | BuildingClass::Civic => 16.0,
                BuildingClass::Industrial | BuildingClass::Airport => 10.5,
                BuildingClass::Outbuilding => 3.8,
                BuildingClass::Landmark => 24.0,
                BuildingClass::Residential if area > 500.0 => 14.0,
                BuildingClass::Residential | BuildingClass::Unknown if area > 900.0 => 15.0,
                BuildingClass::Residential | BuildingClass::Unknown if area < 60.0 => 4.2,
                BuildingClass::Residential | BuildingClass::Unknown => 9.0,
            };
        }
    }
    if rec.min_height_m >= rec.height_m {
        rec.min_height_m = 0.0;
    }
    if rec.roof_shape != RoofShape::Flat && rec.roof_height_m <= 0.1 {
        let usable = (rec.height_m - rec.min_height_m).max(1.0);
        rec.roof_height_m = (usable * 0.25).clamp(1.2, 4.5);
    } else if rec.roof_shape == RoofShape::Flat {
        rec.roof_height_m = 0.0;
    }
    if rec.roof_height_m > (rec.height_m - rec.min_height_m) * 0.6 {
        rec.roof_height_m = (rec.height_m - rec.min_height_m) * 0.4;
    }
    if rec.height_m >= 80.0
        && matches!(
            rec.class,
            BuildingClass::Unknown | BuildingClass::Commercial | BuildingClass::Residential
        )
    {
        rec.class = BuildingClass::Skyscraper;
    }
    diversify_style(rec);
}

fn suppress_overlapped_parts_under_lod2(records: Vec<BuildingRecord>) -> Vec<BuildingRecord> {
    let lod2_boxes: Vec<(GeoBbox, f32)> = records
        .iter()
        .filter(|r| !r.is_part && r.explicit_lod2.is_some())
        .filter_map(|r| r.footprint.bbox().map(|b| (b, r.height_m)))
        .collect();
    if lod2_boxes.is_empty() {
        return records;
    }
    let mut grid: HashMap<(i32, i32), Vec<(GeoBbox, f32)>> = HashMap::new();
    for &(bbox, h) in &lod2_boxes {
        let cell = grid_cell(bbox.center());
        grid.entry(cell).or_default().push((bbox, h));
    }
    records
        .into_iter()
        .filter(|rec| {
            if !rec.is_part {
                return true;
            }
            let Some(center) = rec.footprint.centroid() else {
                return true;
            };
            let (cx, cy) = grid_cell(center);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let Some(bucket) = grid.get(&(cx.wrapping_add(dx), cy.wrapping_add(dy))) else {
                        continue;
                    };
                    for &(lbox, lh) in bucket {
                        if lbox.contains_point(center.lon, center.lat) && rec.height_m <= lh * 1.30
                        {
                            return false;
                        }
                    }
                }
            }
            true
        })
        .collect()
}

fn diversify_style(rec: &mut BuildingRecord) {
    if rec.facade_rgb.is_some() {
        return;
    }
    let mut h = 2_166_136_261_u32;
    for b in rec.id.as_bytes() {
        h ^= u32::from(*b);
        h = h.wrapping_mul(16_777_619);
    }
    let roll = h % 100;
    if rec.height_m >= 45.0 {
        rec.facade_style_id = if roll < 45 {
            1
        } else if roll < 80 {
            6
        } else {
            3
        };
    } else if rec.height_m >= 15.0 && rec.facade_style_id == 1 {
        rec.facade_style_id = if roll < 45 {
            2
        } else if roll < 75 {
            6
        } else {
            3
        };
    }
}
