//! Land-cover tree scatter knows nothing about the transport network, so park and forest
//! polygons that span a carriageway, a tunnel's open-cut approach or the ground under a deck
//! seed trees there. This pass removes them against one coarse grid of every obstacle, so the
//! cost is one map lookup plus a short candidate scan per tree.

use std::collections::BTreeMap;

use earth3d_core::{BridgeSpec, BuildingRecord, LonLat, RoadClass, RoadSegment, TunnelPortalSpec};

const M_PER_DEG_LAT: f64 = 110_574.0;
const M_PER_DEG_LON_EQ: f64 = 111_320.0;
/// Crown radius kept clear of a kerb, a wing wall or a deck edge.
pub const TREE_CROWN_MARGIN_M: f64 = 1.5;
/// Street trees stand at the kerb with crowns over the gutter, so only the trunk is kept off
/// the carriageway.
pub const TREE_KERB_MARGIN_M: f64 = 0.5;
/// Headwall overhang past the portal threshold on the tunnel side.
const PORTAL_FACE_MARGIN_M: f64 = 1.0;
const CELL_M: f64 = 32.0;

type Xy = (f64, f64);
type Cell = (i64, i64);

/// Why a tree was removed; earlier variants win when several apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TreeBlock {
    /// Within a vehicle or rail ribbon's half-width plus kerb margin of its centreline.
    OnRoad,
    /// Inside a tunnel portal's open-cut approach corridor.
    OnApproach,
    /// Beneath a modelled bridge deck.
    UnderDeck,
    /// Inside a building footprint (outside its courtyards).
    InFootprint,
}

/// Obstacles trees must not stand on.
#[derive(Clone, Copy, Default)]
pub struct TreeObstacles<'a> {
    /// Ground road / rail ribbons as emitted (bridge pieces left at grade included);
    /// pedestrian ribbons are ignored.
    pub roads: &'a [RoadSegment],
    /// Tunnel portals whose approaches are open cuts.
    pub tunnels: &'a [TunnelPortalSpec],
    /// Modelled bridge decks.
    pub bridges: &'a [BridgeSpec],
    /// Building footprints.
    pub buildings: &'a [BuildingRecord],
}

/// Trees removed per reason.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeClearanceReport {
    /// Trees on a carriageway.
    pub on_road: usize,
    /// Trees on a tunnel approach.
    pub on_approach: usize,
    /// Trees under a bridge deck.
    pub under_deck: usize,
    /// Trees inside a footprint.
    pub in_footprint: usize,
}

enum Shape {
    Edge {
        a: Xy,
        b: Xy,
        reach: f64,
    },
    Corridor {
        origin: Xy,
        fwd: Xy,
        half_w: f64,
        len: f64,
    },
    Footprint {
        exterior: Vec<Xy>,
        holes: Vec<Vec<Xy>>,
    },
}

struct Projector {
    origin: LonLat,
    m_per_deg_lon: f64,
}

impl Projector {
    fn xy(&self, p: LonLat) -> Xy {
        (
            (p.lon - self.origin.lon) * self.m_per_deg_lon,
            (p.lat - self.origin.lat) * M_PER_DEG_LAT,
        )
    }
}

fn cell_of(p: Xy) -> Cell {
    ((p.0 / CELL_M).floor() as i64, (p.1 / CELL_M).floor() as i64)
}

/// Spatial index of every obstacle shape, keyed by the grid cells its padded bounds cover.
struct ObstacleGrid {
    proj: Projector,
    shapes: Vec<(TreeBlock, Shape)>,
    cells: BTreeMap<Cell, Vec<usize>>,
}

