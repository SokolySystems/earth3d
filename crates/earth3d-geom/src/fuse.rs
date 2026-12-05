//! Multi-tier building fusion, `building_part` deduplication, and height fallback resolution.

mod lod2_cover;

use std::collections::{HashMap, HashSet};

use earth3d_core::{
    BuildingClass, BuildingRecord, FACADE_STYLE_COMMERCIAL_GLASS, FACADE_STYLE_CONCRETE_MIDRISE,
    FACADE_STYLE_LANDMARK_STONE, FACADE_STYLE_RESIDENTIAL_BRICK, GeoBbox, LonLat, RoofShape,
    SourceTier,
};

/// Summary metrics emitted by [`fuse_buildings`].
#[derive(Clone, Debug, Default)]
pub struct FusionReport {
    /// Total input records before fusion.
    pub input_count: usize,
    /// Coarse parent buildings suppressed because child `building_part`s exist.
    pub suppressed_parents: usize,
    /// Base footprints enriched or deduplicated against municipal records.
    pub municipal_merged: usize,
    /// Extruded footprints dropped because explicit LoD2 geometry already covers them.
    pub lod2_covered: usize,
    /// Total fused records emitted.
    pub output_count: usize,
    /// Count of `building_part` sub-volumes emitted.
    pub part_count: usize,
}

const GRID_DEG: f64 = 0.0004;
const MATCH_DIST_DEG: f64 = 0.00028;

/// Fuses multi-source building records (`Tier0`..`Tier3`) into a deduplicated, height-complete set.
#[must_use]
pub fn fuse_buildings(records: Vec<BuildingRecord>) -> (Vec<BuildingRecord>, FusionReport) {
    let mut report = FusionReport {
        input_count: records.len(),
        ..FusionReport::default()
    };
    let (mut lod2, mut municipal_25d, parts, mut global_base, suppressed_parents) =
        partition_records(records);
    report.suppressed_parents = suppressed_parents;

    let (m25_matched, lod2_superseded_m25) =
        merge_municipal_25d_into_lod2(&mut lod2, &municipal_25d, &mut report);
    let (global_matched, lod2_superseded_ov) =
        merge_global_into_lod2(&mut lod2, &global_base, &lod2_superseded_m25, &mut report);

    let mut remaining_global: Vec<BuildingRecord> = Vec::new();
    for (idx, rec) in global_base.drain(..).enumerate() {
        if !global_matched.get(idx).copied().unwrap_or(false) {
            remaining_global.push(rec);
        }
    }
    let mut surviving_m25: Vec<BuildingRecord> = Vec::new();
    for (idx, rec) in municipal_25d.drain(..).enumerate() {
        if !m25_matched.get(idx).copied().unwrap_or(false) {
            surviving_m25.push(rec);
        }
    }

    let (m25_used_in_base, mut merged_base) =
        merge_municipal_into_base(&mut remaining_global, &surviving_m25, &mut report);

    let mut fused: Vec<BuildingRecord> = Vec::new();
    for (idx, rec) in lod2.into_iter().enumerate() {
        let dead = lod2_superseded_m25.get(idx).copied().unwrap_or(false)
            || lod2_superseded_ov.get(idx).copied().unwrap_or(false);
        if !dead {
            fused.push(rec);
        }
    }
    for (idx, rec) in surviving_m25.into_iter().enumerate() {
        if !m25_used_in_base.get(idx).copied().unwrap_or(false) {
            fused.push(rec);
        }
    }
    fused.append(&mut merged_base);
    fused.extend(parts);
    fused = suppress_overlapped_parts_under_lod2(fused);
    let (covered_out, lod2_covered) = lod2_cover::suppress_footprints_under_lod2(fused);
    fused = covered_out;
    report.lod2_covered = lod2_covered;

    for rec in &mut fused {
        apply_height_and_roof_fallbacks(rec);
        if rec.is_part {
            report.part_count = report.part_count.saturating_add(1);
        }
    }
    report.output_count = fused.len();
    (fused, report)
}

#[allow(clippy::type_complexity)]
fn partition_records(
    records: Vec<BuildingRecord>,
) -> (
    Vec<BuildingRecord>,
    Vec<BuildingRecord>,
    Vec<BuildingRecord>,
    Vec<BuildingRecord>,
    usize,
) {
    let parent_ids_with_parts: HashSet<String> = records
        .iter()
        .filter(|r| r.is_part)
        .filter_map(|r| r.parent_id.clone())
        .collect();
    let mut lod2 = Vec::new();
    let mut municipal_25d = Vec::new();
    let mut parts = Vec::new();
    let mut global_base = Vec::new();
    let mut suppressed_parents = 0_usize;

    for rec in records {
        if !rec.is_part && rec.has_parts && parent_ids_with_parts.contains(&rec.id) {
            suppressed_parents = suppressed_parents.saturating_add(1);
            continue;
        }
        if rec.is_part {
            parts.push(rec);
        } else if rec.explicit_lod2.is_some() {
            lod2.push(rec);
        } else if rec.tier == SourceTier::Tier1MunicipalLod2 {
            municipal_25d.push(rec);
        } else {
            global_base.push(rec);
        }
    }
    (lod2, municipal_25d, parts, global_base, suppressed_parents)
}

