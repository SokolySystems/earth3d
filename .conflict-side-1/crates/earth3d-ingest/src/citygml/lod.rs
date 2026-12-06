//! Buildings that carry several levels of detail side by side (`lod0RoofEdge`, `lod1Solid`
//! and LoD2 boundary surfaces in one `bldg:Building`, as Project PLATEAU publishes them).
//!
//! Triangulating every polygon of such a building would stack the block model on the roof
//! model, so each polygon is routed by the `lodN…` property that encloses it: LoD0 gives the
//! footprint, LoD2 the mesh, and LoD1 the mesh only when the building has no LoD2.

use earth3d_core::{FootprintPolygon, Lod2Mesh, LonLat, MeshSurfaceKind};
use quick_xml::events::BytesStart;

use super::state::{ParseState, RecordParts, begin_part, in_building};
use super::triangulate::triangulate_polygon;

/// Storey counts above this are "unknown" sentinels (PLATEAU writes 9999), not buildings.
const MAX_STOREYS: u16 = 200;
/// Vertical spread under which a LoD1 face counts as horizontal.
const FLAT_EPS_M: f64 = 0.01;
/// Lowest building a record may describe; guards degenerate solids.
const MIN_HEIGHT_M: f64 = 2.0;

#[derive(Default)]
pub(super) struct LodState {
    level: Option<u8>,
    footprint: Option<FootprintPolygon>,
    lod1_vertices: Vec<[f64; 3]>,
    lod1_triangles: Vec<[u32; 3]>,
    lod1_kinds: Vec<MeshSurfaceKind>,
    lod1_z: Option<(f64, f64)>,
    pub(super) in_storeys: bool,
    storeys: Option<u16>,
}

/// Level of detail named by a geometry property such as `lod2MultiSurface`.
fn lod_level(name: &str) -> Option<u8> {
    let digit = name.strip_prefix("lod")?.chars().next()?.to_digit(10)?;
    u8::try_from(digit).ok()
}

/// Handles the elements only multi-LoD files need; `false` leaves `name` to the shared reader.
pub(super) fn handle_start(
    name: &str,
    e: &BytesStart<'_>,
    state: &mut ParseState,
    seq: &mut usize,
) -> bool {
    if let Some(level) = lod_level(name) {
        state.lod.level = Some(level);
        return true;
    }
    match name {
        "BuildingPart" => begin_part(e, state, seq),
        // Surface kinds stay set until the next boundary surface, so the kinds this reader has
        // no class for must be named or they would inherit the previous roof or ground.
        "BuildingInstallation" | "ClosureSurface" | "OuterCeilingSurface" if in_building(state) => {
            state.current_kind = MeshSurfaceKind::Wall;
        }
        "OuterFloorSurface" if in_building(state) => state.current_kind = MeshSurfaceKind::Roof,
        "storeysAboveGround" if in_building(state) => {
            state.lod.in_storeys = true;
            state.text_buf.clear();
        }
        _ => return false,
    }
    true
}

/// Counterpart of [`handle_start`] for closing tags.
pub(super) fn handle_end(name: &str, state: &mut ParseState) -> bool {
    if lod_level(name).is_some() {
        state.lod.level = None;
        return true;
    }
    match name {
        "RoofSurface" | "GroundSurface" | "OuterFloorSurface" => {
            state.current_kind = MeshSurfaceKind::Wall;
        }
        "storeysAboveGround" if state.lod.in_storeys => {
            state.lod.in_storeys = false;
            state.lod.storeys = state
                .text_buf
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|n| (1..=MAX_STOREYS).contains(n));
            state.text_buf.clear();
        }
        _ => return false,
    }
    true
}

