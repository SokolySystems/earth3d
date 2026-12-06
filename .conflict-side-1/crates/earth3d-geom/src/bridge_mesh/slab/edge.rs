//! What stands along the outer boundary of a slab deck: fascia, parapet and approach fill.
//! Nothing here is emitted inside the footprint, so no rail can stand between two carried ways.

use earth3d_core::MeshSurfaceKind;
use glam::{Vec2, Vec3};

use super::ends::{OpenEnd, open_ends};
use super::{Layout, SLAB_DROP_M, world};
use crate::bridge_mesh::generic::EMBANKMENT_MAX_M;
use crate::bridge_mesh::shape::{push_quad, push_rail};
use crate::mesh::BuildingMesh;

const PARAPET_W_M: f32 = 0.35;
/// Parapet top above the deck surface the carried ribbons ride on.
const PARAPET_H_M: f32 = 0.95;
/// Longest boundary stretch between two height samples.
const EDGE_STEP_M: f32 = 4.0;
/// Resolution at which a parapet run is ended where it meets a mouth or a joint.
const PARAPET_CUT_M: f32 = 0.5;
/// Cosine of the widest angle between a railed boundary stretch and the way beside it.
const RAIL_ALONG_COS: f32 = 0.766;
/// Shortest rail worth standing.
const MIN_RAIL_M: f32 = 1.5;
/// Run ends this close continue one rail; covers the offset the inset leaves at a corner.
const RAIL_JOIN_M: f32 = 0.5;
/// A boundary this close to a neighbouring structure's deck is a joint, not an open edge.
const JOINT_REACH_M: f32 = 0.6;
/// Approach fill reaches this far into the terrain so no gap shows on a slope.
const FILL_EMBED_M: f32 = 0.6;

/// A boundary stretch with the slab top and terrain at both ends; the slab lies to its left.
pub(super) struct Edge {
    pub a: Vec2,
    pub b: Vec2,
    top: (f32, f32),
    ground: (f32, f32),
}

impl Edge {
    fn outward(&self) -> Vec2 {
        let d = (self.b - self.a).normalize_or_zero();
        Vec2::new(d.y, -d.x)
    }
}

