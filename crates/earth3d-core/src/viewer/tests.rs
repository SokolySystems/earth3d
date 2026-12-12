use super::*;
use crate::building::{BuildingClass, FootprintPolygon, RoofShape, SourceTier};
use crate::water::{WaterClass, WaterPolygon};
use alloc::vec;

fn square(lon: f64, lat: f64, height_m: f32) -> BuildingRecord {
    let d = 0.0002;
    BuildingRecord {
        id: alloc::format!("b{lon}{lat}"),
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
        height_m,
        min_height_m: 0.0,
        ground_elev_m: 35.0,
        skirt_depth_m: 1.0,
        num_floors: None,
        floor_height_m: 3.5,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.0,
        roof_direction_deg: None,
        roof_rgb: [128, 128, 128],
        facade_rgb: None,
        facade_style_id: 0,
        class: BuildingClass::default(),
        explicit_lod2: None,
    }
}

fn paris() -> GeoBbox {
    GeoBbox::new(2.330, 48.850, 2.360, 48.868).expect("bbox")
}

#[test]
fn imagery_layers_carry_bounds_only_for_bounded_services() {
    let nyc = GeoBbox::new(-74.02, 40.70, -73.99, 40.73).expect("bbox");
    let layers = imagery_layers_for_bbox(nyc);
    let ids: Vec<&str> = layers.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "eox-s2cloudless-2016",
            "usgs-imagery-only",
            "nyc-orthos-2024"
        ]
    );
    assert_eq!(layers[0].bounds, None);
    assert_eq!(layers[1].bounds, Some([-125.0, 24.4, -66.9, 49.5]));
    assert_eq!(
        layers[2].bounds,
        Some([-74.2761, 40.4889, -73.6905, 40.9283])
    );

    let amsterdam = GeoBbox::new(4.865, 52.350, 4.930, 52.390).expect("bbox");
    let layers = imagery_layers_for_bbox(amsterdam);
    assert_eq!(layers.len(), 2);
    assert!(layers[1].url_template.contains("{z}/{x}/{y}"));

    let tokyo = GeoBbox::new(139.765, 35.676, 139.792, 35.694).expect("bbox");
    let layers = imagery_layers_for_bbox(tokyo);
    assert_eq!(layers[1].id, "gsi-seamlessphoto");
    assert_eq!((layers[1].min_zoom, layers[1].max_zoom), (14, 18));
    assert_eq!(layers[1].bounds, Some([130.8, 32.7, 142.1, 41.6]));

    let fallback_only = imagery_layers_for_bbox(paris());
    assert_eq!(fallback_only.len(), 1);
    assert_eq!(fallback_only[0].bounds, None);
    assert_eq!(fallback_only[0].max_zoom, 14);
}

#[test]
fn auto_presets_frame_tallest_and_densest() {
    let mut buildings: Vec<BuildingRecord> = (0..20)
        .map(|i| square(2.3310 + f64::from(i) * 0.0003, 48.8510, 20.0))
        .collect();
    buildings.push(square(2.355, 48.865, 210.0));
    let hints = build_viewer_hints(paris(), &buildings, PresetFeatures::default());
    let ids: Vec<&str> = hints.presets.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["overview", "tallest", "dense", "street"]);

    let tallest = &hints.presets[1];
    assert!((tallest.target[0] - 2.3551).abs() < 1e-3);
    assert!(tallest.camera[2] > 35.0 + 210.0);
    let dense = &hints.presets[2];
    assert!(
        dense.target[1] < 48.853,
        "densest row is the southern strip"
    );
    for p in &hints.presets {
        assert!(p.camera[1] < p.target[1], "{} looks north-east", p.id);
    }
    assert!((hints.origin[0] - 2.345).abs() < 1e-9 && (hints.origin[1] - 48.859).abs() < 1e-9);
    let [w, s, e, n] = hints.terrain_bounds;
    assert!(w < 2.330 && s < 48.850 && e > 2.360 && n > 48.868);
}

#[test]
fn empty_region_still_has_overview() {
    let presets = auto_camera_presets(paris(), &[], PresetFeatures::default());
    assert_eq!(presets.len(), 1);
    assert_eq!(presets[0].id, "overview");
}

