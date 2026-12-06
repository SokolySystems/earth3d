//! Turns tree evidence into tree instances: mapped trees where they are mapped, rows along their
//! line, and stand polygons filled at the spacing of their class.

use std::collections::BTreeSet;

use earth3d_core::{FootprintPolygon, GeoBbox, LonLat, WaterPolygon};

use super::TreeTuple;
use super::evidence::{StandClass, TreeEvidence};
use super::spacing::SpacingIndex;
use crate::local_frame::LocalFrame;
use crate::overture_landcover::point_in_poly;

/// Trunk spacing along a mapped tree row; avenue trees are planted 6-10 m apart.
const ROW_SPACING_M: f64 = 8.0;
/// Two mapped positions closer than this are one trunk (a tree node drawn on its row, or the
/// same tree entered twice).
const SAME_TRUNK_M: f64 = 2.0;
/// Share of the cell a scattered trunk may wander from its centre, so stands show no grid.
const JITTER: f64 = 0.72;
/// Bounds on what a viewer has to download and instance for one region.
const MAX_MAPPED_TREES: usize = 150_000;
const MAX_STAND_TREES: usize = 60_000;

/// Where trees are placed and what scattered ones must avoid.
pub(crate) struct Site<'a> {
    pub bbox: GeoBbox,
    pub clip_ring: Option<&'a [(f64, f64)]>,
    pub waters: &'a [WaterPolygon],
    /// Ground elevation in metres at `(lon, lat)`.
    pub elevation: &'a dyn Fn(f64, f64) -> f64,
}

impl Site<'_> {
    fn admits(&self, p: LonLat) -> bool {
        self.bbox.contains_point(p.lon, p.lat)
            && self
                .clip_ring
                .is_none_or(|ring| ring_contains(ring, p.lon, p.lat))
    }
}

/// Trees placed from one region's evidence.
#[derive(Debug, Default)]
pub(crate) struct Placed {
    /// Mapped trees and trees along mapped rows.
    pub mapped: Vec<TreeTuple>,
    /// Trees scattered over mapped woods.
    pub woods: Vec<TreeTuple>,
    /// Trees scattered over parks, gardens and cemeteries.
    pub green_spaces: Vec<TreeTuple>,
}

fn ring_contains(ring: &[(f64, f64)], lon: f64, lat: f64) -> bool {
    let Some(&(mut px, mut py)) = ring.last() else {
        return false;
    };
    let mut inside = false;
    for &(cx, cy) in ring {
        if (cy > lat) != (py > lat) && lon < (px - cx) * (lat - cy) / (py - cy) + cx {
            inside = !inside;
        }
        (px, py) = (cx, cy);
    }
    inside
}

fn mix(a: i64, b: i64, salt: u32) -> u32 {
    let mut x = (a as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((b as u32).wrapping_mul(668_265_263))
        .wrapping_add(salt.wrapping_mul(2_246_822_519));
    x = (x ^ (x >> 13)).wrapping_mul(1_274_126_177);
    x ^ (x >> 16)
}

/// Polygons with their bounds, so most containment tests end at a bounds check.
struct BoundedPolygons<'a>(Vec<(GeoBbox, &'a FootprintPolygon)>);

impl<'a> BoundedPolygons<'a> {
    fn new(polys: impl Iterator<Item = &'a FootprintPolygon>) -> Self {
        Self(polys.filter_map(|p| p.bbox().map(|b| (b, p))).collect())
    }

    fn contain(&self, p: LonLat) -> bool {
        self.0
            .iter()
            .any(|(b, poly)| b.contains_point(p.lon, p.lat) && point_in_poly(p.lon, p.lat, poly))
    }
}

struct Placer<'a> {
    site: &'a Site<'a>,
    frame: LocalFrame,
    /// Every tree placed so far, whatever its source.
    taken: SpacingIndex,
}

