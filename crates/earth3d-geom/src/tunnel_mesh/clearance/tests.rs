use super::*;
use earth3d_core::{BuildingClass, RoofShape, SourceTier, TunnelStyle};

const LAT: f64 = 40.0;
const LON: f64 = -74.0;

fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON + east_m / (M_PER_DEG_LON_EQ * LAT.to_radians().cos()),
        lat: LAT + north_m / M_PER_DEG_LAT,
    }
}

fn portal() -> TunnelPortalSpec {
    TunnelPortalSpec {
        id: "p".to_string(),
        name: String::new(),
        style: TunnelStyle::UrbanUnderpass,
        portal_coord: at(0.0, 0.0),
        // Into the tunnel heading north: the approach runs south of the face.
        heading_deg: 0.0,
        width_m: 12.0,
        height_m: 7.0,
        bore_count: 1,
        bores: Vec::new(),
        approach_len_m: 50.0,
        approach_path: Vec::new(),
        ground_elev_m: 3.0,
        ground_rise_m: 0.0,
        vent_tower_coord: None,
        vent_tower_height_m: 0.0,
    }
}

fn block(id: &str, e0: f64, n0: f64, e1: f64, n1: f64) -> BuildingRecord {
    BuildingRecord {
        id: id.to_string(),
        parent_id: None,
        is_part: false,
        has_parts: false,
        tier: SourceTier::Tier1MunicipalLod2,
        source: "test".to_string(),
        footprint: FootprintPolygon {
            exterior: vec![at(e0, n0), at(e1, n0), at(e1, n1), at(e0, n1)],
            interiors: Vec::new(),
        },
        height_m: 20.0,
        min_height_m: 0.0,
        ground_elev_m: 3.0,
        skirt_depth_m: 1.0,
        num_floors: None,
        floor_height_m: 3.5,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.0,
        roof_direction_deg: None,
        roof_rgb: [120, 120, 120],
        facade_rgb: None,
        facade_style_id: 0,
        class: BuildingClass::Commercial,
        explicit_lod2: None,
    }
}

#[test]
fn only_buildings_on_the_open_cut_approach_are_cleared() {
    let mut buildings = vec![
        block("on-approach", -4.0, -30.0, 4.0, -22.0),
        block("swallows-corridor", -40.0, -45.0, 40.0, -5.0),
        block("above-tunnel", -5.0, 8.0, 5.0, 20.0),
        block("beside", 20.0, -30.0, 30.0, -20.0),
        block("beyond-approach", -4.0, -90.0, 4.0, -70.0),
    ];
    let removed = suppress_buildings_overlapping_tunnel_approaches(&mut buildings, &[portal()]);
    let kept: Vec<&str> = buildings.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(removed, 2);
    assert_eq!(kept, ["above-tunnel", "beside", "beyond-approach"]);
}