fn ll(lon: f64, lat: f64) -> LonLat {
    LonLat { lon, lat }
}

fn line(name: Option<&str>, (lon0, lon1): (f64, f64), lat: f64) -> LandmarkLine {
    LandmarkLine {
        name: name.map(str::to_string),
        points: vec![ll(lon0, lat), ll(lon1, lat)],
    }
}

fn seine() -> WaterPolygon {
    WaterPolygon {
        id: "seine".to_string(),
        class: WaterClass::River,
        is_salt: false,
        elev_m: 0.0,
        polygon: FootprintPolygon {
            exterior: vec![
                ll(2.320, 48.8565),
                ll(2.370, 48.8565),
                ll(2.370, 48.8575),
                ll(2.320, 48.8575),
            ],
            interiors: Vec::new(),
        },
    }
}

#[test]
fn bridge_and_waterfront_presets_come_from_features() {
    let pont = Some("Pont Neuf");
    let bridges = [
        line(pont, (2.340, 2.341), 48.857),
        line(pont, (2.341, 2.3425), 48.857),
        // Same name but not connected: must not stretch the Pont Neuf framing.
        line(pont, (2.330, 2.340), 48.840),
        line(None, (2.350, 2.3505), 48.860),
        // Longer, but over land.
        line(Some("Viaduc"), (2.335, 2.355), 48.865),
    ];
    let river = seine();
    let features = PresetFeatures {
        bridges: &bridges,
        waters: core::slice::from_ref(&river),
        ..PresetFeatures::default()
    };
    let presets = auto_camera_presets(paris(), &[], features);
    let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["overview", "bridge", "waterfront"]);
    let bridge = &presets[1];
    assert_eq!(
        bridge.label, "Pont Neuf",
        "a water crossing outranks a longer land viaduct"
    );
    assert!((bridge.target[0] - 2.34125).abs() < 1e-6);
    assert!(
        bridge.camera[1] < bridge.target[1],
        "viewed broadside from the south"
    );
    assert!((bridge.camera[0] - bridge.target[0]).abs() < 1e-6);
}

fn box_at(lon: f64, lat: f64, half_deg: f64, height_m: f32) -> BuildingRecord {
    let mut b = square(lon - half_deg, lat - half_deg, height_m);
    let d = 2.0 * half_deg;
    b.footprint.exterior = vec![
        ll(lon - half_deg, lat - half_deg),
        ll(lon - half_deg + d, lat - half_deg),
        ll(lon - half_deg + d, lat - half_deg + d),
        ll(lon - half_deg, lat - half_deg + d),
    ];
    b
}

fn inside_any(buildings: &[BuildingRecord], p: &CameraPreset) -> bool {
    buildings.iter().any(|b| {
        let ring = &b.footprint.exterior;
        let (lo, la) = (p.camera[0], p.camera[1]);
        let min_lon = ring.iter().map(|q| q.lon).fold(f64::MAX, f64::min);
        let max_lon = ring.iter().map(|q| q.lon).fold(f64::MIN, f64::max);
        let min_lat = ring.iter().map(|q| q.lat).fold(f64::MAX, f64::min);
        let max_lat = ring.iter().map(|q| q.lat).fold(f64::MIN, f64::max);
        let top = f64::from(b.ground_elev_m + b.height_m);
        (min_lon..=max_lon).contains(&lo) && (min_lat..=max_lat).contains(&la) && p.camera[2] < top
    })
}

#[test]
fn preset_cameras_never_start_inside_buildings() {
    // A dense block whose street-level and dense cameras (SSW of the block) would land inside
    // a 120 m slab standing right where they are placed by default.
    let mut buildings: Vec<BuildingRecord> = (0..30)
        .map(|i| {
            square(
                2.3450 + f64::from(i % 6) * 0.0003,
                48.8600 + f64::from(i / 6) * 0.0003,
                25.0,
            )
        })
        .collect();
    let naive = auto_camera_presets(paris(), &buildings, PresetFeatures::default());
    for p in &naive {
        buildings.push(box_at(p.camera[0], p.camera[1], 0.0006, 120.0));
    }
    let presets = auto_camera_presets(paris(), &buildings, PresetFeatures::default());
    assert_eq!(presets.len(), naive.len());
    for p in &presets {
        assert!(
            !inside_any(&buildings, p),
            "{} camera inside a building",
            p.id
        );
    }
    let street = presets.iter().find(|p| p.id == "street").expect("street");
    let before = naive.iter().find(|p| p.id == "street").expect("street");
    assert_ne!(street.camera, before.camera, "street camera moved");
    assert!(
        (street.camera[2] - before.camera[2]).abs() < 1e-9 || street.camera[2] > 35.0 + 120.0,
        "orbited at the same height, or lifted above the roofs"
    );
}

