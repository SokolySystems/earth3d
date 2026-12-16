//! Compare fixed local solar elevations on a signed city pack across independent map loads.
use super::super::weather::conditions;
use super::*;

mod drapes;

const SIZE: [u32; 2] = [1280, 720];

#[derive(Clone, Copy)]
pub(super) struct Pose(pub(super) [f64; 5]);

impl Pose {
    pub(super) fn eye(self, ns: u64) -> ConformalFrameStamp {
        self.offset_eye(ns, 0.)
    }

    pub(super) fn offset_eye(self, ns: u64, lateral_m: f64) -> ConformalFrameStamp {
        let [lat, lon, msl, heading, pitch] = self.0;
        let undulation = egm96_undulation_m(lat.to_radians(), lon.to_radians());
        let geo = Geodetic::from_degrees(lat, lon, msl + undulation);
        let camera = VehicleState::level_flight(&geo, heading.to_radians(), 70.0);
        let mount = CameraMount::oblique(DVec3::Y * lateral_m, 0.0, pitch.to_radians(), 0.0);
        conformal_stamp_from_vehicle(
            SimInstant::from_nanos(ns),
            &camera,
            &mount,
            DVec3::ZERO,
            symmetric_frustum(58_f64.to_radians(), SIZE[0], SIZE[1], 1.0, 300_000.0).unwrap(),
            undulation,
        )
        .unwrap()
    }
}

fn capture(
    gpu: &HostGpu,
    pose: Pose,
    out: &Path,
    create: impl Fn() -> NativeScenery,
) -> (Value, Vec<u8>) {
    let mut map = create();
    let label = format!("{:?}", map.format()).to_ascii_lowercase();
    let mut report = json!({});
    let clear = SceneWeather::default();
    let mut frames = std::collections::BTreeMap::new();
    let mut tick = 0;
    for (id, light, weather) in [
        ("cold", Phase::Cold, clear),
        ("noon", Phase::Cold, clear),
        ("dusk", Phase::Dusk, clear),
        ("dusk-unlit", Phase::Dusk, clear),
        ("night", Phase::Night, clear),
        ("no-windows", Phase::Night, clear),
        ("no-streets", Phase::Night, clear),
        ("haze", Phase::Night, conditions(4500., 0.)),
        ("rain", Phase::Night, conditions(4500., 18.)),
        ("return", Phase::Night, clear),
        ("reload", Phase::Night, clear),
    ] {
        if id == "reload" {
            drop(map);
            map = create();
        }
        map.set_daylight(&light.sky_at(pose.0[0], pose.0[1]))
            .unwrap();
        map.set_window_lights(!matches!(id, "no-windows" | "dusk-unlit"));
        map.set_street_lights(!matches!(id, "no-streets" | "dusk-unlit"));
        let mut sample = air::observe(&mut map, gpu, weather, tick, |ns| pose.eye(ns));
        tick += 60;
        if matches!(id, "cold" | "reload") {
            tick = settle(&mut map, gpu, pose, tick, &mut sample);
        }
        image::save_buffer(
            out.join(format!("{label}-{id}.png")),
            &sample.pixels,
            SIZE[0],
            SIZE[1],
            image::ColorType::Rgba8,
        )
        .unwrap();
        report[id] = sample.data;
        frames.insert(id, sample.pixels);
    }
    for (key, a, b) in [
        ("twilight", "noon", "dusk"),
        ("darkening", "dusk", "night"),
        ("dusk_lights", "dusk", "dusk-unlit"),
        ("windows", "night", "no-windows"),
        ("streets", "night", "no-streets"),
        ("visibility", "night", "haze"),
        ("precipitation", "haze", "rain"),
        ("weather_drift", "night", "return"),
        ("reload_drift", "night", "reload"),
    ] {
        report["changed_pixels"][key] = json!(difference(&frames[a], &frames[b]));
    }
    (report, frames.remove("night").unwrap())
}