/// Files the polygon that just closed under the level of detail enclosing it.
pub(super) fn close_polygon(state: &mut ParseState) {
    let Some(ext) = state.poly_ext.take() else {
        return;
    };
    match state.lod.level {
        Some(0) => offer_footprint(&mut state.lod, &ext, &state.poly_holes),
        Some(1) => {
            let (lo, hi) = z_range(&ext);
            let (min, max) = state.lod.lod1_z.unwrap_or((lo, hi));
            state.lod.lod1_z = Some((min.min(lo), max.max(hi)));
            let lod = &mut state.lod;
            triangulate_polygon(
                &ext,
                &state.poly_holes,
                MeshSurfaceKind::Wall,
                &mut lod.lod1_vertices,
                &mut lod.lod1_triangles,
                &mut lod.lod1_kinds,
            );
        }
        Some(2) => {
            let (lo, hi) = z_range(&ext);
            state.min_z = state.min_z.min(lo);
            state.max_z = state.max_z.max(hi);
            if state.current_kind == MeshSurfaceKind::Ground && state.ground_ring.is_none() {
                state.ground_ring = Some(lon_lat_ring(&ext));
            }
            triangulate_polygon(
                &ext,
                &state.poly_holes,
                state.current_kind,
                &mut state.vertices,
                &mut state.triangles,
                &mut state.kinds,
            );
        }
        _ => {}
    }
}

/// Keeps the largest LoD0 outline, since a building may list several disjoint ones and the
/// footprint decides which extruded footprints of other sources it replaces.
fn offer_footprint(lod: &mut LodState, ext: &[[f64; 3]], holes: &[Vec<[f64; 3]>]) {
    let candidate = FootprintPolygon {
        exterior: lon_lat_ring(ext),
        interiors: holes.iter().map(|h| lon_lat_ring(h)).collect(),
    };
    let larger = lod
        .footprint
        .as_ref()
        .is_none_or(|kept| candidate.area_m2() > kept.area_m2());
    if larger {
        lod.footprint = Some(candidate);
    }
}

fn lon_lat_ring(ring: &[[f64; 3]]) -> Vec<LonLat> {
    ring.iter()
        .map(|p| LonLat {
            lon: p[0],
            lat: p[1],
        })
        .collect()
}

fn z_range(ring: &[[f64; 3]]) -> (f64, f64) {
    ring.iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p[2]), hi.max(p[2]))
        })
}

/// Picks the most detailed geometry the building has and describes its record.
pub(super) fn finish(state: &mut ParseState, id: String) -> Option<RecordParts> {
    let lod = std::mem::take(&mut state.lod);
    let (mesh, min_z, max_z, level) = if state.triangles.is_empty() {
        let (lo, hi) = lod.lod1_z?;
        let block = block_with_surface_kinds(lod.lod1_vertices, lod.lod1_triangles, lo);
        (block, lo, hi, 1)
    } else {
        let mesh = Lod2Mesh {
            vertices: std::mem::take(&mut state.vertices),
            triangles: std::mem::take(&mut state.triangles),
            surface_kinds: std::mem::take(&mut state.kinds),
        };
        (mesh, state.min_z, state.max_z, 2)
    };
    if mesh.triangles.is_empty() {
        return None;
    }
    let footprint = lod.footprint.or_else(|| {
        state.ground_ring.take().map(|exterior| FootprintPolygon {
            exterior,
            interiors: Vec::new(),
        })
    })?;
    Some(RecordParts {
        id,
        source: format!("{}-lod{level}", state.dialect.source),
        // A whole-building match by centroid would let one small surveyed building stand in
        // for a large footprint of another source that the survey does not contain.
        is_part: true,
        footprint,
        height_m: (max_z - min_z).max(MIN_HEIGHT_M) as f32,
        ground_elev_m: min_z as f32,
        num_floors: lod.storeys,
        mesh,
    })
}

/// A LoD1 solid has no semantic surfaces; its faces are classed by attitude and height so
/// the block is shaded like any other mesh.
fn block_with_surface_kinds(
    vertices: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
    base_z: f64,
) -> Lod2Mesh {
    let surface_kinds = triangles
        .iter()
        .map(|tri| {
            let zs = tri.map(|i| {
                usize::try_from(i)
                    .ok()
                    .and_then(|i| vertices.get(i))
                    .map_or(base_z, |v| v[2])
            });
            let lo = zs.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = zs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if hi - lo > FLAT_EPS_M {
                MeshSurfaceKind::Wall
            } else if lo - base_z <= FLAT_EPS_M {
                MeshSurfaceKind::Ground
            } else {
                MeshSurfaceKind::Roof
            }
        })
        .collect();
    Lod2Mesh {
        vertices,
        triangles,
        surface_kinds,
    }
}