/// An avenue along lon 2.345 split at every block (as upstream data does), lined both sides by
/// 30 m blocks, plus a short local cross street.
fn avenue_scene() -> (Vec<BuildingRecord>, Vec<StreetLine>) {
    let avenue_lon = 2.345;
    let mut buildings = Vec::new();
    let mut streets = Vec::new();
    for k in 0..10 {
        let lat0 = 48.8550 + f64::from(k) * 0.0007;
        streets.push(StreetLine {
            major: true,
            points: vec![ll(avenue_lon, lat0), ll(avenue_lon, lat0 + 0.0007)],
        });
        for j in 0..3 {
            let lat = lat0 + f64::from(j) * 0.00023;
            buildings.push(square(avenue_lon + 0.00025, lat, 30.0));
            buildings.push(square(avenue_lon - 0.00045, lat, 30.0));
        }
    }
    streets.push(StreetLine {
        major: false,
        points: vec![ll(2.3400, 48.8580), ll(2.3445, 48.8580)],
    });
    (buildings, streets)
}

#[test]
fn street_level_looks_down_a_street_at_a_low_angle() {
    let (buildings, streets) = avenue_scene();
    let features = PresetFeatures {
        streets: &streets,
        ..PresetFeatures::default()
    };
    let presets = auto_camera_presets(paris(), &buildings, features);
    let street = presets.iter().find(|p| p.id == "street").expect("street");
    let ground = 35.0;
    assert!(
        street.camera[2] - ground <= 25.0,
        "eye {}",
        street.camera[2]
    );
    let dx = (street.target[0] - street.camera[0]) * 111_320.0 * 48.86_f64.to_radians().cos();
    let dy = (street.target[1] - street.camera[1]) * 110_574.0;
    let horizontal = dx.hypot(dy);
    let pitch = (street.camera[2] - street.target[2])
        .atan2(horizontal)
        .to_degrees();
    assert!(pitch.abs() < 25.0, "pitch {pitch}");
    assert!((150.0..=300.5).contains(&horizontal), "run {horizontal}");
    assert!(
        (street.camera[0] - 2.345).abs() < 2e-5,
        "eye over the avenue"
    );
    assert!((street.target[0] - 2.345).abs() < 2e-5, "looking along it");
    assert!(!inside_any(&buildings, street));
}

#[test]
fn a_river_that_only_grazes_the_region_edge_gets_no_waterfront_view() {
    let mut river = seine();
    // The bank lies eleven metres inside the southern edge; the water itself is outside.
    river.polygon.exterior = vec![
        ll(2.320, 48.8490),
        ll(2.370, 48.8490),
        ll(2.370, 48.8501),
        ll(2.320, 48.8501),
    ];
    let features = PresetFeatures {
        waters: core::slice::from_ref(&river),
        ..PresetFeatures::default()
    };
    let presets = auto_camera_presets(paris(), &[], features);
    let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["overview"]);
}

#[test]
fn a_fountain_in_the_middle_of_the_region_is_no_waterfront() {
    let mut fountain = seine();
    // About 22 m by 22 m, at the centre of the region.
    fountain.polygon.exterior = vec![
        ll(2.3450, 48.8590),
        ll(2.3453, 48.8590),
        ll(2.3453, 48.8592),
        ll(2.3450, 48.8592),
    ];
    let features = PresetFeatures {
        waters: core::slice::from_ref(&fountain),
        ..PresetFeatures::default()
    };
    let presets = auto_camera_presets(paris(), &[], features);
    let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["overview"]);
}
