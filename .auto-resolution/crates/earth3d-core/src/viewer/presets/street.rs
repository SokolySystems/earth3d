//! Street-level preset: a low oblique looking straight down a street, eye over the
//! carriageway (outside every footprint by construction), target 150–300 m further along it.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use super::clearance::Obstacles;
use super::{delta_m, look_at};
use crate::building::{BuildingRecord, LonLat};
use crate::road::densify_polyline;
use crate::viewer::{CameraPreset, StreetLine};

/// Eye and target heights above ground (metres).
const EYE_ABOVE_M: f64 = 12.0;
const TARGET_ABOVE_M: f64 = 10.0;
/// Shortest and longest straight run framed (metres).
const MIN_RUN_M: f64 = 150.0;
const MAX_RUN_M: f64 = 300.0;
/// March step along a run and how far a street may lie from the march line (metres).
const STEP_M: f64 = 10.0;
const ON_STREET_M: f64 = 5.0;
/// Candidate eyes: street vertices within this distance of the focus, nearest first.
const SEARCH_RADIUS_M: f64 = 800.0;
const MAX_CANDIDATES: usize = 600;
const CELL_M: f64 = 25.0;

type Cell = (i64, i64);

/// Street centrelines in local metres with a coarse edge grid.
struct StreetIndex {
    lines: Vec<Vec<(f64, f64)>>,
    cells: BTreeMap<Cell, Vec<(usize, usize)>>,
}

fn cell_of(p: (f64, f64)) -> Cell {
    (
        libm::floor(p.0 / CELL_M) as i64,
        libm::floor(p.1 / CELL_M) as i64,
    )
}

fn seg_dist2(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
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

impl StreetIndex {
    fn build(focus: LonLat, streets: &[&StreetLine]) -> Self {
        let lines: Vec<Vec<(f64, f64)>> = streets
            .iter()
            .map(|s| {
                densify_polyline(&s.points, STEP_M)
                    .iter()
                    .map(|p| delta_m(focus, *p))
                    .collect()
            })
            .collect();
        let mut cells: BTreeMap<Cell, Vec<(usize, usize)>> = BTreeMap::new();
        for (li, line) in lines.iter().enumerate() {
            for (ei, w) in line.windows(2).enumerate() {
                let [a, b] = w else { continue };
                let (c0, c1) = (cell_of(*a), cell_of(*b));
                for cx in c0.0.min(c1.0)..=c0.0.max(c1.0) {
                    for cy in c0.1.min(c1.1)..=c0.1.max(c1.1) {
                        cells.entry((cx, cy)).or_default().push((li, ei));
                    }
                }
            }
        }
        Self { lines, cells }
    }

    fn on_street(&self, p: (f64, f64)) -> bool {
        let c = cell_of(p);
        (c.0 - 1..=c.0 + 1).any(|cx| {
            (c.1 - 1..=c.1 + 1).any(|cy| {
                self.cells.get(&(cx, cy)).is_some_and(|edges| {
                    edges.iter().any(|&(li, ei)| {
                        let line = self.lines.get(li);
                        match (
                            line.and_then(|l| l.get(ei)),
                            line.and_then(|l| l.get(ei.wrapping_add(1))),
                        ) {
                            (Some(a), Some(b)) => seg_dist2(p, *a, *b) <= ON_STREET_M * ON_STREET_M,
                            _ => false,
                        }
                    })
                })
            })
        })
    }

    /// Straight distance (metres, capped at [`MAX_RUN_M`]) that stays on a street from `p`
    /// heading along unit `dir`.
    fn run_length(&self, p: (f64, f64), dir: (f64, f64)) -> f64 {
        let mut len = 0.0;
        while len < MAX_RUN_M {
            let next = len + STEP_M;
            if !self.on_street((p.0 + dir.0 * next, p.1 + dir.1 * next)) {
                break;
            }
            len = next;
        }
        len
    }
}

fn to_lonlat(focus: LonLat, p: (f64, f64)) -> LonLat {
    let m_lon = 111_320.0 * libm::cos(focus.lat.to_radians()).max(0.05);
    LonLat {
        lon: focus.lon + p.0 / m_lon,
        lat: focus.lat + p.1 / 110_574.0,
    }
}

/// Local-metre point or unit direction.
type Xy = (f64, f64);

/// Eye positions with their along-street direction, nearest to `focus` first.
fn candidates(index: &StreetIndex) -> Vec<(Xy, Xy)> {
    let mut out: Vec<(f64, Xy, Xy)> = Vec::new();
    for line in &index.lines {
        for w in line.windows(2) {
            let [a, b] = w else { continue };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = libm::sqrt(dx * dx + dy * dy);
            let d2 = a.0 * a.0 + a.1 * a.1;
            if len < 1e-3 || d2 > SEARCH_RADIUS_M * SEARCH_RADIUS_M {
                continue;
            }
            let dir = (dx / len, dy / len);
            out.push((d2, *a, dir));
            out.push((d2, *a, (-dir.0, -dir.1)));
        }
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out.into_iter()
        .take(MAX_CANDIDATES)
        .map(|(_, p, d)| (p, d))
        .collect()
}

/// Low oblique down the straightest street near `focus` with a clear sight line, preferring
/// major streets; `None` when no street run of at least [`MIN_RUN_M`] is visible.
pub(super) fn street_view(
    focus: LonLat,
    streets: &[StreetLine],
    buildings: &[BuildingRecord],
    ground: f64,
) -> Option<CameraPreset> {
    let obstacles = Obstacles::near(buildings, focus, SEARCH_RADIUS_M + MAX_RUN_M);
    for major in [true, false] {
        let tier: Vec<&StreetLine> = streets.iter().filter(|s| s.major == major).collect();
        if tier.is_empty() {
            continue;
        }
        let index = StreetIndex::build(focus, &tier);
        for (eye, dir) in candidates(&index) {
            let run = index.run_length(eye, dir);
            if run < MIN_RUN_M {
                continue;
            }
            let target = to_lonlat(focus, (eye.0 + dir.0 * run, eye.1 + dir.1 * run));
            let preset = look_at(
                ("street", "Street Level"),
                target,
                ground + TARGET_ABOVE_M,
                (-dir.0, -dir.1),
                run,
                ground + EYE_ABOVE_M,
            );
            if obstacles.preset_clear(&preset) {
                return Some(preset);
            }
        }
    }
    None
}
