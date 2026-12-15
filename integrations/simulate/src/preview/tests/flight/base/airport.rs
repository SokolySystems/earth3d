//! Compare identical camera poses with only the host-supplied surface changing.
use super::*;
use sim_scenery::{AirportRecord, CatalogVerticalDatum, RunwayLightGroupLevels};

#[test]
#[ignore = "requires the signed Earth bundle and a GPU"]
fn airport_start() {
    let base = open_blocking();
    let gpu = host();
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let (_, field) = sim_scenery::builtin_airport_database()
        .by_code("KEWR")
        .unwrap();
    let (plain, a) = trial(&gpu, &base, field, &out, "plain", 16 << 20);
    let ground = a["rasters"].as_u64().unwrap();
    let (full, b) = trial(&gpu, &base, field, &out, "full", 16 << 20);
    let (small, c) = trial(&gpu, &base, field, &out, "runways", ground + (32 << 10));
    assert!(b["rasters"].as_u64().unwrap() > ground);
    assert_eq!(c["rasters"], ground);
    for info in [&b, &c] {
        assert_eq!(info["read"], a["read"]);
        assert!(info["geojson"].as_u64().unwrap() > 0);
    }
    let overview = difference(&plain, &full);
    let strips = difference(&plain, &small);
    let report = json!({"plain":a,"full":b,"runways":c,"overview_changed":overview,"runways_changed":strips});
    std::fs::write(
        out.join("kewr.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    // Check the three independent strips and the western apron separately.
    // A full-frame tint or one missing runway must not satisfy the comparison.
    for (x, y) in [(280, 99), (315, 187), (339, 187)] {
        assert!(patch(&plain, &small, x, y) > 20);
        assert!(patch(&plain, &full, x, y) > 20);
    }
    assert!(patch(&plain, &full, 219, 243) > 60);
    assert_eq!(patch(&plain, &small, 219, 243), 0);
    assert_eq!(patch(&plain, &full, 99, 92), 0);
    assert!(overview > strips * 2);
    let budget = ReadBudget::new(2, 512 << 10).unwrap();
    let minimal = base.airport_blocking("KEWR", &budget, ground).unwrap();
    assert_eq!(minimal.airport_bytes(), 0);
    assert!(!minimal.attribution().contains("OpenStreetMap"));
    assert!(matches!(
        base.airport_blocking("unknown", &budget, ground),
        Err(PreviewError::Airport(_))
    ));
}

fn trial(
    gpu: &HostGpu,
    base: &BaseEarth,
    field: &AirportRecord,
    out: &Path,
    name: &str,
    limit: u64,
) -> (Vec<u8>, Value) {
    let budget = ReadBudget::new(2, 512 << 10).unwrap();
    let (lat, lon) = (field.lat_deg, field.lon_deg);
    let start = Instant::now();
    let world = if name == "plain" {
        base.at_blocking(lon, lat, &budget, limit)
    } else {
        base.airport_blocking("KEWR", &budget, limit)
    }
    .unwrap();
    let load_us = start.elapsed().as_micros();
    let bytes = world.ground.decoded_bytes;
    assert!(bytes + world.airport_bytes() as u64 <= limit);
    let before = budget.stats();
    let start = Instant::now();
    let mut view = world
        .preview_with_budget(
            gpu.clone(),
            CockpitDeviceTier::Desktop,
            [640, 360],
            Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
            budget.clone(),
        )
        .unwrap();
    let setup_us = start.elapsed().as_micros();
    view.set_celestial(&Phase::Cold.sky_at(lat, lon));
    let sky = weather::conditions(90_000., 0.);
    let sample = weather::capture(&mut view, gpu, sky, |_| overview(lat, lon), 0);
    assert!(view.ground_settled());
    save(out, name, &sample.pixels);
    let mut info = json!({"budget":limit,"rasters":bytes,"geojson":world.airport_bytes(),"read":before.bytes,
        "load_us":load_us,"setup_us":setup_us,"overview":sample.data,"credits":world.attribution()});
    if name == "full" {
        assert!(world.attribution().contains("OpenStreetMap"));
        info["approach"] = approach(gpu, &mut view, field, out);
    }
    let after = budget.stats();
    assert_eq!(after.reads, before.reads);
    assert_eq!(after.failed, 0);
    (sample.pixels, info)
}

fn save(out: &Path, name: &str, pixels: &[u8]) {
    image::save_buffer(
        out.join(format!("kewr-{name}.png")),
        pixels,
        640,
        360,
        image::ColorType::Rgba8,
    )
    .unwrap();
}

pub(super) fn overview(lat: f64, lon: f64) -> ConformalFrameStamp {
    let geo = Geodetic::from_degrees(lat, lon, 4_200.);
    let vehicle = VehicleState::level_flight(&geo, 0., 120.);
    conformal_stamp_from_vehicle(
        SimInstant::START,
        &vehicle,
        &CameraMount::oblique(DVec3::ZERO, 0., -89_f64.to_radians(), 0.),
        DVec3::ZERO,
        symmetric_frustum(58_f64.to_radians(), 640, 360, 1., 600_000.).unwrap(),
        0.,
    )
    .unwrap()
}

fn approach(gpu: &HostGpu, view: &mut Preview, field: &AirportRecord, out: &Path) -> Value {
    let rwy = field
        .landing_runway("04L", CatalogVerticalDatum::OrthometricMslEgm96.into())
        .unwrap();
    let mut data = json!({});
    let mut dark = Vec::new();
    for (first, name, phase, levels) in [
        (60, "day", Phase::Cold, None),
        (120, "dark", Phase::Night, Some(RunwayLightGroupLevels::OFF)),
        (180, "night", Phase::Night, None),
    ] {
        view.set_celestial(&phase.sky_at(field.lat_deg, field.lon_deg));
        view.set_runway_lighting(Some(&rwy), levels);
        let sample = weather::capture(
            view,
            gpu,
            weather::conditions(90_000., 0.),
            |ns| weather::approach(&rwy, ns),
            first,
        );
        save(out, name, &sample.pixels);
        data[name] = sample.data;
        if name == "dark" {
            dark = sample.pixels;
        } else if name == "night" {
            let lights = difference(&dark, &sample.pixels);
            data["lit_pixels"] = json!(lights);
            assert!(lights > 20, "{lights}");
        }
    }
    data
}

fn patch(a: &[u8], b: &[u8], x: usize, y: usize) -> usize {
    (y - 10..y + 10)
        .map(|row| {
            let from = 4 * (640 * row + x - 10);
            difference(&a[from..from + 80], &b[from..from + 80])
        })
        .sum()
}
