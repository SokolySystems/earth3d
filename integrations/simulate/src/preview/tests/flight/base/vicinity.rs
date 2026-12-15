//! Exercise the installed ground-only and city paths under the same airport budget.
use super::*;
use sim_scenery::{CatalogVerticalDatum, RunwayDatum};

fn library() -> Library {
    let path = |key| PathBuf::from(std::env::var_os(key).unwrap());
    Library::new(
        &path("SIMULATE_EARTH3D_ROOT"),
        &path("SIMULATE_EARTH3D_TRUST"),
    )
}

#[test]
#[ignore = "requires the signed Earth bundle, NYC–Boston library and a GPU"]
fn airport_with_installed_photos() {
    let base = open_blocking();
    let lib = library();
    let empty = tempfile::tempdir().unwrap();
    let offline = Library::new(empty.path(), empty.path());
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let gpu = host();
    let datum = RunwayDatum::builtin();
    let mut report = json!({});
    for (code, end) in [("KLGA", "22"), ("KBOS", "04R")] {
        let (_, field) = sim_scenery::builtin_airport_database()
            .by_code(code)
            .unwrap();
        let mut baseline = None;
        for (name, library, limit) in [
            ("base", &offline, 16),
            ("light", &lib, 8),
            ("local", &lib, 16),
            ("detail", &lib, 32),
        ] {
            let budget = ReadBudget::new(2, 512 << 10).unwrap();
            let start = Instant::now();
            let world = base
                .airport_in_library_blocking(library, code, &budget, limit << 20, &datum)
                .unwrap();
            let load_us = start.elapsed().as_micros();
            let before = budget.stats();
            let mut data = snapshot(&world, load_us, limit, before.bytes);
            let id = format!("{code}-{name}");
            let overview = render(&gpu, &world, field, end, &budget, &out.join(&id), &mut data);
            if let Some(b) = baseline.as_deref() {
                let changed = difference(b, &overview);
                assert!(changed > 100_000, "{code} {name} {changed}");
                data["changed"] = json!(changed);
            } else {
                baseline = Some(overview);
            }
            let cities = code == "KLGA" && name != "base";
            assert_eq!(world.cities.is_some(), cities);
            assert_eq!(
                data["night"]["street_instances"].as_u64().unwrap() > 0,
                cities
            );
            assert_eq!(data["day"]["street_instances"], 0);
            assert!(world.airport_bytes() > 0 && world.attribution().contains("Flightbag"));
            assert_eq!(world.attribution().contains("Orthoimagery"), name != "base");
            assert_eq!(data["imagery"]["12"].is_number(), name != "base");
            assert_eq!(data["dem"], 14);
            if limit >= 16 {
                assert_eq!(data["imagery"]["15"].is_number(), name != "base");
            }
            assert_eq!(budget.stats().reads > before.reads, cities);
            assert_eq!(budget.stats().failed, 0);
            data["render_reads"] = json!(budget.stats().reads - before.reads);
            report[code][name] = data;
        }
    }
    assert_eq!(std::fs::read_dir(empty.path()).unwrap().count(), 0);
    std::fs::write(
        out.join("vicinity.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
}

fn render(
    gpu: &HostGpu,
    world: &RouteScenery,
    field: &sim_scenery::AirportRecord,
    end: &str,
    budget: &ReadBudget,
    prefix: &Path,
    data: &mut Value,
) -> Vec<u8> {
    let mut view = world
        .preview_with_budget(
            gpu.clone(),
            CockpitDeviceTier::Desktop,
            [640, 360],
            Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
            budget.clone(),
        )
        .unwrap();
    let sky = weather::conditions(90_000., 0.);
    view.set_celestial(&Phase::Cold.sky_at(field.lat_deg, field.lon_deg));
    let overview = weather::capture(
        &mut view,
        gpu,
        sky,
        |_| airport::overview(field.lat_deg, field.lon_deg),
        0,
    );
    let save = |label: &str, pixels: &[u8]| {
        image::save_buffer(
            prefix.with_extension(format!("{label}.png")),
            pixels,
            640,
            360,
            image::ColorType::Rgba8,
        )
        .unwrap();
    };
    save("overview", &overview.pixels);
    data["overview"] = overview.data;
    let rwy = field
        .landing_runway(end, CatalogVerticalDatum::OrthometricMslEgm96.into())
        .unwrap();
    view.set_runway_lighting(Some(&rwy), None);
    for (phase, label, time) in [(Phase::Cold, "day", 60), (Phase::Night, "night", 120)] {
        view.set_celestial(&phase.sky_at(field.lat_deg, field.lon_deg));
        let sample = weather::capture(&mut view, gpu, sky, |ns| weather::approach(&rwy, ns), time);
        save(label, &sample.pixels);
        data[label] = sample.data;
    }
    data["street_bytes"] = json!(view.street_payload_bytes());
    overview.pixels
}

#[test]
#[ignore = "requires the signed Earth bundle, nyc-laguardia and a GPU"]
fn a_tight_view_budget_keeps_airport_imagery_without_urban_draws() {
    let base = open_blocking();
    let lib = library();
    let gpu = host();
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let world = base
        .airport_in_library_blocking(
            &lib,
            "KLGA",
            &ReadBudget::new(2, 512 << 10).unwrap(),
            16 << 20,
            &RunwayDatum::builtin(),
        )
        .unwrap();
    let runway = sim_scenery::builtin_airport_database()
        .by_code("KLGA")
        .unwrap()
        .1
        .landing_runway("04", CatalogVerticalDatum::OrthometricMslEgm96.into())
        .unwrap();
    let mut views = Vec::new();
    let mut data = json!({});
    for (name, limit) in [("field", 1), ("city", 512 << 10)] {
        let budget = ReadBudget::new(2, limit).unwrap();
        let mut view = world
            .preview_with_budget(
                gpu.clone(),
                CockpitDeviceTier::Desktop,
                [640, 360],
                Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
                budget.clone(),
            )
            .unwrap();
        view.set_runway_lighting(Some(&runway), None);
        let sky = weather::conditions(90_000., 0.);
        for (phase, label, time) in [(Phase::Cold, "day", 0), (Phase::Night, "night", 60)] {
            view.set_celestial(&phase.sky_at(40.761, -73.88));
            let sample = weather::capture(&mut view, &gpu, sky, |_| queens(), time);
            image::save_buffer(
                out.join(format!("Queens-{name}-{label}.png")),
                &sample.pixels,
                640,
                360,
                image::ColorType::Rgba8,
            )
            .unwrap();
            data[name][label] = sample.data;
            views.push(sample.pixels);
        }
        assert_eq!(budget.stats().reads > 0, name == "city");
        assert_eq!(budget.stats().failed, 0);
    }
    let day = difference(&views[0], &views[2]);
    let night = difference(&views[1], &views[3]);
    assert!(day > 10_000 && night > 500);
    assert_eq!(data["field"]["night"]["street_instances"], 0);
    assert!(data["city"]["night"]["street_instances"].as_u64().unwrap() > 0);
    assert_eq!(data["city"]["night"]["bytes"], 0);
    data["day_changed"] = json!(day);
    data["night_changed"] = json!(night);
    std::fs::write(
        out.join("queens.json"),
        serde_json::to_vec_pretty(&data).unwrap(),
    )
    .unwrap();
}

fn queens() -> ConformalFrameStamp {
    let lat = 40.762f64;
    let lon = -73.88f64;
    let undulation = egm96_undulation_m(lat.to_radians(), lon.to_radians());
    let geo = Geodetic::from_degrees(lat, lon, 300. + undulation);
    let vehicle = VehicleState::level_flight(&geo, 0., 70.);
    conformal_stamp_from_vehicle(
        SimInstant::START,
        &vehicle,
        &CameraMount::oblique(DVec3::ZERO, 0., -18_f64.to_radians(), 0.),
        DVec3::ZERO,
        symmetric_frustum(56_f64.to_radians(), 640, 360, 1., 300_000.).unwrap(),
        undulation,
    )
    .unwrap()
}

fn snapshot(world: &RouteScenery, load_us: u128, limit: u64, read: u64) -> Value {
    let bytes = world.ground.decoded_bytes + world.airport_bytes() as u64;
    assert!(bytes <= limit << 20);
    let mut levels = json!({});
    for id in world.ground.scenery.imagery_tiles() {
        let z = id.zoom.to_string();
        levels[&z] = json!(levels[&z].as_u64().unwrap_or(0) + 1);
    }
    let dem = world
        .ground
        .scenery
        .elevation_tiles()
        .map(|id| id.zoom)
        .max()
        .unwrap();
    let rasters = world.ground.scenery.elevation_tiles().count()
        + world.ground.scenery.imagery_tiles().count();
    assert_eq!(
        world.ground.decoded_bytes,
        rasters as u64 * ground::TILE_BYTES
    );
    json!({"dem":dem,"load_us":load_us,"bytes":bytes,"imagery":levels,"read":read,"cities":world.cities.is_some(),
        "airport_bytes":world.airport_bytes(),"attribution":world.attribution()})
}

#[test]
#[ignore = "requires the signed Earth bundle and installed NYC–Boston subscriptions"]
fn airport_rejects_missing_publisher_trust_before_tile_reads() {
    let base = open_blocking();
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let empty = tempfile::tempdir().unwrap();
    let lib = Library::new(&root, empty.path());
    let budget = ReadBudget::new(2, 512 << 10).unwrap();
    let result =
        base.airport_in_library_blocking(&lib, "KLGA", &budget, 16 << 20, &RunwayDatum::builtin());
    assert!(matches!(result, Err(PreviewError::Subscription(_))));
    assert_eq!(budget.stats().reads, 0);
}