impl Placer<'_> {
    /// Crown radius: mapped trees are mostly street trees, kept narrower than the open-grown
    /// crowns of parks and woods.
    fn tuple(&self, xy: (f64, f64), mapped: bool) -> TreeTuple {
        let p = self.frame.to_lonlat(xy.0, xy.1);
        let h = mix(
            (xy.0 * 10.0).round() as i64,
            (xy.1 * 10.0).round() as i64,
            1,
        );
        let lobe = f64::from((h >> 16) % 5);
        let radius = if mapped {
            2.8 + lobe * 0.55
        } else {
            3.8 + lobe * 0.78
        };
        // Decimetre-grade digits are all a viewer uses; full doubles triple the file.
        let round = |v: f64, per_unit: f64| (v * per_unit).round() / per_unit;
        [
            round(p.lon, 1e7),
            round(p.lat, 1e7),
            round((self.site.elevation)(p.lon, p.lat), 100.0),
            round(radius, 100.0),
            f64::from(h >> 20),
        ]
    }

    fn place_mapped(&mut self, evidence: &TreeEvidence) -> Vec<TreeTuple> {
        let mut trunks = SpacingIndex::default();
        let mut out = Vec::new();
        let rows = evidence
            .rows
            .iter()
            .flat_map(|row| row_positions(row, self.frame));
        let trees = evidence.trees.iter().map(|p| self.frame.to_xy(*p));
        for xy in trees.chain(rows).collect::<Vec<_>>() {
            let p = self.frame.to_lonlat(xy.0, xy.1);
            if !self.site.admits(p) || trunks.any_within(xy, SAME_TRUNK_M) {
                continue;
            }
            trunks.insert(xy);
            self.taken.insert(xy);
            out.push(self.tuple(xy, true));
        }
        out
    }

    /// Fills the polygons of `class` on one jittered grid shared by all of them, so overlapping
    /// polygons place a trunk once and small polygons get trees in proportion to their area.
    fn place_stands(
        &mut self,
        class: StandClass,
        evidence: &TreeEvidence,
        waters: &BoundedPolygons<'_>,
        open_ground: &BoundedPolygons<'_>,
    ) -> Vec<TreeTuple> {
        let step = class.spacing_m();
        let mut cells = BTreeSet::new();
        let mut placed = Vec::new();
        for (_, poly) in evidence.stands.iter().filter(|(c, _)| *c == class) {
            let Some(bounds) = poly.bbox().and_then(|b| intersection(b, self.site.bbox)) else {
                continue;
            };
            let lo = self.frame.to_xy(LonLat {
                lon: bounds.min_lon,
                lat: bounds.min_lat,
            });
            let hi = self.frame.to_xy(LonLat {
                lon: bounds.max_lon,
                lat: bounds.max_lat,
            });
            let span = |a: f64, b: f64| (a / step).floor() as i64..=(b / step).floor() as i64;
            for iy in span(lo.1, hi.1) {
                for ix in span(lo.0, hi.0) {
                    if cells.contains(&(ix, iy)) {
                        continue;
                    }
                    let h = mix(ix, iy, class as u32);
                    let jitter = |bits: u32| (f64::from(bits & 0xff) / 255.0 - 0.5) * JITTER;
                    let xy = (
                        (ix as f64 + 0.5 + jitter(h)) * step,
                        (iy as f64 + 0.5 + jitter(h >> 8)) * step,
                    );
                    let p = self.frame.to_lonlat(xy.0, xy.1);
                    let free = self.site.admits(p)
                        && point_in_poly(p.lon, p.lat, poly)
                        && !waters.contain(p)
                        && !(class.yields_to_open_ground() && open_ground.contain(p))
                        && !self.taken.any_within(xy, step);
                    if free {
                        cells.insert((ix, iy));
                        placed.push(xy);
                    }
                }
            }
        }
        for xy in &placed {
            self.taken.insert(*xy);
        }
        placed.iter().map(|xy| self.tuple(*xy, false)).collect()
    }
}

fn intersection(a: GeoBbox, b: GeoBbox) -> Option<GeoBbox> {
    GeoBbox::new(
        a.min_lon.max(b.min_lon),
        a.min_lat.max(b.min_lat),
        a.max_lon.min(b.max_lon),
        a.max_lat.min(b.max_lat),
    )
}

/// Trunk positions along a mapped row: one at each end and evenly between, as rows are drawn
/// from first trunk to last.
fn row_positions(row: &[LonLat], frame: LocalFrame) -> Vec<(f64, f64)> {
    let pts: Vec<(f64, f64)> = row.iter().map(|p| frame.to_xy(*p)).collect();
    let seg_len = |w: &[(f64, f64)]| match w {
        [a, b] => (b.0 - a.0).hypot(b.1 - a.1),
        _ => 0.0,
    };
    let total: f64 = pts.windows(2).map(seg_len).sum();
    let gaps = (total / ROW_SPACING_M).round().max(1.0) as usize;
    let at = |dist: f64| {
        let mut walked = 0.0;
        for w in pts.windows(2) {
            let [a, b] = w else { continue };
            let len = seg_len(w);
            if len > 0.0 && dist <= walked + len {
                let t = ((dist - walked) / len).clamp(0.0, 1.0);
                return Some((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
            walked += len;
        }
        pts.last().copied()
    };
    (0..=gaps)
        .filter_map(|k| at(total * k as f64 / gaps as f64))
        .collect()
}

/// Keeps at most `max` trees, evenly through the list.
fn thin(mut trees: Vec<TreeTuple>, max: usize) -> Vec<TreeTuple> {
    if trees.len() > max {
        let stride = trees.len() as f64 / max as f64;
        trees = (0..max)
            .filter_map(|i| trees.get((i as f64 * stride).floor() as usize).copied())
            .collect();
    }
    trees
}

/// Drops trees standing on ground mapped as open. Generalised land cover cannot tell a ball
/// field or a lawn from the canopy around it; the map can.
pub(crate) fn clear_open_ground(trees: &mut Vec<TreeTuple>, evidence: &TreeEvidence) {
    let open_ground = BoundedPolygons::new(evidence.open_ground.iter());
    trees.retain(|&[lon, lat, ..]| !open_ground.contain(LonLat { lon, lat }));
}

/// Places trees from `evidence`. `occupied` are trees already placed from other evidence:
/// scattered trees keep their class spacing from them, mapped trees stand regardless.
pub(crate) fn place_trees(
    evidence: &TreeEvidence,
    occupied: &[TreeTuple],
    site: &Site<'_>,
) -> Placed {
    let frame = LocalFrame::new(site.bbox.center());
    let mut placer = Placer {
        site,
        frame,
        taken: SpacingIndex::default(),
    };
    for &[lon, lat, ..] in occupied {
        placer.taken.insert(frame.to_xy(LonLat { lon, lat }));
    }
    let waters = BoundedPolygons::new(site.waters.iter().map(|w| &w.polygon));
    let open_ground = BoundedPolygons::new(evidence.open_ground.iter());
    let mapped = thin(placer.place_mapped(evidence), MAX_MAPPED_TREES);
    let mut woods = Vec::new();
    let mut green_spaces = Vec::new();
    for class in StandClass::DENSEST_FIRST {
        let placed = placer.place_stands(class, evidence, &waters, &open_ground);
        if class == StandClass::Wood {
            woods = placed;
        } else {
            green_spaces.extend(placed);
        }
    }
    let woods = thin(woods, MAX_STAND_TREES);
    let green_spaces = thin(green_spaces, MAX_STAND_TREES.saturating_sub(woods.len()));
    Placed {
        mapped,
        woods,
        green_spaces,
    }
}
