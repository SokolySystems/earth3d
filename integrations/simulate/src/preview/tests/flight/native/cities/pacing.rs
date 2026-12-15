//! Separate gains from smaller city tiles and paced reads at the same zoom.
use super::*;
mod ranges;
use crate::SceneryBudget;
use std::num::NonZeroU64;

pub(in super::super) const LIMIT: SceneryBudget = SceneryBudget {
    resident_bytes: 1 << 30,
    reserved_bytes: 0,
    upload_bytes: 4 << 20,
    late_upload_reserve: 256 << 10,
    adaptive_drapes: false,
};

fn observe(map: &mut NativeScenery, gpu: &HostGpu, pose: Pose, first: u64, settle: bool) -> Sample {
    let before = map.read_stats();
    let mut times = Vec::new();
    let mut frames = Vec::new();
    let mut peak = 0;
    let mut last_large = 0;
    let mut released = 0usize;
    let max_frames = if settle { 3600 } else { 60 };
    for i in 0..max_frames {
        let ns = (first + i) * 1_000_000_000 / 60;
        let stamp = pose.eye(ns);
        let start = Instant::now();
        let time = Duration::from_nanos(ns);
        if i < 60 {
            map.render(time, stamp).unwrap();
        } else if !map
            .render_if_needed(time, stamp, None, Duration::from_millis(100))
            .unwrap()
        {
            break;
        }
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
            "payload_bytes":a.released_bytes,"rate_limited":a.rate_limited,
            "waiting":a.waiting,"estimated":a.estimated_bytes,"oversized":a.oversized,"recovery":a.recovery,"spacing":a.spacing}));
    }
    let admission = map.city_admission().unwrap();
    assert_eq!(admission.waiting, 0);
    let after = map.read_stats();
    assert_eq!(after.failed, 0);
    let elapsed: u128 = times.iter().take(last_large as usize).sum();
    // Keep the first-second percentile comparable even on a slow worker.
    // Charge late payloads to startup until a static view can reuse a frame.
    assert!(
        !settle || times.len() < max_frames as usize,
        "city never became idle"
    );
    times[..60].sort_unstable();
    Sample {
        pixels: map.read_rgba_blocking().unwrap(),
        data: json!({
            "payload":admission.payload_bytes,"metadata":admission.metadata_bytes,"frames":frames,"p50_us":times[29],"p95_us":times[56],"p99_us":times[59],"peak":peak,"released":released,
            "submitted_frames":times.len(),"over_60hz":times[..60].iter().filter(|&&t| t > 16_666).count(),"last_large_frame":last_large,"through_last_large_us":elapsed,
            "reads":after.reads-before.reads,"bytes":after.bytes-before.bytes
        }),
    }
}

