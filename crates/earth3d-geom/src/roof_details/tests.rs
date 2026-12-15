use super::*;
use earth3d_core::{BuildingClass, FootprintPolygon, LonLat, SourceTier};

/// A 48 m brick mid-rise with an 18 m+ flat roof whose SW corner is at (`lon`, `lat`).
fn brick_midrise(id: &str, lon: f64, lat: f64) -> BuildingRecord {
    BuildingRecord {
        id: id.to_string(),
        parent_id: None,
        is_part: false,
        has_parts: false,
        tier: SourceTier::Tier1MunicipalLod2,
        source: "test".to_string(),
        footprint: FootprintPolygon {
            exterior: vec![
                LonLat { lon, lat },
                LonLat {
                    lon: lon + 0.0004,
                    lat,
                },
                LonLat {
                    lon: lon + 0.0004,
                    lat: lat + 0.0004,
                },
                LonLat {
                    lon,
                    lat: lat + 0.0004,
                },
            ],
            interiors: Vec::new(),
        },
        height_m: 48.0,
        min_height_m: 0.0,
        ground_elev_m: 10.0,
        skirt_depth_m: 2.0,
        num_floors: Some(14),
        floor_height_m: 3.4,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.0,
        roof_direction_deg: None,
        roof_rgb: [130, 125, 120],
        facade_rgb: None,
        facade_style_id: FACADE_STYLE_RESIDENTIAL_BRICK,
        class: BuildingClass::Residential,
        explicit_lod2: None,
    }
}

fn superstructure_vertex_count(rec: &BuildingRecord) -> usize {
    let c = rec.footprint.centroid().expect("centroid");
    let mut mesh = BuildingMesh::default();
    append_rooftop_superstructures(rec, (c.lon, c.lat, 0.0), 58.0, None, 1, &mut mesh);
    mesh.positions.len()
}

#[test]
fn water_tanks_only_in_north_american_cities() {
    let ids: Vec<String> = (0..30).map(|i| format!("midrise-{i}")).collect();
    let nyc: Vec<usize> = ids
        .iter()
        .map(|id| superstructure_vertex_count(&brick_midrise(id, -73.9900, 40.7400)))
        .collect();
    let rotterdam: Vec<usize> = ids
        .iter()
        .map(|id| superstructure_vertex_count(&brick_midrise(id, 4.4800, 51.9100)))
        .collect();
    let tokyo: Vec<usize> = ids
        .iter()
        .map(|id| superstructure_vertex_count(&brick_midrise(id, 139.7000, 35.6800)))
        .collect();
    let with_tank = ids
        .iter()
        .filter(|id| water_tank_allowed(&brick_midrise(id, -73.9900, 40.7400), 0))
        .count();
    assert_eq!(
        with_tank,
        ids.len(),
        "NYC brick mid-rises are tank candidates"
    );
    for id in &ids {
        assert!(!water_tank_allowed(&brick_midrise(id, 4.4800, 51.9100), 0));
        assert!(!water_tank_allowed(
            &brick_midrise(id, 139.7000, 35.6800),
            0
        ));
    }
    assert!(
        nyc != rotterdam,
        "some NYC roofs carry a tank instead of an HVAC box"
    );
    assert_eq!(
        rotterdam, tokyo,
        "outside North America every roof gets the same kit"
    );
    assert!(rotterdam.iter().all(|&n| n > 0), "penthouse still emitted");
}

#[test]
fn emits_penthouse_and_tank_above_flat_roof() {
    let rec = brick_midrise("prewar-flat", -73.9900, 40.7400);
    let mut mesh = BuildingMesh::default();
    append_rooftop_superstructures(&rec, (-73.9898, 40.7402, 0.0), 58.0, None, 1, &mut mesh);
    assert!(!mesh.positions.is_empty());
    let max_y = mesh.positions.iter().map(|p| p[1]).fold(0.0_f32, f32::max);
    assert!(
        max_y > 61.0,
        "expected penthouse above 58m roof, got {max_y}"
    );
}

const ORIGIN: (f64, f64, f64) = (-73.99, 40.74, 0.0);

// A broad lower setback with one or more rectangular terraces at the summit.
// Units are fractions of the footprint, independent of latitude.
fn terraces(patches: &[[f64; 4]]) -> BuildingRecord {
    use earth3d_core::{Lod2Mesh, MeshSurfaceKind};
    let mut rec = brick_midrise("terraces", ORIGIN.0, ORIGIN.1);
    let mut mesh = Lod2Mesh {
        vertices: vec![],
        triangles: vec![],
        surface_kinds: vec![],
    };
    let mut rect = |[west, south, east, north]: [f64; 4], h| {
        let i = mesh.vertices.len() as u32;
        for [x, y] in [[west, south], [east, south], [east, north], [west, north]] {
            mesh.vertices
                .push([ORIGIN.0 + x * 0.0004, ORIGIN.1 + y * 0.0004, h]);
        }
        mesh.triangles
            .extend([[i, i + 1, i + 2], [i, i + 2, i + 3]]);
        mesh.surface_kinds.extend([MeshSurfaceKind::Roof; 2]);
    };
    rect([0., 0., 1., 1.], 48.);
    for patch in patches {
        rect(*patch, 58.);
    }
    rec.explicit_lod2 = Some(mesh);
    rec
}