// Keep the fixed first-second timings even when a decoder is still busy.
// Daylight and reload comparisons require complete geometry on both sides.
fn settle(
    map: &mut NativeScenery,
    gpu: &HostGpu,
    pose: Pose,
    first: u64,
    sample: &mut Sample,
) -> u64 {
    let before = map.read_stats();
    let start = Instant::now();
    let mut peak = 0;
    let mut uploads = 0_u64;
    for tick in first..first + 240 {
        let ns = tick * 1_000_000_000 / 60;
        if !map
            .render_if_needed(
                Duration::from_nanos(ns),
                pose.eye(ns),
                None,
                Duration::from_millis(100),
            )
            .unwrap()
        {
            let after = map.read_stats();
            assert_eq!(after.failed, 0);
            let bytes = after.bytes.wrapping_sub(before.bytes);
            sample.data["settling"] = json!({
                "frames":tick-first,"us":start.elapsed().as_micros(),
                "reads":after.reads.wrapping_sub(before.reads), "bytes":bytes,
                "uploads":uploads, "peak_frame_upload_bytes":peak,
            });
            sample.data["through_idle_bytes"] =
                json!(sample.data["bytes"].as_u64().unwrap() + bytes);
            sample.pixels = map.read_rgba_blocking().unwrap();
            return tick.wrapping_add(1);
        }
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let bytes = map.frame_stats().upload_bytes;
        uploads = uploads.saturating_add(bytes);
        peak = peak.max(bytes);
    }
    panic!("city still loading after four additional simulated seconds")
}

fn verify_city(metrics: &Value) {
    let n = |key: &str| metrics["changed_pixels"][key].as_u64().unwrap();
    for id in [
        "twilight",
        "darkening",
        "dusk_lights",
        "windows",
        "streets",
        "visibility",
        "precipitation",
    ] {
        assert!(n(id) > 0, "{id}: {metrics}");
    }
    assert_eq!(n("weather_drift"), 0, "{metrics}");
    assert!(n("reload_drift") < 1000, "{metrics}");
    for phase in [
        "noon",
        "dusk",
        "dusk-unlit",
        "night",
        "no-windows",
        "no-streets",
        "haze",
        "rain",
        "return",
    ] {
        assert_eq!(metrics[phase]["reads"], 0, "{metrics}");
    }
    assert_eq!(
        metrics["cold"]["through_idle_bytes"],
        metrics["reload"]["through_idle_bytes"]
    );
    for phase in ["cold", "reload"] {
        assert!(metrics[phase]["bytes"].as_u64().unwrap() > 0, "{metrics}");
    }
}

