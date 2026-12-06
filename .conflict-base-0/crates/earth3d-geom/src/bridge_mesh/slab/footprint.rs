//! Plan outline of a slab deck: the strips under its carried ways joined into one footprint,
//! with the medians and verges between neighbouring ways closed.

use glam::Vec2;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::FloatOverlay;
use i_overlay::mesh::outline::offset::OutlineOffset;
use i_overlay::mesh::style::{LineJoin, OutlineStyle};

use super::surface::Line;
use crate::road_mesh::DECK_GAP_M;

pub(super) type Ring = Vec<[f64; 2]>;
/// Outer ring followed by its holes.
pub(super) type Shape = Vec<Ring>;

/// Vertices closer than this are one vertex.
const WELD_M: f64 = 0.05;
/// Arc step of the rounded corners the closing pass grows, as a fraction of its radius.
const ROUND_STEP: f64 = 0.35;
/// Miter corners sharper than this are bevelled when the closing pass shrinks back.
const MITER_MIN_RAD: f64 = 0.35;

fn signed_area(ring: &[[f64; 2]]) -> f64 {
    let mut twice = 0.0;
    for (i, a) in ring.iter().enumerate() {
        let b = ring.get((i + 1) % ring.len()).unwrap_or(a);
        twice += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * twice
}

/// Counter-clockwise outline of the strip under `line`: left edge forward, right edge back.
pub(super) fn strip_ring(line: &Line) -> Ring {
    let edges: Vec<(Vec2, Vec2)> = (0..line.pts.len()).filter_map(|i| line.edges(i)).collect();
    let point = |p: Vec2| [f64::from(p.x), f64::from(p.y)];
    let mut ring: Ring = edges.iter().map(|(_, right)| point(*right)).collect();
    ring.extend(edges.iter().rev().map(|(left, _)| point(*left)));
    if signed_area(&ring) < 0.0 {
        ring.reverse();
    }
    ring
}

fn as_shapes(rings: &[Ring]) -> Vec<Shape> {
    rings.iter().map(|r| vec![r.clone()]).collect()
}

/// Welds the vertices the overlay leaves doubled: each pair would become a boundary stretch
/// too short to carry a fascia or a rail. Vertices along a straight edge stay, because they
/// are the stations where the slab top changes grade and the fascia has to follow it.
fn tidy(ring: &mut Ring) {
    let apart = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    ring.dedup_by(|b, a| apart(*a, *b) < WELD_M);
    while ring.len() > 3
        && ring
            .first()
            .zip(ring.last())
            .is_some_and(|(a, b)| apart(*a, *b) < WELD_M)
    {
        ring.pop();
    }
}

/// Outer rings counter-clockwise and holes clockwise, whatever order the overlay returned,
/// with redundant vertices removed and rings that collapse dropped.
fn oriented(mut shapes: Vec<Shape>) -> Vec<Shape> {
    for shape in &mut shapes {
        shape.iter_mut().for_each(tidy);
        if shape.first().is_none_or(|outer| outer.len() < 3) {
            shape.clear();
        }
        shape.retain(|ring| ring.len() >= 3);
        for (i, ring) in shape.iter_mut().enumerate() {
            if (signed_area(ring) < 0.0) != (i > 0) {
                ring.reverse();
            }
        }
    }
    shapes.retain(|s| !s.is_empty());
    shapes
}

/// Union of `strips` with every gap narrower than [`DECK_GAP_M`] closed, less the decks of the
/// structures the slab butts against.
pub(super) fn footprint(strips: &[Ring], abutting: &[Ring]) -> Vec<Shape> {
    let none: Vec<Shape> = Vec::new();
    let union = FloatOverlay::with_subj_and_clip(&as_shapes(strips), &none)
        .overlay(OverlayRule::Subject, FillRule::NonZero);
    let radius = f64::from(DECK_GAP_M) * 0.5;
    let grown = union.outline(&OutlineStyle::new(radius).line_join(LineJoin::Round(ROUND_STEP)));
    let closed =
        grown.outline(&OutlineStyle::new(-radius).line_join(LineJoin::Miter(MITER_MIN_RAD)));
    // Shrinking back may shave a corner off a strip; the strips themselves are always decked.
    let whole = FloatOverlay::with_subj_and_clip(&closed, &union)
        .overlay(OverlayRule::Union, FillRule::NonZero);
    if abutting.is_empty() {
        return oriented(whole);
    }
    oriented(
        FloatOverlay::with_subj_and_clip(&whole, &as_shapes(abutting))
            .overlay(OverlayRule::Difference, FillRule::NonZero),
    )
}

/// The parts of `shapes` not under any strip: closed medians, verges and joints.
pub(super) fn between_strips(shapes: &[Shape], strips: &[Ring]) -> Vec<Shape> {
    oriented(
        FloatOverlay::with_subj_and_clip(shapes, &as_shapes(strips))
            .overlay(OverlayRule::Difference, FillRule::NonZero),
    )
}

/// Vertices of `shape` and the triangles covering it.
pub(super) fn triangulate(shape: &[Ring]) -> (Vec<Vec2>, Vec<usize>) {
    let mut flat = Vec::new();
    let mut holes = Vec::new();
    let mut points = Vec::new();
    for (i, ring) in shape.iter().enumerate() {
        if i > 0 {
            holes.push(points.len());
        }
        for p in ring {
            flat.extend_from_slice(p);
            points.push(Vec2::new(p[0] as f32, p[1] as f32));
        }
    }
    let triangles = earcutr::earcut(&flat, &holes, 2).unwrap_or_default();
    (points, triangles)
}
