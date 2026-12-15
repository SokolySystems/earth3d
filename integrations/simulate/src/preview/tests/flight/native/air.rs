//! Hold the camera, sun and geometry fixed across weather transitions.
use super::super::weather::conditions;
use super::*;

pub(super) fn observe(
    map: &mut NativeScenery,
    gpu: &HostGpu,
    mut air: SceneWeather,
    first: u64,
    eye: impl Fn(u64) -> ConformalFrameStamp,
) -> Sample {
    let before = map.read_stats();
    let mut times = vec![];
    let mut upload = 0_u64;
    let mut site_bytes = 0_u64;
    let mut peak_upload = 0;
    let mut peak = 0;
    for i in 0..60 {
        let ns = (first + i) * 1_000_000_000 / 60;
        air.frame.sim_time_s = i as f32 / 60.0;
        let stamp = eye(ns);
        let start = Instant::now();
        map.set_weather(air);
        map.render(Duration::from_nanos(ns), stamp).unwrap();
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        times.push(start.elapsed().as_micros());
        let stats = map.frame_stats();
        upload = upload.saturating_add(stats.upload_bytes);
        site_bytes = site_bytes.saturating_add(map.landmark_stats().upload_bytes);
        peak = peak.max(stats.draws);
        peak_upload = peak_upload.max(stats.upload_bytes);
    }
    let after = map.read_stats();
    let first_us = times[0];
    times.sort_unstable();
    assert_eq!(after.failed, 0);
    Sample {
        pixels: map.read_rgba_blocking().unwrap(),
        data: json!({"first_us":first_us,"p50_us":times[29],"p95_us":times[56],"max_us":times[59], "over_60hz":times.iter().filter(|t| **t>16_666).count(),"peak_draws":peak,"uploads":upload,"landmark_upload_bytes":site_bytes,"peak_frame_upload_bytes":peak_upload,
        "reads":after.reads.wrapping_sub(before.reads),"bytes":after.bytes.wrapping_sub(before.bytes)}),
    }
}

fn replay(map: &mut NativeScenery, gpu: &HostGpu, out: &Path) -> Value {
    let label = if map.format() == BuildingFormat::Mlt {
        "mlt"
    } else {
        "mvt"
    };
    map.set_daylight(&Phase::Night.sky()).unwrap();
    let mut report = json!({});
    let mut captures = vec![];
    let mut first = 0;
    for (id, air) in [
        ("clear", SceneWeather::default()),
        ("haze", conditions(4500., 0.)),
        ("rain", conditions(4500., 18.)),
        ("fog", conditions(600., 0.)),
        ("return", SceneWeather::default()),
    ] {
        let sample = observe(map, gpu, air, first, |ns| Phase::Night.eye(0, ns));
        first += 60;
        image::save_buffer(
            out.join(format!("{label}-air-{id}.png")),
            &sample.pixels,
            640,
            360,
            image::ColorType::Rgba8,
        )
        .unwrap();
        report[id] = sample.data;
        captures.push(sample.pixels);
    }
    report["haze_pixels"] = json!(difference(&captures[0], &captures[1]));
    report["rain_pixels"] = json!(difference(&captures[1], &captures[2]));
    report["dense_pixels"] = json!(difference(&captures[1], &captures[3]));
    report["drift"] = json!(difference(&captures[0], &captures[4]));
    report
}

#[test]
#[ignore = "requires a GPU and signed Midtown subscription"]
fn midtown_weather() {
    let gpu = host();
    let region = region();
    let workers = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let (scenery, ground) = benchmark_ground(&region);
    let mut report = json!({"ground":ground,"attribution":region.attribution(),"adapter":gpu.adapter.get_info().name,
        "release":region.release_id(),"tier":format!("{:?}",native_tier()),"formats":{}});
    for preferred in [BuildingFormat::Mvt, BuildingFormat::Mlt] {
        let options = NativeOptions {
            preferred,
            tier: native_tier(),
            budget: ReadBudget::new(2, 2 << 20).unwrap(),
        };
        if region.select_format(&options).unwrap() != preferred {
            continue;
        }
        let mut map = region
            .native_scenery(
                gpu.clone(),
                workers.handle().clone(),
                [640, 360],
                scenery.clone(),
                options,
            )
            .unwrap();
        report["formats"][format!("{preferred:?}")] = replay(&mut map, &gpu, &out);
    }
    std::fs::write(
        out.join("weather.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    assert!(report["formats"]["Mvt"].is_object());
    for metrics in report["formats"].as_object().unwrap().values() {
        assert!(metrics["haze_pixels"].as_u64().unwrap() > 1000, "{metrics}");
        assert!(metrics["rain_pixels"].as_u64().unwrap() > 10, "{metrics}");
        assert!(metrics["dense_pixels"].as_u64().unwrap() > 100, "{metrics}");
        assert_eq!(metrics["drift"], 0);
        for phase in ["haze", "rain", "fog", "return"] {
            assert_eq!(metrics[phase]["reads"], 0, "{metrics}");
            let cap = match phase {
                "rain" => 60 * 80,
                "return" => 0,
                _ => 80,
            };
            assert!(
                metrics[phase]["uploads"].as_u64().unwrap() <= cap,
                "{metrics}"
            );
        }
    }
}