#[test]
fn a_tower_tip_cannot_carry_equipment_sized_for_the_podium() {
    let tower = terraces(&[[0.49, 0.49, 0.51, 0.51]]);
    let mesh = crate::generate_tile_mesh(&[&tower], ORIGIN);
    assert_eq!(mesh.indices.len(), 4 * 3);
    let highest = mesh
        .positions
        .iter()
        .map(|v| v[1])
        .fold(f32::NEG_INFINITY, f32::max);
    assert!((highest - 58.).abs() < 0.01);
}

#[test]
fn disconnected_terraces_cannot_borrow_support_from_another_feature() {
    let split = terraces(&[[0., 0., 0.12, 1.], [0.88, 0., 1., 1.]]);
    let full = terraces(&[[0., 0., 1., 1.]]);
    let mesh = crate::generate_tile_mesh(&[&full, &split], ORIGIN);
    assert!(
        mesh.positions
            .iter()
            .zip(&mesh.feature_ids)
            .any(|(p, &id)| id == 0 && p[1] > 60.)
    );
    assert!(
        mesh.positions
            .iter()
            .zip(&mesh.feature_ids)
            .all(|(p, &id)| id != 1 || p[1] <= 58.01)
    );
}

#[test]
fn a_small_courtyard_inside_the_equipment_base_disqualifies_it() {
    let mut rec = brick_midrise("atrium", ORIGIN.0, ORIGIN.1);
    rec.facade_style_id = FACADE_STYLE_COMMERCIAL_GLASS;
    let hole = rec
        .footprint
        .exterior
        .iter()
        .map(|v| LonLat {
            lon: ORIGIN.0 + 0.00019 + (v.lon - ORIGIN.0) * 0.05,
            lat: ORIGIN.1 + 0.00019 + (v.lat - ORIGIN.1) * 0.05,
        })
        .collect();
    rec.footprint.interiors.push(hole);
    let deck = Deck::new(&rec, ORIGIN, 58., 0, &BuildingMesh::default()).unwrap();
    assert!(!deck.supports(deck.center, [12., 12.]));
    assert!(deck.supports([5., -5.], [6., 6.]));
    let mesh = crate::generate_tile_mesh(&[&rec], ORIGIN);
    assert!(mesh.positions.iter().all(|v| v[1] < 60.5));
}

#[test]
fn flat_cap_with_nonzero_roof_height_supports_the_housing_at_the_eaves() {
    let mut rec = brick_midrise("flat", ORIGIN.0, ORIGIN.1);
    rec.roof_height_m = 5.;
    rec.facade_style_id = FACADE_STYLE_COMMERCIAL_GLASS;
    let mesh = crate::generate_tile_mesh(&[&rec], ORIGIN);
    let peak = mesh
        .positions
        .iter()
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        (56.0..58.0).contains(&peak),
        "expected equipment on 53m cap, got {peak}"
    );
}

#[test]
fn equipment_stays_put_when_features_are_rebatched() {
    let a = terraces(&[[0., 0., 1., 1.]]);
    let b = brick_midrise("another", ORIGIN.0, ORIGIN.1);
    let alone = crate::generate_tile_mesh(&[&a], ORIGIN);
    let mixed = crate::generate_tile_mesh(&[&b, &a], ORIGIN);
    let from_batch: Vec<_> = mixed
        .positions
        .iter()
        .zip(&mixed.feature_ids)
        .filter_map(|(v, &id)| (id == 1).then_some(*v))
        .collect();
    assert!(alone.positions.iter().any(|p| p[1] > 60.));
    assert_eq!(alone.positions, from_batch);
}

#[test]
fn an_asymmetric_roof_can_support_the_opposite_corner() {
    let rec = terraces(&[[0., 0., 0.6, 1.], [0.6, 0., 1., 0.2]]);
    let mesh = crate::generate_tile_mesh(&[&rec], ORIGIN);
    let deck = Deck::new(&rec, ORIGIN, 58., 0, &mesh).unwrap();
    assert!(!deck.supports([25., -24.], [6., 6.]));
    assert_eq!(
        deck.offset([17., -22.], [8., -2.], [6., 6.]),
        Some([-8., -2.])
    );
}
