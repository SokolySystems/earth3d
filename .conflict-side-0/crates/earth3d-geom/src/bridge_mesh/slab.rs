//! Slab decks: one structure per crossing, shaped by the road ribbons it carries. The top is a
//! single surface held below every carried ribbon, and only the outer boundary of the footprint
//! gets a fascia, a parapet and approach fill.

mod edge;
mod ends;
mod footprint;
mod piers;
mod surface;

#[cfg(test)]
mod tests;

use earth3d_core::{BridgeSpec, DeckSlab, LonLat, MeshSurfaceKind, geodetic_to_enu};
use glam::{Vec2, Vec3};

use self::footprint::{Ring, Shape, between_strips, strip_ring, triangulate};
use self::surface::{Line, Surface};
use super::BRIDGE_STRUCT_ALPHA;
use super::shape::shade;
use crate::mesh::BuildingMesh;
use crate::road_mesh::EDGE_MARGIN_M;

/// The slab top lies this far under the deck surface its ribbons are seated on. Ribbons ride a
/// lift above that surface, so slab and paint are separated by more than the lift between two
/// stacked ribbons and the slab can never show through a lane.
pub(crate) const SLAB_DROP_M: f32 = 0.1;
/// Girder depth of a deck too narrow for a carriageway.
const FOOTBRIDGE_THICK_M: f32 = 0.5;
const FOOTBRIDGE_MAX_HALF_M: f32 = 2.5;

/// A slab deck in tile metres: plan `(east, north)`, heights relative to the tile origin.
struct Layout {
    pub lines: Vec<Line>,
    pub shapes: Vec<Shape>,
    pub mouths: Vec<(Vec2, f32)>,
    pub abutting: Vec<Vec<Vec2>>,
    /// Slab depth from its top to the soffit.
    pub thick: f32,
    pub origin_alt: f32,
    strips: Vec<Ring>,
}

impl Layout {
    fn surface(&self) -> Surface<'_> {
        Surface { lines: &self.lines }
    }
}

/// Tile position of plan point `p` at height `y`.
fn world(p: Vec2, y: f32) -> Vec3 {
    Vec3::new(p.x, y, -p.y)
}

fn plan(p: LonLat, origin: (f64, f64, f64)) -> Vec2 {
    let enu = geodetic_to_enu(p.lon, p.lat, origin.2, origin);
    Vec2::new(enu[0] as f32, enu[1] as f32)
}

fn layout(slab: &DeckSlab, origin: (f64, f64, f64)) -> Option<Layout> {
    let origin_alt = origin.2 as f32;
    let lines: Vec<Line> = slab
        .lines
        .iter()
        .filter(|l| l.points.len() >= 2)
        .map(|l| {
            Line::new(
                l.points.iter().map(|p| plan(*p, origin)).collect(),
                l.surface_m.iter().map(|h| h - origin_alt).collect(),
                l.ground_m.iter().map(|g| g - origin_alt).collect(),
                l.half_width_m + EDGE_MARGIN_M,
            )
        })
        .collect();
    let longest = lines.iter().map(Line::length).fold(0.0, f32::max);
    let widest = lines.iter().map(|l| l.half).fold(0.0, f32::max);
    let strips: Vec<Ring> = lines.iter().map(strip_ring).collect();
    let abutting: Vec<Vec<Vec2>> = slab
        .abutting
        .iter()
        .map(|ring| ring.iter().map(|p| plan(*p, origin)).collect())
        .collect();
    let cut: Vec<Ring> = abutting
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|p| [f64::from(p.x), f64::from(p.y)])
                .collect()
        })
        .collect();
    let shapes = footprint::footprint(&strips, &cut);
    if shapes.is_empty() {
        return None;
    }
    let min_thick = if widest <= FOOTBRIDGE_MAX_HALF_M {
        FOOTBRIDGE_THICK_M
    } else {
        1.3
    };
    Some(Layout {
        lines,
        shapes,
        mouths: slab
            .mouths
            .iter()
            .map(|m| (plan(m.at, origin), m.radius_m))
            .collect(),
        abutting,
        thick: (0.9 + longest * 0.0035).clamp(min_thick, 2.6),
        origin_alt,
        strips,
    })
}

struct Paint {
    rgba: [u8; 4],
    kind: MeshSurfaceKind,
    fid: u32,
}

