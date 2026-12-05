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
fn imagery_registry_matches_by_bbox() {
    let nyc = GeoBbox::new(-74.02, 40.70, -73.99, 40.73).expect("bbox");
    let ids: Vec<String> = imagery_layers_for_bbox(nyc)
        .into_iter()
        .map(|l| l.id)
        .collect();
    assert_eq!(ids, ["usgs-imagery-only", "nyc-orthos-2024"]);

    let denver = GeoBbox::new(-105.0, 39.7, -104.9, 39.8).expect("bbox");
    let ids: Vec<String> = imagery_layers_for_bbox(denver)
        .into_iter()
        .map(|l| l.id)
        .collect();
    assert_eq!(ids, ["usgs-imagery-only"]);

    let amsterdam = GeoBbox::new(4.865, 52.350, 4.930, 52.390).expect("bbox");
    let layers = imagery_layers_for_bbox(amsterdam);
    assert_eq!(layers.len(), 1);
    assert!(layers[0].url_template.contains("{z}/{x}/{y}"));

    assert!(imagery_layers_for_bbox(paris()).is_empty());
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
