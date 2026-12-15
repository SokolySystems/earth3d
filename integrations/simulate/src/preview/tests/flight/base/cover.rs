//! Matched offline views through the host renderer with two signed base installations.
use super::*;
use earth3d_core::ground::COVER_ZOOM;

pub(super) fn open_cover() -> BaseEarth {
    let path = |key| PathBuf::from(std::env::var_os(key).unwrap());
    BaseEarth::open_blocking(&path("SIMULATE_COVER_EARTH"), &path("SIMULATE_COVER_TRUST")).unwrap()
}

#[test]
#[ignore = "requires signed bare and covered installations and a GPU"]
fn surface_changes_visual_coast_without_changing_elevation() {
    let plain = open_blocking();
    let cover = open_cover();
    let gpu = host();
    let dir = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    assert!(cover.attribution().contains("Natural Earth"));
    let mut report =
        json!({"bare_bytes":plain.archive_bytes(),"covered_bytes":cover.archive_bytes()});
    for (name, lat, lon, alt) in [
        ("iceland", 63.57, -19.34, 27000.),
        ("lofoten", 68.09, 13.43, 19000.),
        ("tahoe", 39.04, -120.04, 25000.),
        ("cape", 41.90, -70.06, 29000.),
        ("svalbard", 78.22, 15.64, 13000.),
    ] {
        let mut images = Vec::new();
        let mut heights = Vec::new();
        let eye = camera(lat, lon, alt);
        for (mode, base) in [("bare", &plain), ("cover", &cover)] {
            let budget = ReadBudget::new(2, 512 << 10).unwrap();
            let start = Instant::now();
            let world = base.at_blocking(lon, lat, &budget, 16 << 20).unwrap();
            let load = start.elapsed().as_micros();
            let scene = &world.ground.scenery;
            let z9 = scene
                .imagery_tiles()
                .filter(|t| t.zoom == COVER_ZOOM)
                .count();
            assert_eq!(z9 > 0, mode == "cover");
            assert!(z9 <= 9 && world.ground.decoded_bytes <= 16 << 20);
            heights.push(
                scene
                    .ground_height_m(&Geodetic::from_degrees(lat, lon, 0.))
                    .unwrap()
                    .unwrap(),
            );
            let mut view = world
                .preview_with_budget(
                    gpu.clone(),
                    CockpitDeviceTier::Desktop,
                    [640, 360],
                    Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
                    budget.clone(),
                )
                .unwrap();
            view.set_celestial(&Phase::Cold.sky_at(lat, lon));
            let sky = weather::conditions(250000., 0.);
            let result = weather::capture(&mut view, &gpu, sky, |_| eye, 0);
            assert!(view.ground_settled());
            image::save_buffer(
                dir.join(format!("{name}-{mode}.png")),
                &result.pixels,
                640,
                360,
                image::ColorType::Rgba8,
            )
            .unwrap();
            images.push(result.pixels);
            let stats = budget.stats();
            assert_eq!(stats.failed, 0);
            assert!(stats.peak_bytes <= 512 << 10);
            report[name][mode] = json!({"read_bytes":stats.bytes,"decoded":world.ground.decoded_bytes,"load_us":load,"tiles":z9,"frame":result.data});
        }
        assert_eq!(heights[0], heights[1]);
        report[name]["changed"] = json!(difference(&images[0], &images[1]));
    }
    std::fs::write(
        dir.join("cover.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    for name in ["iceland", "lofoten", "tahoe", "cape", "svalbard"] {
        assert!(report[name]["changed"].as_u64().unwrap() > 2_000, "{name}");
    }
}

pub(super) fn camera(lat: f64, lon: f64, alt: f64) -> ConformalFrameStamp {
    let location = Geodetic::from_degrees(lat, lon, alt);
    conformal_stamp_from_vehicle(
        SimInstant::START,
        &VehicleState::level_flight(&location, 0., 120.),
        &CameraMount::oblique(DVec3::ZERO, 0., -77_f64.to_radians(), 0.),
        DVec3::ZERO,
        symmetric_frustum(58_f64.to_radians(), 640, 360, 1., 600000.).unwrap(),
        0.,
    )
    .unwrap()
}

#[test]
#[ignore = "requires the signed Natural Earth installation"]
fn signed_mask_has_distinct_physical_classes_and_preserves_minimal_starts() {
    use earth3d_core::{ArtifactKind, ground::Cover, lon_lat_to_tile_local, lon_lat_to_tile_xy};
    let path = |key| PathBuf::from(std::env::var_os(key).unwrap());
    let map = OpenMap::bundled_blocking(
        &path("SIMULATE_COVER_EARTH"),
        &path("SIMULATE_COVER_TRUST"),
        "base-earth",
    )
    .unwrap();
    let budget = ReadBudget::new(2, 512 << 10).unwrap();
    let reader =
        crate::transport::reader_blocking(&map, &budget, ArtifactKind::CoverPmtiles).unwrap();
    for (lon, lat, class) in [
        (-120.04, 39.04, Cover::Lake),
        (-40., 72., Cover::Glacier),
        (-106., 39., Cover::Land),
        (-145., 42., Cover::Ocean),
    ] {
        let (x, y) = lon_lat_to_tile_xy(lon, lat, COVER_ZOOM);
        let (u, v) = lon_lat_to_tile_local(lon, lat, COVER_ZOOM, x, y, 256.);
        let bytes = reader
            .get_tile(pmtiles::TileCoord::new(COVER_ZOOM, x, y).unwrap())
            .unwrap()
            .unwrap();
        let mask = image::load_from_memory(&bytes).unwrap().into_luma8();
        assert_eq!(
            Cover::samples(mask.get_pixel(u as u32, v as u32).0[0]),
            [class; 4]
        );
    }
    let base = open_cover();
    for limit in [512 << 10, 4 << 20, 8 << 20, 16 << 20] {
        let view = base.airport_blocking("KJFK", &budget, limit).unwrap();
        assert!(view.ground.decoded_bytes + view.airport_bytes() as u64 <= limit);
        if limit >= 8 << 20 {
            assert!(view.airport_bytes() > 0);
            assert!(
                view.ground
                    .scenery
                    .imagery_tiles()
                    .any(|t| t.zoom == COVER_ZOOM)
            );
            assert!(view.ground.scenery.elevation_tiles().any(|t| t.zoom > 10));
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::new(tmp.path(), tmp.path());
    let world = base
        .flight_blocking(
            &lib,
            &corridor::demonstration(),
            Options::default(),
            &budget,
            32 << 20,
            None,
        )
        .unwrap();
    assert!(world.ground.decoded_bytes <= 32 << 20);
    assert!(
        (1..=16).contains(
            &world
                .ground
                .scenery
                .imagery_tiles()
                .filter(|t| t.zoom == COVER_ZOOM)
                .count()
        )
    );
    assert_eq!(budget.stats().failed, 0);
}
