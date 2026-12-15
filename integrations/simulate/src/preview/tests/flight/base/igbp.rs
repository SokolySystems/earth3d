//! Paired views of the same relief with and without local material synthesis.
use super::*;
use earth3d_core::ground::COVER_ZOOM;
use earth3d_core::ground::igbp::{Class, ZOOM};

fn path(key: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(key).unwrap())
}

fn installation() -> BaseEarth {
    BaseEarth::open_blocking(&path("SIMULATE_IGBP_EARTH"), &path("SIMULATE_IGBP_TRUST")).unwrap()
}

#[test]
#[ignore = "requires signed Natural Earth and MODIS installations and a GPU"]
fn synthetic_detail_reuses_local_reads_and_preserves_relief() {
    let plain = cover::open_cover();
    let typed = installation();
    let gpu = host();
    let dir = path("SIMULATE_VISUAL_OUT_DIR");
    assert!(typed.attribution().contains("CC BY-SA 4.0"));
    let mut report =
        json!({"bare_bytes":plain.archive_bytes(),"typed_bytes":typed.archive_bytes()});
    for (name, lat, lon, alt) in [
        ("iowa", 42., -94., 2000.),
        ("amazon", -3., -63., 2400.),
        ("sahara", 24., 2., 3000.),
    ] {
        let mut images = Vec::new();
        let mut heights = Vec::new();
        let eye = cover::camera(lat, lon, alt);
        for (mode, base) in [("bare", &plain), ("regional", &typed), ("near", &typed)] {
            let budget = ReadBudget::new(2, 512 << 10).unwrap();
            let start = Instant::now();
            let world = if mode == "near" {
                base.at_resolution_blocking(lon, lat, 7., &budget, 16 << 20)
            } else {
                base.at_blocking(lon, lat, &budget, 16 << 20)
            }
            .unwrap();
            let load = start.elapsed().as_micros();
            let scene = &world.ground.scenery;
            let fine = scene
                .imagery_tiles()
                .filter(|t| t.zoom > COVER_ZOOM)
                .count();
            assert_eq!(fine, if mode == "near" { 9 } else { 0 });
            assert!(world.ground.decoded_bytes <= 16 << 20);
            let geo = Geodetic::from_degrees(lat, lon, 0.);
            heights.push(scene.ground_height_m(&geo).unwrap().unwrap());
            let stats = budget.stats();
            assert_eq!(stats.failed, 0);
            assert!(stats.peak_bytes <= 512 << 10);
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
            assert_eq!(stats.reads, budget.stats().reads);
            save(&dir.join(format!("{name}-{mode}.png")), &result.pixels);
            images.push(result.pixels);
            report[name][mode] = json!({"read_bytes":stats.bytes,"decoded":world.ground.decoded_bytes,"load_us":load,"tiles":fine,"frame":result.data});
        }
        assert!(heights.iter().all(|h| *h == heights[0]));
        assert_eq!(
            report[name]["regional"]["read_bytes"],
            report[name]["near"]["read_bytes"]
        );
        report[name]["changed"] = json!([
            changed(&images[0], &images[1]),
            changed(&images[1], &images[2])
        ]);
    }
    std::fs::write(
        dir.join("igbp.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    for name in ["iowa", "amazon", "sahara"] {
        assert!(
            report[name]["changed"][1].as_u64().unwrap() > 2_000,
            "{name}"
        );
    }
}

fn save(file: &std::path::Path, pixels: &[u8]) {
    image::save_buffer(file, pixels, 640, 360, image::ColorType::Rgba8).unwrap();
}

fn changed(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0.iter())
        .filter(|(x, y)| x[..3].iter().zip(y.iter()).any(|(i, j)| i.abs_diff(*j) > 3))
        .count()
}

#[test]
#[ignore = "requires a signed MODIS installation"]
fn signed_classes_match_source_and_yield_to_small_budgets() {
    use earth3d_core::{ArtifactKind, lon_lat_to_tile_local, lon_lat_to_tile_xy};
    let map = OpenMap::bundled_blocking(
        &path("SIMULATE_IGBP_EARTH"),
        &path("SIMULATE_IGBP_TRUST"),
        "base-earth",
    )
    .unwrap();
    let budget = ReadBudget::new(2, 512 << 10).unwrap();
    let reader =
        crate::transport::reader_blocking(&map, &budget, ArtifactKind::IgbpPmtiles).unwrap();
    for (lon, lat, class) in [
        (-94., 42., Class::Crop),
        (-63., -3., Class::EvergreenBroad),
        (2., 24., Class::Barren),
        (-120.04, 39.04, Class::Water),
        (-40., 72., Class::Ice),
        (-145., 42., Class::Unknown),
        (2.35, 48.86, Class::Urban),
        (0., -79., Class::Unknown),
    ] {
        let (x, y) = lon_lat_to_tile_xy(lon, lat, ZOOM);
        let (u, v) = lon_lat_to_tile_local(lon, lat, ZOOM, x, y, 256.);
        let bytes = reader
            .get_tile(pmtiles::TileCoord::new(ZOOM, x, y).unwrap())
            .unwrap()
            .unwrap();
        let codes = image::load_from_memory(&bytes).unwrap().into_luma8();
        assert_eq!(
            Class::decode(codes.get_pixel(u as u32, v as u32).0[0]),
            Some(class),
            "{lon},{lat}"
        );
    }
    let base = installation();
    for invalid in [0., -1., f64::INFINITY, f64::NAN] {
        assert!(
            base.at_resolution_blocking(-94., 42., invalid, &budget, 16 << 20)
                .is_err()
        );
    }
    for (lon, lat) in [(-145., 42.), (0., -79.)] {
        let world = base
            .at_resolution_blocking(lon, lat, 7., &budget, 16 << 20)
            .unwrap();
        assert!(
            world
                .ground
                .scenery
                .imagery_tiles()
                .all(|t| t.zoom <= COVER_ZOOM)
        );
    }
    for (spacing, limit) in [
        (7., 512 << 10),
        (7., 8 << 20),
        (7., 11 << 20),
        (500., 16 << 20),
    ] {
        let world = base
            .at_resolution_blocking(-94., 42., spacing, &budget, limit)
            .unwrap();
        assert!(world.ground.decoded_bytes <= limit);
        assert!(
            world
                .ground
                .scenery
                .imagery_tiles()
                .all(|t| t.zoom <= COVER_ZOOM)
        );
    }
}
