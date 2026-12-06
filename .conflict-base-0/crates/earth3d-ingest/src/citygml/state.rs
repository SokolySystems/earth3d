//! Per-building accumulation driven by the CityGML element stream.

use earth3d_core::{
    BuildingClass, BuildingRecord, Crs, FootprintPolygon, GeoBbox, Lod2Mesh, LonLat,
    MeshSurfaceKind, RoofShape, SourceTier, assign_facade_style, style::RegionArchetype,
};
use quick_xml::events::BytesStart;

use super::lod::{self, LodState};
use super::triangulate::triangulate_polygon;
use super::{Dialect, attr_value};

#[derive(Default)]
pub(super) struct ParseState {
    pub(super) dialect: Dialect,
    pub(super) lod: LodState,
    in_building: bool,
    current_id: String,
    bin_id: Option<String>,
    pub(super) current_kind: MeshSurfaceKind,
    in_polygon: bool,
    in_interior: bool,
    in_pos_list: bool,
    in_height: bool,
    in_bin_attr: bool,
    in_attr_val: bool,
    pub(super) text_buf: String,
    measured_height_m: Option<f32>,
    pub(super) poly_ext: Option<Vec<[f64; 3]>>,
    pub(super) poly_holes: Vec<Vec<[f64; 3]>>,
    pub(super) vertices: Vec<[f64; 3]>,
    pub(super) triangles: Vec<[u32; 3]>,
    pub(super) kinds: Vec<MeshSurfaceKind>,
    pub(super) ground_ring: Option<Vec<LonLat>>,
    pub(super) min_z: f64,
    pub(super) max_z: f64,
}

/// What a finished building contributes to its [`BuildingRecord`].
pub(super) struct RecordParts {
    pub(super) id: String,
    pub(super) source: String,
    /// Fused as a self-contained piece of surveyed geometry: it replaces the extruded
    /// footprints it covers by area and receives no procedural rooftop equipment.
    pub(super) is_part: bool,
    pub(super) footprint: FootprintPolygon,
    pub(super) height_m: f32,
    pub(super) ground_elev_m: f32,
    pub(super) num_floors: Option<u16>,
    pub(super) mesh: Lod2Mesh,
}

impl ParseState {
    pub(super) fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            ..Self::default()
        }
    }

    /// True while character data belongs to a value the reader keeps.
    pub(super) fn wants_text(&self) -> bool {
        self.in_pos_list || self.in_height || self.in_attr_val || self.lod.in_storeys
    }

    fn reset_building(&mut self, id: String) {
        self.in_building = true;
        self.current_id = id;
        self.bin_id = None;
        self.current_kind = MeshSurfaceKind::Wall;
        self.in_polygon = false;
        self.in_interior = false;
        self.in_bin_attr = false;
        self.in_attr_val = false;
        self.measured_height_m = None;
        self.poly_ext = None;
        self.poly_holes.clear();
        self.vertices.clear();
        self.triangles.clear();
        self.kinds.clear();
        self.ground_ring = None;
        self.min_z = f64::INFINITY;
        self.max_z = f64::NEG_INFINITY;
        self.lod = LodState::default();
    }

    fn finish_building(&mut self) -> Option<BuildingRecord> {
        self.in_building = false;
        if self.dialect.multi_lod {
            let id = self.current_id.clone();
            return lod::finish(self, id).and_then(build_record);
        }
        if self.triangles.is_empty() {
            return None;
        }
        let exterior = self.ground_ring.take()?;
        let ground_elev_m = if self.min_z.is_finite() {
            self.min_z as f32
        } else {
            0.0
        };
        let height_m = self
            .measured_height_m
            .unwrap_or_else(|| (self.max_z - self.min_z).max(2.0) as f32);
        let id = self
            .bin_id
            .take()
            .filter(|b| !b.is_empty())
            .map_or_else(|| self.current_id.clone(), |b| format!("nyc_bin_{b}"));
        build_record(RecordParts {
            id,
            source: self.dialect.source.to_string(),
            is_part: false,
            footprint: FootprintPolygon {
                exterior,
                interiors: Vec::new(),
            },
            height_m,
            ground_elev_m,
            num_floors: None,
            mesh: Lod2Mesh {
                vertices: std::mem::take(&mut self.vertices),
                triangles: std::mem::take(&mut self.triangles),
                surface_kinds: std::mem::take(&mut self.kinds),
            },
        })
    }
}

fn build_record(parts: RecordParts) -> Option<BuildingRecord> {
    let center = parts.footprint.centroid()?;
    let (facade_style_id, floor_height_m) = assign_facade_style(
        BuildingClass::Unknown,
        parts.height_m,
        parts.footprint.area_m2(),
        None,
        None,
        RegionArchetype::from_lon_lat(center.lon, center.lat),
    );
    Some(BuildingRecord {
        id: parts.id,
        parent_id: None,
        is_part: parts.is_part,
        has_parts: false,
        tier: SourceTier::Tier1MunicipalLod2,
        source: parts.source,
        footprint: parts.footprint,
        height_m: parts.height_m,
        min_height_m: 0.0,
        ground_elev_m: parts.ground_elev_m,
        skirt_depth_m: 3.0,
        num_floors: parts.num_floors,
        floor_height_m,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.0,
        roof_direction_deg: None,
        roof_rgb: [132, 128, 124],
        facade_rgb: None,
        facade_style_id,
        class: BuildingClass::Unknown,
        explicit_lod2: Some(parts.mesh),
    })
}

