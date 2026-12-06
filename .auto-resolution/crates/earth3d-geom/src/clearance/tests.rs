use super::*;
use earth3d_core::{BuildingClass, LonLat, RoofShape, SourceTier};

fn square(lon: f64, lat: f64) -> BuildingRecord {
    let d = 0.0002;
    BuildingRecord {
        id: format!("{lon},{lat}"),
        parent_id: None,
        is_part: false,
        has_parts: false,
        tier: SourceTier::Tier0Landmark,
        source: "test".to_string(),
        footprint: FootprintPolygon {
            exterior: vec![
                LonLat { lon, lat },
                LonLat { lon: lon + d, lat },
                LonLat {
                    lon: lon + d,
                    lat: lat + d,
                },
                LonLat { lon, lat: lat + d },
            ],
            interiors: Vec::new(),
        },
        height_m: 20.0,
        min_height_m: 0.0,
        ground_elev_m: 5.0,
        skirt_depth_m: 1.0,
        num_floors: None,
        floor_height_m: 3.5,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.0,
        roof_direction_deg: None,
        roof_rgb: [128, 128, 128],
        facade_rgb: None,
        facade_style_id: 0,
        class: BuildingClass::Unknown,
        explicit_lod2: None,
    }
}

/// LaGuardia 04/22 centreline as Overture `base/infrastructure` runway data would supply it.
fn lga_runway() -> Vec<ExclusionPolygon> {
    let line = vec![
        LonLat {
            lon: -73.8832,
            lat: 40.7682,
        },
        LonLat {
            lon: -73.8740,
            lat: 40.7758,
        },
        LonLat {
            lon: -73.8645,
            lat: 40.7836,
        },
    ];
    runway_exclusions(
        &[("lga-04-22".to_string(), line)],
        RUNWAY_CLEARANCE_HALF_WIDTH_M,
    )
}

#[test]
fn runway_clearance_is_a_no_op_away_from_runways() {
    let exclusions = lga_runway();
    assert_eq!(exclusions.len(), 2, "one rectangle per centreline edge");
    let mut paris = vec![square(2.3488, 48.8534), square(2.3522, 48.8566)];
    let before = paris.clone();
    assert_eq!(apply_airport_clearance(&mut paris, &exclusions), 0);
    assert_eq!(paris, before);
}

#[test]
fn runway_clearance_clips_buildings_on_the_strip() {
    let mut on_runway = vec![square(-73.8740, 40.7759)];
    let area_before = on_runway[0].footprint.area_m2();
    let affected = apply_airport_clearance(&mut on_runway, &lga_runway());
    assert_eq!(affected, 1);
    assert!(
        on_runway
            .first()
            .is_none_or(|b| b.footprint.area_m2() < area_before)
    );
}
