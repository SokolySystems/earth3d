//! Compare the resident visual DEM with the simulator's independent runway profiles.
use super::*;
use sim_geo::{ecef_to_geodetic, geodetic_to_ecef};
use sim_scenery::{AirportRecord, CatalogVerticalDatum, RunwayDatum, RunwaySurfaceKind};

fn errors(catalog: &CatalogScenery, field: &AirportRecord, datum: &RunwayDatum) -> Value {
    let mut samples = Vec::new();
    for runway in &field.runways {
        if runway.surface == RunwaySurfaceKind::Water {
            continue;
        }
        let [first, last] = &runway.ends;
        let xyz = |lat, lon| geodetic_to_ecef(&Geodetic::from_degrees(lat, lon, 0.));
        let a = xyz(first.lat_deg, first.lon_deg);
        let b = xyz(last.lat_deg, last.lon_deg);
        for i in 0..=40 {
            let point = ecef_to_geodetic(a.lerp(b, f64::from(i) / 40.));
            if let Some((target, weight)) = datum.height_and_weight(&point)
                && weight == 1.
            {
                let h = catalog.ground_height_m(&point).unwrap().unwrap();
                samples.push((target - h).abs());
            }
        }
    }
    assert!(!samples.is_empty());
    samples.sort_by(f64::total_cmp);
    json!({"samples":samples.len(),"max":samples.last(),"median":samples[samples.len()/2],"p95":samples[samples.len()*95/100]})
}

#[test]
#[ignore = "requires the signed Earth bundle"]
fn airport_relief() {
    let base = open_blocking();
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let db = sim_scenery::builtin_airport_database();
    let datum = RunwayDatum::builtin();
    let mut report = json!({});
    for code in [
        "KEWR", "KJFK", "KDEN", "KASE", "LOWI", "NZQN", "ENSB", "KLGA",
    ] {
        let (_, field) = db.by_code(code).unwrap();
        let budget = ReadBudget::new(2, 512 << 10).unwrap();
        let plain = base
            .at_blocking(field.lon_deg, field.lat_deg, &budget, 16 << 20)
            .unwrap();
        assert_eq!(
            plain.ground.scenery.vertical_datum(),
            CatalogVerticalDatum::OrthometricMslEgm96
        );
        let reads = budget.stats();
        let start = Instant::now();
        let world = base
            .airport_with_datum_blocking(code, &budget, 16 << 20, &datum)
            .unwrap();
        let load_us = start.elapsed().as_micros();
        let before = errors(&plain.ground.scenery, field, &datum);
        let after = errors(&world.ground.scenery, field, &datum);
        let bytes = world.ground.decoded_bytes + world.airport_bytes() as u64;
        let zoom = world
            .ground
            .scenery
            .elevation_tiles()
            .map(|t| t.zoom)
            .max()
            .unwrap();
        assert_eq!(reads.bytes * 2, budget.stats().bytes);
        assert_eq!(budget.stats().failed, 0);
        assert!(bytes <= 16 << 20 && zoom >= 11);
        assert_eq!(before["samples"], after["samples"]);
        assert!(after["max"].as_f64().unwrap() < 0.25, "{code} {after}");
        assert!(after["p95"].as_f64().unwrap() < before["p95"].as_f64().unwrap());
        report[code] = json!({"load_us":load_us,"before":before,"after":after,
            "bytes":bytes,"read_bytes":reads.bytes,"zoom":zoom});
    }
    std::fs::write(
        out.join("relief.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
}

#[test]
#[ignore = "requires the signed Earth bundle and a GPU"]
fn mountain_approach() {
    let base = open_blocking();
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let gpu = host();
    let datum = RunwayDatum::builtin();
    let mut results = json!({});
    for (code, end) in [
        ("LOWI", "08"),
        ("LOWI", "26"),
        ("KASE", "15"),
        ("NZQN", "05"),
    ] {
        let (_, field) = sim_scenery::builtin_airport_database()
            .by_code(code)
            .unwrap();
        let rwy = field
            .landing_runway(end, CatalogVerticalDatum::OrthometricMslEgm96.into())
            .unwrap();
        let mut reference = None;
        let id = format!("{code}-{end}");
        let budget = ReadBudget::new(2, 512 << 10).unwrap();
        let bytes = base
            .at_blocking(field.lon_deg, field.lat_deg, &budget, 16 << 20)
            .unwrap()
            .ground
            .decoded_bytes;
        for (name, limit) in [("coarse", bytes + (128 << 10)), ("graded", 16 << 20)] {
            let world = base
                .airport_with_datum_blocking(code, &budget, limit, &datum)
                .unwrap();
            assert!(world.airport_bytes() > 0);
            assert_eq!(world.ground.decoded_bytes > bytes, name == "graded");
            let sample = capture(&world, &gpu, field, &rwy, budget.clone());
            assert_eq!(sample.data["bytes"], 0);
            results[&id][name] = sample.data;
            image::save_buffer(
                out.join(format!("{id}-{name}.png")),
                &sample.pixels,
                640,
                360,
                image::ColorType::Rgba8,
            )
            .unwrap();
            if let Some(pixels) = reference.as_deref() {
                let changed = difference(pixels, &sample.pixels);
                let visible = pavement_rows(&sample.pixels);
                assert!(
                    visible >= 6 && changed > 200,
                    "{id} {visible} rows, {changed} changed"
                );
                results[&id]["changed"] = json!(changed);
                results[&id]["pavement_rows"] = json!(visible);
            } else {
                reference = Some(sample.pixels);
            }
        }
    }
    std::fs::write(
        out.join("approach.json"),
        serde_json::to_vec_pretty(&results).unwrap(),
    )
    .unwrap();
}

// At the fixed approach pose the blue-grey pavement between the two grass
// verges must be visible. An occluding ridge also changes many pixels.
fn pavement_rows(pixels: &[u8]) -> usize {
    (165..179)
        .filter(|&y| {
            let chroma = |x: usize| {
                let i = (640 * y + x) * 4;
                i16::from(pixels[i + 2]) - i16::from(pixels[i])
            };
            let centre = (315..325).filter(|&x| chroma(x) > 2).count();
            centre >= 3 && chroma(300) < -5 && chroma(340) < -5
        })
        .count()
}

fn capture(
    world: &RouteScenery,
    gpu: &HostGpu,
    field: &AirportRecord,
    rwy: &sim_scenery::LandingRunwayGeometry,
    budget: ReadBudget,
) -> weather::Sample {
    let mut view = world
        .preview_with_budget(
            gpu.clone(),
            CockpitDeviceTier::Desktop,
            [640, 360],
            Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
            budget,
        )
        .unwrap();
    view.set_runway_lighting(Some(rwy), None);
    view.set_celestial(&Phase::Cold.sky_at(field.lat_deg, field.lon_deg));
    weather::capture(
        &mut view,
        gpu,
        weather::conditions(90_000., 0.),
        |ns| weather::approach(rwy, ns),
        0,
    )
}