pub(super) fn handle_start(
    name: &str,
    e: &BytesStart<'_>,
    state: &mut ParseState,
    seq: &mut usize,
) {
    if state.dialect.multi_lod && lod::handle_start(name, e, state, seq) {
        return;
    }
    match name {
        "Building" => {
            *seq = seq.wrapping_add(1);
            let bid = attr_value(e, "id").unwrap_or_else(|| format!("gml_{seq}"));
            state.reset_building(bid);
        }
        "stringAttribute" if state.in_building && state.bin_id.is_none() => {
            state.in_bin_attr = attr_value(e, "name").as_deref() == Some("BIN");
        }
        "value" if state.in_bin_attr => {
            state.in_attr_val = true;
            state.text_buf.clear();
        }
        "RoofSurface" if state.in_building => state.current_kind = MeshSurfaceKind::Roof,
        "WallSurface" if state.in_building => state.current_kind = MeshSurfaceKind::Wall,
        "GroundSurface" if state.in_building => state.current_kind = MeshSurfaceKind::Ground,
        "Polygon" if state.in_building => {
            state.in_polygon = true;
            state.in_interior = false;
            state.poly_ext = None;
            state.poly_holes.clear();
        }
        "interior" if state.in_polygon => state.in_interior = true,
        "exterior" if state.in_polygon => state.in_interior = false,
        "posList" if state.in_building => {
            state.in_pos_list = true;
            state.text_buf.clear();
        }
        "measuredHeight" if state.in_building => {
            state.in_height = true;
            state.text_buf.clear();
        }
        _ => {}
    }
}

pub(super) fn handle_end(
    name: &str,
    crs: &Crs,
    filter_bbox: Option<GeoBbox>,
    state: &mut ParseState,
    out: &mut Vec<BuildingRecord>,
) {
    if state.dialect.multi_lod && lod::handle_end(name, state) {
        return;
    }
    match name {
        "value" if state.in_attr_val => {
            state.in_attr_val = false;
            state.bin_id = Some(std::mem::take(&mut state.text_buf).trim().to_string());
        }
        "stringAttribute" if state.in_bin_attr => state.in_bin_attr = false,
        "interior" if state.in_polygon => state.in_interior = false,
        "posList" if state.in_pos_list => {
            state.in_pos_list = false;
            let text = std::mem::take(&mut state.text_buf);
            push_ring(&text, crs, state);
        }
        "Polygon" if state.in_polygon => {
            state.in_polygon = false;
            if state.dialect.multi_lod {
                lod::close_polygon(state);
            } else if let Some(ext) = state.poly_ext.take() {
                triangulate_polygon(
                    &ext,
                    &state.poly_holes,
                    state.current_kind,
                    &mut state.vertices,
                    &mut state.triangles,
                    &mut state.kinds,
                );
            }
            state.poly_holes.clear();
        }
        "measuredHeight" if state.in_height => {
            state.in_height = false;
            if let Ok(val) = state.text_buf.trim().parse::<f64>() {
                state.measured_height_m = Some((val * crs.length_unit_to_metres()) as f32);
            }
            state.text_buf.clear();
        }
        "Building" if state.in_building => emit_building(filter_bbox, state, out),
        "BuildingPart" if state.in_building && state.dialect.multi_lod => {
            emit_building(filter_bbox, state, out);
        }
        _ => {}
    }
}

fn emit_building(
    filter_bbox: Option<GeoBbox>,
    state: &mut ParseState,
    out: &mut Vec<BuildingRecord>,
) {
    if let Some(rec) = state.finish_building()
        && filter_bbox
            .and_then(|fb| rec.footprint.bbox().map(|b| b.intersects(&fb)))
            .unwrap_or(true)
    {
        out.push(rec);
    }
}

/// Starts the record of a `BuildingPart`, which in a multi-LoD file owns its geometry the way
/// a whole building does.
pub(super) fn begin_part(e: &BytesStart<'_>, state: &mut ParseState, seq: &mut usize) {
    *seq = seq.wrapping_add(1);
    let id = attr_value(e, "id").unwrap_or_else(|| format!("gml_{seq}"));
    state.reset_building(id);
}

pub(super) fn in_building(state: &ParseState) -> bool {
    state.in_building
}

fn push_ring(text: &str, crs: &Crs, state: &mut ParseState) {
    let nums: Vec<f64> = text
        .split_whitespace()
        .filter_map(|t| t.parse::<f64>().ok())
        .collect();
    if nums.len() < 9 {
        return;
    }
    let mut ring = Vec::with_capacity(nums.len() / 3);
    for &[x, y, z] in nums.as_chunks::<3>().0 {
        let (lon, lat) = crs.to_lon_lat(x, y);
        ring.push([lon, lat, z * crs.length_unit_to_metres()]);
    }
    if ring.len() < 3 {
        return;
    }
    if state.dialect.multi_lod {
        // Which rings count towards the extent and the footprint depends on the level of
        // detail they belong to, decided when the enclosing polygon closes.
        if state.in_polygon {
            stash_polygon_ring(ring, state);
        }
        return;
    }
    for p in &ring {
        state.min_z = state.min_z.min(p[2]);
        state.max_z = state.max_z.max(p[2]);
    }
    if (state.current_kind == MeshSurfaceKind::Ground || state.ground_ring.is_none())
        && !state.in_interior
    {
        state.ground_ring = Some(
            ring.iter()
                .map(|p| LonLat {
                    lon: p[0],
                    lat: p[1],
                })
                .collect(),
        );
    }
    if state.in_polygon {
        stash_polygon_ring(ring, state);
    } else {
        triangulate_polygon(
            &ring,
            &[],
            state.current_kind,
            &mut state.vertices,
            &mut state.triangles,
            &mut state.kinds,
        );
    }
}

fn stash_polygon_ring(ring: Vec<[f64; 3]>, state: &mut ParseState) {
    if state.in_interior {
        state.poly_holes.push(ring);
    } else if state.poly_ext.is_none() {
        state.poly_ext = Some(ring);
    }
}