impl ObstacleGrid {
    fn insert(&mut self, block: TreeBlock, shape: Shape, pts: &[Xy], pad: f64) {
        let Some(&first) = pts.first() else { return };
        let (mut lo, mut hi) = (first, first);
        for p in pts {
            lo = (lo.0.min(p.0), lo.1.min(p.1));
            hi = (hi.0.max(p.0), hi.1.max(p.1));
        }
        let c0 = cell_of((lo.0 - pad, lo.1 - pad));
        let c1 = cell_of((hi.0 + pad, hi.1 + pad));
        let id = self.shapes.len();
        self.shapes.push((block, shape));
        for cx in c0.0..=c1.0 {
            for cy in c0.1..=c1.1 {
                self.cells.entry((cx, cy)).or_default().push(id);
            }
        }
    }

    fn add_polyline(&mut self, block: TreeBlock, line: &[LonLat], reach: impl Fn(usize) -> f64) {
        let pts: Vec<Xy> = line.iter().map(|p| self.proj.xy(*p)).collect();
        for (i, w) in pts.windows(2).enumerate() {
            let [a, b] = w else { continue };
            let r = reach(i).max(reach(i.wrapping_add(1)));
            self.insert(
                block,
                Shape::Edge {
                    a: *a,
                    b: *b,
                    reach: r,
                },
                &[*a, *b],
                r,
            );
        }
    }

    fn add_corridor(&mut self, t: &TunnelPortalSpec) {
        let half_w = f64::from(t.width_m) * 0.5 + TREE_CROWN_MARGIN_M;
        for leg in t.approach_legs() {
            let rad = f64::from(leg.heading_deg).to_radians();
            let origin = self.proj.xy(leg.inner);
            let fwd = (rad.sin(), rad.cos());
            let len = f64::from(leg.len_m);
            let ends = [
                (origin.0 - fwd.0 * len, origin.1 - fwd.1 * len),
                (
                    origin.0 + fwd.0 * PORTAL_FACE_MARGIN_M,
                    origin.1 + fwd.1 * PORTAL_FACE_MARGIN_M,
                ),
            ];
            let shape = Shape::Corridor {
                origin,
                fwd,
                half_w,
                len,
            };
            self.insert(TreeBlock::OnApproach, shape, &ends, half_w);
        }
    }

    fn add_footprint(&mut self, b: &BuildingRecord) {
        let exterior: Vec<Xy> = b
            .footprint
            .exterior
            .iter()
            .map(|p| self.proj.xy(*p))
            .collect();
        let holes = b
            .footprint
            .interiors
            .iter()
            .map(|r| r.iter().map(|p| self.proj.xy(*p)).collect())
            .collect();
        let bounds = exterior.clone();
        self.insert(
            TreeBlock::InFootprint,
            Shape::Footprint { exterior, holes },
            &bounds,
            0.0,
        );
    }

    fn build(origin: LonLat, obstacles: &TreeObstacles<'_>) -> Self {
        let proj = Projector {
            origin,
            m_per_deg_lon: M_PER_DEG_LON_EQ * origin.lat.to_radians().cos().max(0.05),
        };
        let mut grid = Self {
            proj,
            shapes: Vec::new(),
            cells: BTreeMap::new(),
        };
        // Park canopy legitimately overhangs footpaths and cycle tracks.
        for road in obstacles
            .roads
            .iter()
            .filter(|r| r.class != RoadClass::Pedestrian)
        {
            let reach = |i: usize| f64::from(road.half_width_at(i)) + TREE_KERB_MARGIN_M;
            grid.add_polyline(TreeBlock::OnRoad, &road.points, reach);
        }
        for t in obstacles.tunnels {
            grid.add_corridor(t);
        }
        for b in obstacles.bridges {
            let reach = f64::from(b.deck_width_m) * 0.5 + TREE_CROWN_MARGIN_M;
            grid.add_polyline(TreeBlock::UnderDeck, &b.centerline, |_| reach);
        }
        for b in obstacles.buildings {
            grid.add_footprint(b);
        }
        grid
    }

    fn blocked(&self, p: LonLat) -> Option<TreeBlock> {
        let xy = self.proj.xy(p);
        self.cells
            .get(&cell_of(xy))?
            .iter()
            .filter_map(|&id| self.shapes.get(id))
            .filter(|(_, shape)| shape_contains(shape, xy))
            .map(|(block, _)| *block)
            .min()
    }
}

