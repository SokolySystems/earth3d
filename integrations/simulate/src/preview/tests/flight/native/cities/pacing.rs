//! Separate gains from smaller city tiles and paced reads at the same zoom.
use super::*;
use crate::SceneryBudget;

const LIMIT: SceneryBudget = SceneryBudget {
    resident_bytes: 1 << 30,
    reserved_bytes: 0,
    upload_bytes: 4 << 20,
    late_upload_reserve: 256 << 10,
    adaptive_drapes: false,
};

fn observe(map: &mut NativeScenery, gpu: &HostGpu, first: u64) -> Sample {
    let before = map.read_stats();
    let mut times = Vec::new();
    let mut frames = Vec::new();
    let mut peak = 0;
    let mut last_large = 0;
    let mut released = 0usize;
    for i in 0..60 {
        let ns = (first + i) * 1_000_000_000 / 60;
        let stamp = MIDTOWN.eye(ns);
        let start = Instant::now();
        map.render(Duration::from_nanos(ns), stamp).unwrap();
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        times.push(start.elapsed().as_micros());
        let a = map.city_admission().unwrap();
        let bytes = map.frame_stats().upload_bytes;
        peak = peak.max(bytes);
        if bytes > 65536 {
            last_large = i + 1;
        }
        if let Some(stats) = map.scenery_stats() {
            assert_eq!(stats.upload_bytes, bytes);
            assert!(
                a.estimated_bytes <= LIMIT.upload_bytes - LIMIT.late_upload_reserve
                    || (a.oversized && a.released == 1)
            );
        }
        released = released.saturating_add(a.released);
        frames.push(json!({"us":times.last(),"writes":bytes,"released":a.released,
            "waiting":a.waiting,"estimated":a.estimated_bytes,"oversized":a.oversized,"recovery":a.recovery,"spacing":a.spacing}));
    }
    let admission = map.city_admission().unwrap();
    assert_eq!(admission.waiting, 0);
    let after = map.read_stats();
    assert_eq!(after.failed, 0);
    let elapsed: u128 = times.iter().take(last_large as usize).sum();
    times.sort_unstable();
    Sample {
        pixels: map.read_rgba_blocking().unwrap(),
        data: json!({
            "payload":admission.payload_bytes,"metadata":admission.metadata_bytes,"frames":frames,"p95_us":times[56],"peak":peak,"released":released,
            "last_large_frame":last_large,"through_last_large_us":elapsed,
            "reads":after.reads-before.reads,"bytes":after.bytes-before.bytes
        }),
    }
}

#[test]
#[ignore = "requires a GPU and signed NYC–Boston ground, Midtown and LaGuardia subscriptions"]
fn route_city_admission() {
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let library = Library::new(&root, &trust);
    let flight = demonstration();
    let report =
        crate::flight_resources_blocking(&library, &flight, Options::default(), Source::Installed)
            .unwrap();
    let workers = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let gpu = host();
    let reads = ReadBudget::new(2, 512 << 10).unwrap();
    let RouteScenery { ground, cities, .. } =
        RouteScenery::open_blocking(&library, &report, &flight, &reads, 64 << 20, None).unwrap();
    let cities = cities.unwrap();
    for preferred in [BuildingFormat::Mvt, BuildingFormat::Mlt] {
        if preferred == BuildingFormat::Mlt && !cfg!(feature = "mlt") {
            continue;
        }
        let mut result =
            json!({"gpu":gpu.adapter.get_info().name,"attribution":cities.attribution()});
        let mut reference = Vec::new();
        for mode in ["base", "split", "paced"] {
            let options = NativeOptions {
                preferred,
                tier: CockpitDeviceTier::Desktop,
                budget: ReadBudget::new(2, 2 << 20).unwrap(),
            };
            let mut map = cities
                .native_scenery_with_budget(
                    gpu.clone(),
                    workers.handle().clone(),
                    SIZE,
                    ground.scenery.clone(),
                    options,
                    (mode != "base").then_some(LIMIT),
                )
                .unwrap();
            if mode == "split" {
                map.set_scenery_budget(None);
            }
            assert_eq!(map.format(), preferred);
            result[mode]["zoom"] = json!(map.pinned_building_zoom());
            if mode != "base" {
                assert_eq!(map.pinned_building_zoom(), Some(15));
            }
            for (index, (name, light)) in [("day", Phase::Cold), ("night", Phase::Night)]
                .into_iter()
                .enumerate()
            {
                map.set_daylight(&light.sky_at(MIDTOWN.0[0], MIDTOWN.0[1]))
                    .unwrap();
                let sample = observe(&mut map, &gpu, index as u64 * 60);
                image::save_buffer(
                    out.join(format!("{preferred:?}-{mode}-{name}.png")),
                    &sample.pixels,
                    SIZE[0],
                    SIZE[1],
                    image::ColorType::Rgba8,
                )
                .unwrap();
                result[mode][name] = sample.data;
                if mode == "split" {
                    reference.push(sample.pixels);
                } else if mode == "paced" {
                    result[mode][name]["changed"] =
                        json!(difference(&reference[index], &sample.pixels));
                }
            }
        }
        save_and_verify(&out, preferred, &result);
    }
}

fn save_and_verify(out: &Path, preferred: BuildingFormat, result: &Value) {
    std::fs::write(
        out.join(format!("{preferred:?}.json")),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
    assert!(result["paced"]["day"]["released"].as_u64().unwrap() > 0);
    for name in ["day", "night"] {
        assert!(result["paced"][name]["changed"].as_u64().unwrap() < 1000);
        assert_eq!(
            result["paced"][name]["payload"],
            result["split"][name]["payload"]
        );
    }
    assert_eq!(result["paced"]["night"]["reads"], 0);
    for key in ["split", "paced"] {
        let day = &result[key]["day"];
        assert_eq!(
            day["bytes"].as_u64().unwrap(),
            day["payload"].as_u64().unwrap() + day["metadata"].as_u64().unwrap()
        );
    }
}