#[test]
#[ignore = "requires a GPU and signed NYC–Boston ground, Midtown and LaGuardia subscriptions"]
fn route_city_admission() {
    let (out, workers, gpu, ground, cities) = fixture();
    for preferred in [BuildingFormat::Mvt, BuildingFormat::Mlt] {
        if preferred == BuildingFormat::Mlt && !cfg!(feature = "mlt") {
            continue;
        }
        let mut result =
            json!({"gpu":gpu.adapter.get_info().name,"attribution":cities.attribution()});
        let mut reference: Vec<Vec<u8>> = Vec::new();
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
                let sample = observe(&mut map, &gpu, MIDTOWN, index as u64 * 60, false);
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

pub(in super::super) fn configured_rate() -> Option<NonZeroU64> {
    std::env::var("SIMULATE_CITY_KBPS").ok().map(|v| {
        let kbps = v.parse::<NonZeroU64>().unwrap();
        kbps.checked_mul(NonZeroU64::new(125).unwrap()).unwrap()
    })
}

// Mount independent loaders to measure cold metadata, tile reads and coverage.
// Compare queue effects only at matching zooms. Report cross-zoom changes separately.
pub(in super::super) fn region(
    gpu: &HostGpu,
    pose: Pose,
    out: &Path,
    region: &Region,
    budget: &ReadBudget,
    create: impl Fn(Option<SceneryBudget>) -> NativeScenery,
) -> Value {
    let rate = configured_rate();
    let mut result = json!({"upload_target_bytes": LIMIT.upload_bytes,"bytes_per_second":rate});
    let mut reference: Vec<Vec<u8>> = Vec::new();
    let mut smaller: Vec<Vec<u8>> = Vec::new();
    let ledger = ranges::Ledger::watch(budget);
    for mode in ["base", "split", "paced"] {
        let mut map = create((mode != "base").then_some(LIMIT));
        result[mode]["zoom"] = json!(map.pinned_building_zoom());
        result[mode]["source_zooms"] = json!(map.building_zoom_range());
        if mode == "split" {
            map.set_scenery_budget(None);
        }
        if mode == "paced" {
            assert!(map.set_city_streaming(crate::CityStreaming {
                prioritize_view: true,
                bytes_per_second: rate,
            }));
        }
        for (i, (period, light)) in [("day", Phase::Cold), ("night", Phase::Night)]
            .into_iter()
            .enumerate()
        {
            map.set_daylight(&light.sky_at(pose.0[0], pose.0[1]))
                .unwrap();
            let first = if i == 0 {
                0
            } else {
                result[mode]["day"]["submitted_frames"].as_u64().unwrap() + 1
            };
            let sample = observe(&mut map, gpu, pose, first, i == 0);
            let metrics = &mut result[mode][period];
            *metrics = sample.data;
            if mode != "base" {
                metrics["base_delta"] = json!(difference(&reference[i], &sample.pixels));
            }
            match mode {
                "base" => reference.push(sample.pixels),
                "split" => smaller.push(sample.pixels),
                _ => {
                    let name = format!("{:?}-paced-{period}.png", map.format());
                    verify_paced(metrics, &smaller[i], &sample.pixels, &out.join(name));
                }
            }
        }
        result[mode]["ranges"] = ledger.finish_blocking(region, &result[mode]["day"]);
        let day = &result[mode]["day"];
        assert!(day["payload"].as_u64().unwrap() > 0);
        assert_eq!(
            day["bytes"].as_u64().unwrap(),
            day["payload"].as_u64().unwrap() + day["metadata"].as_u64().unwrap()
        );
        assert_eq!(
            result[mode]["night"]["reads"],
            0,
            "{mode} {:?}",
            map.format()
        );
        assert_eq!(day["released"] != 0, mode == "paced");
    }
    if let Some(rate) = rate {
        verify_rate(&result["paced"]["day"], rate.get());
    }
    assert_eq!(result["split"]["zoom"], result["paced"]["zoom"]);
    assert_eq!(
        result["split"]["day"]["bytes"],
        result["paced"]["day"]["bytes"]
    );
    result
}

fn verify_rate(day: &Value, rate: u64) {
    let mut delivered = 0;
    for (tick, frame) in day["frames"].as_array().unwrap().iter().enumerate() {
        delivered += frame["payload_bytes"].as_u64().unwrap();
        let allowed = u128::from(rate) * (15 + tick as u128) / 60;
        assert!(u128::from(delivered) <= allowed, "rate exceeded at {tick}");
    }
    assert_eq!(day["payload"], delivered);
}

fn verify_paced(metrics: &mut Value, split: &[u8], paced: &[u8], path: &Path) {
    image::save_buffer(path, paced, SIZE[0], SIZE[1], image::ColorType::Rgba8).unwrap();
    let delta = difference(split, paced);
    metrics["changed_pixels"] = json!(delta);
    metrics["exact_delta"] = json!(
        split
            .as_chunks::<4>()
            .0
            .iter()
            .zip(paced.as_chunks::<4>().0)
            .filter(|(a, b)| a != b)
            .count()
    );
    assert!(delta < 1000, "{path:?} changed {delta} pixels");
}
