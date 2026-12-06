//! Source-agnostic LoD2 precedence: any record carrying an explicit LoD2 mesh (CityJSON,
//! 3DBAG, CityGML; whole building or `BuildingPart`) suppresses extruded footprints it covers,
//! so the same building is never emitted twice.

use std::collections::HashMap;

use earth3d_core::{BuildingRecord, FootprintPolygon, GeoBbox};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::FloatOverlay;

use super::copy_semantic_attrs_into_lod2;

/// Share of a footprint's area that LoD2 geometry must cover for the footprint to be dropped.
pub(super) const COVERED_RATIO: f64 = 0.5;
const CELL_DEG: f64 = 0.0005;

type Ring = Vec<[f64; 2]>;

fn rings(poly: &FootprintPolygon) -> Vec<Ring> {
    std::iter::once(&poly.exterior)
        .chain(&poly.interiors)
        .map(|r| r.iter().map(|p| [p.lon, p.lat]).collect())
        .collect()
}

fn signed_area(ring: &[[f64; 2]]) -> f64 {
    let n = ring.len();
    (0..n)
        .filter_map(|i| Some((ring.get(i)?, ring.get((i + 1) % n)?)))
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum::<f64>()
        * 0.5
}

/// Area in squared degrees (only ever used as a ratio of two areas at the same place).
fn shapes_area(shapes: &[Vec<Ring>]) -> f64 {
    shapes
        .iter()
        .map(|s| s.iter().map(|r| signed_area(r)).sum::<f64>().abs())
        .sum()
}

fn cells(b: GeoBbox) -> impl Iterator<Item = (i64, i64)> {
    let c = |v: f64| (v / CELL_DEG).floor() as i64;
    let (x0, x1, y0, y1) = (c(b.min_lon), c(b.max_lon), c(b.min_lat), c(b.max_lat));
    (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
}

/// Fraction of `rec`'s footprint covered by the union of `covers`, and the cover index with
/// the largest single overlap.
fn coverage(rec: &BuildingRecord, covers: &[&BuildingRecord]) -> (f64, Option<usize>) {
    let subj = vec![rings(&rec.footprint)];
    let own = shapes_area(&subj);
    if own <= 0.0 || covers.is_empty() {
        return (0.0, None);
    }
    let clips: Vec<Vec<Ring>> = covers.iter().map(|c| rings(&c.footprint)).collect();
    let union = FloatOverlay::with_subj_and_clip(&subj, &clips)
        .overlay(OverlayRule::Intersect, FillRule::NonZero);
    let best = covers
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let one = FloatOverlay::with_subj_and_clip(&subj, &[rings(&c.footprint)])
                .overlay(OverlayRule::Intersect, FillRule::NonZero);
            (i, shapes_area(&one))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    (shapes_area(&union) / own, best)
}

/// Drops non-LoD2 records whose footprint is at least [`COVERED_RATIO`] covered by LoD2
/// footprints, folding their semantic attributes into the most-overlapping LoD2 record.
/// Returns the survivors and the number dropped.
pub(super) fn suppress_footprints_under_lod2(
    records: Vec<BuildingRecord>,
) -> (Vec<BuildingRecord>, usize) {
    let (mut lod2, others): (Vec<BuildingRecord>, Vec<BuildingRecord>) =
        records.into_iter().partition(|r| r.explicit_lod2.is_some());
    if lod2.is_empty() {
        return (others, 0);
    }
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let boxes: Vec<Option<GeoBbox>> = lod2.iter().map(|r| r.footprint.bbox()).collect();
    for (i, b) in boxes.iter().enumerate() {
        for cell in b.iter().flat_map(|b| cells(*b)) {
            grid.entry(cell).or_default().push(i);
        }
    }
    let mut kept = Vec::with_capacity(others.len());
    let mut dropped = 0_usize;
    for rec in others {
        let Some(rbox) = rec.footprint.bbox() else {
            kept.push(rec);
            continue;
        };
        let mut idx: Vec<usize> = cells(rbox)
            .filter_map(|c| grid.get(&c))
            .flatten()
            .copied()
            .filter(|&i| {
                boxes
                    .get(i)
                    .copied()
                    .flatten()
                    .is_some_and(|b| b.intersects(&rbox))
            })
            .collect();
        idx.sort_unstable();
        idx.dedup();
        let covers: Vec<&BuildingRecord> = idx.iter().filter_map(|&i| lod2.get(i)).collect();
        let (ratio, best) = coverage(&rec, &covers);
        if ratio < COVERED_RATIO {
            kept.push(rec);
            continue;
        }
        if let Some(dst) = best.and_then(|b| idx.get(b)).and_then(|&i| lod2.get_mut(i)) {
            copy_semantic_attrs_into_lod2(&rec, dst);
        }
        dropped = dropped.wrapping_add(1);
    }
    lod2.append(&mut kept);
    (lod2, dropped)
}
