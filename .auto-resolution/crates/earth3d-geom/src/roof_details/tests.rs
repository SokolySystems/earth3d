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