fn merge_municipal_25d_into_lod2(
    lod2: &mut [BuildingRecord],
    municipal_25d: &[BuildingRecord],
    report: &mut FusionReport,
) -> (Vec<bool>, Vec<bool>) {
    let grid = build_spatial_grid(lod2);
    let mut m25_matched = vec![false; municipal_25d.len()];
    let mut lod2_superseded = vec![false; lod2.len()];

    for (m_idx, mrec) in municipal_25d.iter().enumerate() {
        let Some((center, pbox)) = footprint_center_and_box(mrec) else {
            continue;
        };
        let Some(l_idx) = find_best_match(center, pbox, lod2, &grid, &lod2_superseded) else {
            continue;
        };
        let Some(lrec) = lod2.get_mut(l_idx) else {
            continue;
        };
        report.municipal_merged = report.municipal_merged.saturating_add(1);
        if mrec.height_m > lrec.height_m * 1.25 && mrec.height_m > 1.0 {
            if let Some(dead) = lod2_superseded.get_mut(l_idx) {
                *dead = true;
            }
        } else {
            if let Some(flag) = m25_matched.get_mut(m_idx) {
                *flag = true;
            }
            if lrec.ground_elev_m.abs() < 0.25 && mrec.ground_elev_m.abs() > 0.25 {
                lrec.ground_elev_m = mrec.ground_elev_m;
            }
            if lrec.class == BuildingClass::Unknown && mrec.class != BuildingClass::Unknown {
                lrec.class = mrec.class;
            }
        }
    }
    (m25_matched, lod2_superseded)
}

fn merge_global_into_lod2(
    lod2: &mut [BuildingRecord],
    global_base: &[BuildingRecord],
    prior_superseded: &[bool],
    report: &mut FusionReport,
) -> (Vec<bool>, Vec<bool>) {
    let grid = build_spatial_grid(lod2);
    let mut global_matched = vec![false; global_base.len()];
    let mut lod2_superseded = vec![false; lod2.len()];

    for (g_idx, grec) in global_base.iter().enumerate() {
        let Some((center, pbox)) = footprint_center_and_box(grec) else {
            continue;
        };
        let excluded: Vec<bool> = prior_superseded
            .iter()
            .zip(lod2_superseded.iter())
            .map(|(&a, &b)| a || b)
            .collect();
        let Some(l_idx) = find_best_match(center, pbox, lod2, &grid, &excluded) else {
            continue;
        };
        let Some(lrec) = lod2.get_mut(l_idx) else {
            continue;
        };
        report.municipal_merged = report.municipal_merged.saturating_add(1);
        if grec.height_m > lrec.height_m * 1.35 && grec.height_m > 1.0 {
            if let Some(dead) = lod2_superseded.get_mut(l_idx) {
                *dead = true;
            }
        } else {
            if let Some(flag) = global_matched.get_mut(g_idx) {
                *flag = true;
            }
            copy_semantic_attrs_into_lod2(grec, lrec);
        }
    }
    (global_matched, lod2_superseded)
}