fn seg_dist2(p: Xy, a: Xy, b: Xy) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (qx, qy) = (a.0 + dx * t - p.0, a.1 + dy * t - p.1);
    qx * qx + qy * qy
}

fn ring_contains(ring: &[Xy], p: Xy) -> bool {
    let Some(&last) = ring.last() else {
        return false;
    };
    let mut hit = false;
    let mut prev = last;
    for &cur in ring {
        if (cur.1 > p.1) != (prev.1 > p.1)
            && p.0 < (prev.0 - cur.0) * (p.1 - cur.1) / (prev.1 - cur.1) + cur.0
        {
            hit = !hit;
        }
        prev = cur;
    }
    hit
}

fn shape_contains(shape: &Shape, p: Xy) -> bool {
    match shape {
        Shape::Edge { a, b, reach } => seg_dist2(p, *a, *b) <= reach * reach,
        Shape::Corridor {
            origin,
            fwd,
            half_w,
            len,
        } => {
            let (x, y) = (p.0 - origin.0, p.1 - origin.1);
            let along = x * fwd.0 + y * fwd.1;
            let lateral = x * fwd.1 - y * fwd.0;
            along >= -len && along <= PORTAL_FACE_MARGIN_M && lateral.abs() <= *half_w
        }
        Shape::Footprint { exterior, holes } => {
            ring_contains(exterior, p) && !holes.iter().any(|h| ring_contains(h, p))
        }
    }
}

impl crate::ExclusionPolygon {
    /// Remove trees whose crowns reach a runway strip or custom exclusion.
    /// The extra margin absorbs point and radius quantization at street zooms.
    pub fn clear_tree_crowns(&self, trees: &mut Vec<[f64; 5]>) {
        let origin = self.bbox.center();
        let proj = Projector {
            origin,
            m_per_deg_lon: M_PER_DEG_LON_EQ * origin.lat.to_radians().cos().abs(),
        };
        let ring: Vec<_> = self.exterior.iter().map(|&p| proj.xy(p)).collect();
        let half = proj.xy(LonLat {
            lon: self.bbox.max_lon,
            lat: self.bbox.max_lat,
        });
        trees.retain(|&[lon, lat, _, radius, _]| {
            let p = proj.xy(LonLat { lon, lat });
            let reach = radius.max(0.) + TREE_CROWN_MARGIN_M;
            if p.0.abs() > half.0 + reach || p.1.abs() > half.1 + reach {
                return true;
            }
            !ring_contains(&ring, p)
                && !ring
                    .iter()
                    .zip(ring.iter().cycle().skip(1))
                    .any(|(&a, &b)| seg_dist2(p, a, b) <= reach * reach)
        });
    }
}

/// Removes `[lon, lat, ..]` tree tuples standing on any obstacle; returns counts per reason.
pub fn clear_trees_off_infrastructure(
    trees: &mut Vec<[f64; 5]>,
    obstacles: &TreeObstacles<'_>,
) -> TreeClearanceReport {
    let mut report = TreeClearanceReport::default();
    let Some(first) = trees.first() else {
        return report;
    };
    let grid = ObstacleGrid::build(
        LonLat {
            lon: first[0],
            lat: first[1],
        },
        obstacles,
    );
    trees.retain(|t| {
        let counter = match grid.blocked(LonLat {
            lon: t[0],
            lat: t[1],
        }) {
            None => return true,
            Some(TreeBlock::OnRoad) => &mut report.on_road,
            Some(TreeBlock::OnApproach) => &mut report.on_approach,
            Some(TreeBlock::UnderDeck) => &mut report.under_deck,
            Some(TreeBlock::InFootprint) => &mut report.in_footprint,
        };
        *counter = counter.wrapping_add(1);
        false
    });
    report
}

#[cfg(test)]
mod tests;