fn distance_to_ring(ring: &[Vec2], p: Vec2) -> f32 {
    let mut best = f32::INFINITY;
    for (i, a) in ring.iter().enumerate() {
        let b = ring.get((i + 1) % ring.len()).unwrap_or(a);
        let d = *b - *a;
        let len2 = d.length_squared();
        let t = if len2 > 0.0 {
            ((p - *a).dot(d) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        best = best.min((*a + d * t).distance(p));
    }
    best
}

/// Boundary stretches of every ring, cut so none is longer than [`EDGE_STEP_M`].
pub(super) fn boundary(layout: &Layout) -> Vec<Edge> {
    let surface = layout.surface();
    let sample = |p: Vec2| (surface.deck_at(p) - SLAB_DROP_M, surface.ground_at(p));
    let mut edges = Vec::new();
    for ring in layout.shapes.iter().flatten() {
        for (i, a) in ring.iter().enumerate() {
            let b = ring.get((i + 1) % ring.len()).unwrap_or(a);
            let (a, b) = (
                Vec2::new(a[0] as f32, a[1] as f32),
                Vec2::new(b[0] as f32, b[1] as f32),
            );
            let pieces = (a.distance(b) / EDGE_STEP_M).ceil().max(1.0) as usize;
            for k in 0..pieces {
                let (p, q) = (
                    a.lerp(b, (k as f32) / (pieces as f32)),
                    a.lerp(b, ((k + 1) as f32) / (pieces as f32)),
                );
                let (sp, sq) = (sample(p), sample(q));
                edges.push(Edge {
                    a: p,
                    b: q,
                    top: (sp.0, sq.0),
                    ground: (sp.1, sq.1),
                });
            }
        }
    }
    edges
}

/// Whether traffic or a neighbouring deck passes through the boundary at `p`, so no parapet
/// stands there.
fn is_open(layout: &Layout, staggered: &[OpenEnd], p: Vec2) -> bool {
    layout.mouths.iter().any(|(c, r)| c.distance(p) <= *r)
        || staggered.iter().any(|end| end.contains(p))
        || layout
            .abutting
            .iter()
            .any(|ring| distance_to_ring(ring, p) <= JOINT_REACH_M)
}

/// Centre lines of the parapet runs: every boundary stretch facing a drop, set in from the
/// edge by half the parapet width. Stretches are cut finely so a run ends at the mouth it
/// meets rather than a sample short of it.
pub(super) fn parapet_runs(layout: &Layout, edges: &[Edge]) -> Vec<(Vec2, Vec2)> {
    let surface = layout.surface();
    let staggered = open_ends(&layout.lines);
    let mut runs = Vec::new();
    for edge in edges {
        // An edge across the direction of travel is where the deck ends or steps back, and
        // traffic or the bank lies beyond it: it gets a fascia, never a rail.
        let along = (edge.b - edge.a).normalize_or_zero();
        let travel = surface.travel_at(edge.a.lerp(edge.b, 0.5));
        if travel.is_some_and(|t| t.dot(along).abs() < RAIL_ALONG_COS) {
            continue;
        }
        let inset = edge.outward() * (PARAPET_W_M * 0.5);
        let (a, b) = (edge.a - inset, edge.b - inset);
        let pieces = (a.distance(b) / PARAPET_CUT_M).ceil().max(1.0) as usize;
        let at = |k: usize| a.lerp(b, (k as f32) / (pieces as f32));
        let mut start: Option<usize> = None;
        for k in 0..=pieces {
            let closed = k < pieces
                && !is_open(
                    layout,
                    &staggered,
                    edge.a.lerp(edge.b, (k as f32 + 0.5) / (pieces as f32)),
                );
            match (start, closed) {
                (None, true) => start = Some(k),
                (Some(s), false) => {
                    runs.push((at(s), at(k)));
                    start = None;
                }
                _ => {}
            }
        }
    }
    without_stubs(runs)
}

/// Drops rails shorter than [`MIN_RAIL_M`] end to end: the sliver of boundary left between two
/// mouths would stand as a post in the way of the traffic leaving the deck.
fn without_stubs(runs: Vec<(Vec2, Vec2)>) -> Vec<(Vec2, Vec2)> {
    // Each run is labelled with the index of the first run of its rail.
    let mut rail: Vec<usize> = Vec::with_capacity(runs.len());
    for (i, run) in runs.iter().enumerate() {
        let prev = i
            .checked_sub(1)
            .and_then(|k| runs.get(k).zip(rail.get(k).copied()));
        rail.push(match prev {
            Some((before, id)) if before.1.distance(run.0) <= RAIL_JOIN_M => id,
            _ => i,
        });
    }
    // A ring's walk can start mid-rail, so the last stretch of a rail meets the first.
    for (i, run) in runs.iter().enumerate() {
        let Some(id) = rail.get(i).copied() else {
            continue;
        };
        let head = runs.iter().enumerate().position(|(j, other)| {
            rail.get(j) == Some(&j) && j != id && run.1.distance(other.0) <= RAIL_JOIN_M
        });
        if let Some(j) = head {
            rail.iter_mut().filter(|r| **r == j).for_each(|r| *r = id);
        }
    }
    let length = |id: usize| -> f32 {
        runs.iter()
            .zip(&rail)
            .filter(|(_, r)| **r == id)
            .map(|(run, _)| run.0.distance(run.1))
            .sum()
    };
    runs.iter()
        .zip(&rail)
        .filter(|(_, id)| length(**id) >= MIN_RAIL_M)
        .map(|(run, _)| *run)
        .collect()
}

fn push_facing(mesh: &mut BuildingMesh, mut q: [Vec3; 4], facing: Vec3, rgba: [u8; 4], fid: u32) {
    if (q[1] - q[0]).cross(q[2] - q[0]).dot(facing) < 0.0 {
        q.reverse();
    }
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    push_quad(mesh, q, uv, rgba, MeshSurfaceKind::Wall, fid);
}

/// Fascia down the slab's side, parapet on every stretch that faces a drop, and a fill wall
/// where the soffit stands low enough over the terrain to be an abutment.
pub(super) fn append_edges(layout: &Layout, trim: [u8; 4], fid: u32, mesh: &mut BuildingMesh) {
    let edges = boundary(layout);
    for edge in &edges {
        let out2 = edge.outward();
        let out = Vec3::new(out2.x, 0.0, -out2.y);
        let at = |p: Vec2, y: f32| world(p, y);
        let (ta, tb) = edge.top;
        let (ba, bb) = (ta - layout.thick, tb - layout.thick);
        let fascia = [
            at(edge.a, ta),
            at(edge.b, tb),
            at(edge.b, bb),
            at(edge.a, ba),
        ];
        push_facing(mesh, fascia, out, trim, fid);
        let (ga, gb) = edge.ground;
        let (gap_a, gap_b) = (ba - ga, bb - gb);
        let exposed = gap_a > 0.1 || gap_b > 0.1;
        if exposed && gap_a <= EMBANKMENT_MAX_M && gap_b <= EMBANKMENT_MAX_M {
            let fill = [
                at(edge.a, ba),
                at(edge.b, bb),
                at(edge.b, gb - FILL_EMBED_M),
                at(edge.a, ga - FILL_EMBED_M),
            ];
            push_facing(mesh, fill, out, trim, fid);
        }
    }
    let surface = layout.surface();
    let height = PARAPET_H_M + SLAB_DROP_M;
    for (a, b) in parapet_runs(layout, &edges) {
        let rail = |p: Vec2| world(p, surface.deck_at(p) - SLAB_DROP_M + height * 0.5);
        push_rail(
            mesh,
            (rail(a), rail(b)),
            (PARAPET_W_M, height),
            0.0,
            trim,
            fid,
        );
    }
}