fn copy_semantic_attrs_into_lod2(src: &BuildingRecord, dst: &mut BuildingRecord) {
    if dst.facade_rgb.is_none() && src.facade_rgb.is_some() {
        dst.facade_rgb = src.facade_rgb;
    }
    if src.roof_rgb != [128, 128, 132] && src.roof_rgb != [255, 255, 255] {
        dst.roof_rgb = src.roof_rgb;
    }
    if dst.class == BuildingClass::Unknown && src.class != BuildingClass::Unknown {
        dst.class = src.class;
    }
    if dst.num_floors.is_none() && src.num_floors.is_some() {
        dst.num_floors = src.num_floors;
    }
    if matches!(
        src.facade_style_id,
        FACADE_STYLE_COMMERCIAL_GLASS
            | FACADE_STYLE_RESIDENTIAL_BRICK
            | FACADE_STYLE_LANDMARK_STONE
    ) {
        dst.facade_style_id = src.facade_style_id;
    }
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
        let Some((center, pbox)) = footprint_center_and_box(rec) else {
            continue;
        };
        if let Some(m_idx) = find_best_match(center, pbox, municipal, &grid, &matched)
            && let (Some(flag), Some(mrec)) = (matched.get_mut(m_idx), municipal.get(m_idx))
        {
            *flag = true;
            report.municipal_merged = report.municipal_merged.saturating_add(1);
            if mrec.height_m > 0.5 && (rec.height_m <= 0.5 || mrec.height_m > rec.height_m * 0.7) {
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

fn footprint_center_and_box(rec: &BuildingRecord) -> Option<(LonLat, GeoBbox)> {
    Some((rec.footprint.centroid()?, rec.footprint.bbox()?))
}

fn build_spatial_grid(records: &[BuildingRecord]) -> HashMap<(i32, i32), Vec<usize>> {
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (idx, rec) in records.iter().enumerate() {
        let Some(center) = rec.footprint.centroid() else {
            continue;
        };
        grid.entry(grid_cell(center)).or_default().push(idx);
    }
    grid
}

fn grid_cell(pt: LonLat) -> (i32, i32) {
    (
        (pt.lon / GRID_DEG).floor() as i32,
        (pt.lat / GRID_DEG).floor() as i32,
    )
}

fn find_best_match(
    center: LonLat,
    pbox: GeoBbox,
    targets: &[BuildingRecord],
    grid: &HashMap<(i32, i32), Vec<usize>>,
    skip: &[bool],
) -> Option<usize> {
    let (cx, cy) = grid_cell(center);
    let mut best_idx = None;
    let mut best_dist_sq = 0.000_65_f64 * 0.000_65_f64;
    let max_d_sq = MATCH_DIST_DEG * MATCH_DIST_DEG;

    for dx in -1..=1 {
        for dy in -1..=1 {
            let Some(bucket) = grid.get(&(cx.wrapping_add(dx), cy.wrapping_add(dy))) else {
                continue;
            };
            for &t_idx in bucket {
                if skip.get(t_idx).copied().unwrap_or(true) {
                    continue;
                }
                let Some(trec) = targets.get(t_idx) else {
                    continue;
                };
                let Some((tc, tbox)) = footprint_center_and_box(trec) else {
                    continue;
                };
                if !pbox.intersects(&tbox) {
                    continue;
                }
                let d_lon = center.lon - tc.lon;
                let d_lat = center.lat - tc.lat;
                let dist_sq = d_lon * d_lon + d_lat * d_lat;
                let qualifies = dist_sq < max_d_sq || bbox_overlap_ratio(pbox, tbox) >= 0.35;
                if qualifies && dist_sq < best_dist_sq {
                    best_dist_sq = dist_sq;
                    best_idx = Some(t_idx);
                }
            }
        }
    }
    best_idx
}

fn bbox_overlap_ratio(a: GeoBbox, b: GeoBbox) -> f64 {
    let iw = (a.max_lon.min(b.max_lon) - a.min_lon.max(b.min_lon)).max(0.0);
    let ih = (a.max_lat.min(b.max_lat) - a.min_lat.max(b.min_lat)).max(0.0);
    let inter = iw * ih;
    let area_a = (a.max_lon - a.min_lon).max(0.0) * (a.max_lat - a.min_lat).max(0.0);
    let area_b = (b.max_lon - b.min_lon).max(0.0) * (b.max_lat - b.min_lat).max(0.0);
    let min_area = area_a.min(area_b);
    if min_area <= 1e-14 {
        return 0.0;
    }
    inter / min_area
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
        grid.entry(grid_cell(bbox.center()))
            .or_default()
            .push((bbox, h));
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
                        if lbox.contains_point(center.lon, center.lat) && rec.height_m <= lh * 1.25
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
    if rec.height_m >= 295.0 {
        if !matches!(
            rec.facade_style_id,
            FACADE_STYLE_RESIDENTIAL_BRICK | FACADE_STYLE_LANDMARK_STONE
        ) {
            rec.facade_style_id = FACADE_STYLE_COMMERCIAL_GLASS;
        }
    } else if rec.height_m >= 120.0 {
        rec.facade_style_id = if roll < 65 {
            FACADE_STYLE_COMMERCIAL_GLASS
        } else if roll < 87 {
            FACADE_STYLE_LANDMARK_STONE
        } else {
            FACADE_STYLE_CONCRETE_MIDRISE
        };
    } else if rec.height_m >= 45.0 {
        rec.facade_style_id = if roll < 45 {
            FACADE_STYLE_COMMERCIAL_GLASS
        } else if roll < 75 {
            FACADE_STYLE_LANDMARK_STONE
        } else {
            FACADE_STYLE_CONCRETE_MIDRISE
        };
    } else if rec.height_m >= 15.0 && rec.facade_style_id == FACADE_STYLE_COMMERCIAL_GLASS {
        rec.facade_style_id = if roll < 45 {
            FACADE_STYLE_RESIDENTIAL_BRICK
        } else if roll < 75 {
            FACADE_STYLE_LANDMARK_STONE
        } else {
            FACADE_STYLE_CONCRETE_MIDRISE
        };
    }
}

#[cfg(test)]
mod tests;