/// Appends `triangles` over `points`, wound to face up or down.
fn push_flat(
    mesh: &mut BuildingMesh,
    points: &[Vec3],
    triangles: &[usize],
    up: bool,
    paint: &Paint,
) {
    let Ok(base) = u32::try_from(mesh.positions.len()) else {
        return;
    };
    let normal = if up {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, -1.0, 0.0]
    };
    for p in points {
        mesh.positions.push([p.x, p.y, p.z]);
        mesh.normals.push(normal);
        mesh.colors.push(paint.rgba);
        mesh.uvs.push([p.x, p.z]);
        mesh.feature_ids.push(paint.fid);
    }
    for [a, b, c] in triangles.as_chunks::<3>().0 {
        let (Some(pa), Some(pb), Some(pc)) = (points.get(*a), points.get(*b), points.get(*c))
        else {
            continue;
        };
        let faces_up = (*pb - *pa).cross(*pc - *pa).y > 0.0;
        let order = if faces_up == up { [a, b, c] } else { [a, c, b] };
        let Ok(ids) = order
            .into_iter()
            .map(|k| u32::try_from(*k).map(|k| base + k))
            .collect::<Result<Vec<u32>, _>>()
        else {
            continue;
        };
        mesh.indices.extend_from_slice(&ids);
        mesh.surface_kinds.push(paint.kind);
    }
}

/// Slab top under each carried way, cut at the way's own vertices so it follows the ribbon
/// above it exactly, and lowered to the lowest way wherever two strips overlap.
fn append_strip_tops(layout: &Layout, paint: &Paint, mesh: &mut BuildingMesh) {
    let surface = layout.surface();
    let inside = |p: Vec2| {
        layout.abutting.iter().any(|ring| {
            let mut odd = false;
            for (i, a) in ring.iter().enumerate() {
                let b = ring.get((i + 1) % ring.len()).unwrap_or(a);
                if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x)
                {
                    odd = !odd;
                }
            }
            odd
        })
    };
    for line in &layout.lines {
        let rows: Vec<(Vec3, Vec3, Vec2)> = (0..line.pts.len())
            .filter_map(|i| {
                let (left, right) = line.edges(i)?;
                let centre = *line.pts.get(i)?;
                let deck = [left, centre, right]
                    .into_iter()
                    .map(|p| surface.deck_at(p))
                    .fold(*line.surface.get(i)?, f32::min);
                let y = deck - SLAB_DROP_M;
                Some((world(left, y), world(right, y), centre))
            })
            .collect();
        for pair in rows.windows(2) {
            let [a, b] = pair else { continue };
            if inside(a.2.lerp(b.2, 0.5)) {
                continue;
            }
            push_flat(
                mesh,
                &[a.0, a.1, b.1, b.0],
                &[0, 1, 2, 0, 2, 3],
                true,
                paint,
            );
        }
    }
}

/// Emits the slab deck of `br`: top, soffit, boundary and piers.
pub(super) fn append_slab_bridge(
    br: &BridgeSpec,
    slab: &DeckSlab,
    origin: (f64, f64, f64),
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let Some(layout) = layout(slab, origin) else {
        return;
    };
    let rgb = br.structure_rgb();
    let trim = [rgb[0], rgb[1], rgb[2], BRIDGE_STRUCT_ALPHA];
    let surface = layout.surface();
    let top = Paint {
        rgba: shade(trim, -22),
        kind: MeshSurfaceKind::Roof,
        fid,
    };
    append_strip_tops(&layout, &top, mesh);
    for shape in between_strips(&layout.shapes, &layout.strips) {
        let (points, triangles) = triangulate(&shape);
        let lifted: Vec<Vec3> = points
            .iter()
            .map(|p| world(*p, surface.deck_at(*p) - SLAB_DROP_M))
            .collect();
        push_flat(mesh, &lifted, &triangles, true, &top);
    }
    let soffit = Paint {
        rgba: shade(trim, 22),
        kind: MeshSurfaceKind::Wall,
        fid,
    };
    for shape in &layout.shapes {
        let (points, triangles) = triangulate(shape);
        let lowered: Vec<Vec3> = points
            .iter()
            .map(|p| world(*p, surface.deck_at(*p) - SLAB_DROP_M - layout.thick))
            .collect();
        push_flat(mesh, &lowered, &triangles, false, &soffit);
    }
    edge::append_edges(&layout, trim, fid, mesh);
    piers::append_piers(&layout, trim, fid, mesh);
}