#[test]
#[ignore = "requires a GPU and signed urban scenery with window and street lights"]
fn city_replay() {
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let name = std::env::var("SIMULATE_CITY_REGION").unwrap();
    let mut region = Region::open_blocking(&root, &trust, &name).unwrap();
    let near = std::env::var("SIMULATE_NEAR_MESH_DETAIL").as_deref() == Ok("1");
    region.set_near_mesh_detail(near);
    let pose = Pose(serde_json::from_str(&std::env::var("SIMULATE_CITY_POSE").unwrap()).unwrap());
    let [w, s, e, n] = region.map.verified().manifest().bounds;
    let [lat, lon, _, _, pitch] = pose.0;
    assert!((w..=e).contains(&lon) && (s..=n).contains(&lat) && (-90.0..=90.0).contains(&pitch));
    let gpu = host();
    let workers = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let (scenery, ground) = benchmark_ground(&region);
    let mut report = json!({"region":name,"near_mesh_detail":near,"pose":pose.0,"ground":ground,"viewport":SIZE,"frames_per_phase":60,
        "attribution":region.attribution(),"adapter":gpu.adapter.get_info().name,
        "release":region.release_id(),"tier":format!("{:?}",native_tier()),"formats":{}});
    let mut vector = None;
    for preferred in [BuildingFormat::Mvt, BuildingFormat::Mlt] {
        let options = NativeOptions {
            preferred,
            tier: native_tier(),
            budget: ReadBudget::new(2, 2 << 20).unwrap(),
        };
        if region.select_format(&options).unwrap() != preferred {
            continue;
        }
        let create = |limit| {
            region
                .native_scenery_with_budget(
                    gpu.clone(),
                    workers.handle().clone(),
                    SIZE,
                    scenery.clone(),
                    options.clone(),
                    limit,
                )
                .unwrap()
        };
        let (mut metrics, night) = capture(&gpu, pose, &out, || create(None));
        if std::env::var("SIMULATE_CHECK_DRAPES").as_deref() == Ok("1") {
            assert_eq!(ground["source"], "pmtiles");
            assert!(ground["imagery_tiles"].as_u64().unwrap() > 0);
            assert!(matches!(native_tier(), CockpitDeviceTier::Desktop));
            metrics["drapes"] = drapes::replay(create(None), &gpu, pose, &out, &scenery);
        }
        if std::env::var("SIMULATE_CHECK_CITY_PACING").as_deref() == Ok("1") {
            metrics["pacing"] =
                cities::pacing::region(&gpu, pose, &out, &region, &options.budget, create);
        }
        report["formats"][format!("{preferred:?}")] = metrics;
        if let Some(pixels) = vector.as_deref() {
            report["night_format_difference_pixels"] = json!(difference(pixels, &night));
        } else {
            vector = Some(night);
        }
    }
    if let Some(path) = std::env::var_os("SIMULATE_SKYLINE_REFERENCE") {
        compare_skyline(&mut report, &out, Path::new(&path));
    }
    std::fs::write(
        out.join("city.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    verify_formats(&report);
}

fn verify_formats(report: &Value) {
    assert!(report["formats"]["Mvt"].is_object());
    if std::env::var("SIMULATE_REQUIRE_MLT").as_deref() == Ok("1") {
        assert!(report["formats"]["Mlt"].is_object(), "MLT was not admitted");
    }
    for metrics in report["formats"].as_object().unwrap().values() {
        verify_city(metrics);
        if metrics["drapes"].is_object() {
            drapes::verify(&metrics["drapes"]);
        }
    }
}

// A matching camera catches missing distant blocks even when the paced
// and unpaced renderers agree on the same incomplete source covering.
fn compare_skyline(report: &mut Value, out: &Path, reference: &Path) {
    let original: Value =
        serde_json::from_slice(&std::fs::read(reference.join("city.json")).unwrap()).unwrap();
    for key in ["region", "viewport", "pose", "tier", "adapter"] {
        assert_eq!(original[key], report[key], "different {key}");
    }
    let old = &original["formats"]["Mlt"]["pacing"]["paced"];
    let new = &report["formats"]["Mlt"]["pacing"]["paced"];
    assert_eq!(old["zoom"], 15, "reference must pin complete z15 meshes");
    assert_eq!(new["source_zooms"], json!([15, 16]));
    let mut comparison = json!({"reference_release":original["release"]});
    for phase in ["day", "night"] {
        let name = format!("Mlt-paced-{phase}.png");
        let read = |dir: &Path| {
            let pixels = image::open(dir.join(&name)).unwrap().into_rgba8();
            assert_eq!(pixels.dimensions(), (SIZE[0], SIZE[1]));
            pixels
        };
        let delta = difference(&read(out), &read(reference));
        let total = (SIZE[0] * SIZE[1]) as usize;
        assert!(
            delta * 100 < total,
            "{phase}: {delta} changed pixels out of {total}"
        );
        comparison[phase] = json!({"changed_pixels":delta,"total_pixels":total,
            "reference_bytes":old[phase]["bytes"],"reference_reads":old[phase]["reads"],
            "reference_peak":old[phase]["peak"]});
    }
    report["skyline"] = comparison;
}
