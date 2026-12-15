//! A turn during cold loading, a jump to Queens, then a return to Midtown.
//! Presentation time drives credit. GPU waits and readbacks do not earn it.
mod downloads;
use super::*;
use crate::CityStreaming;
use std::num::NonZeroU64;

const RATE: u64 = 1536 << 10;
const SPAN: u64 = 150;

fn pose(i: u64) -> Pose {
    if i >= 30 + SPAN {
        return MIDTOWN;
    }
    if i >= 30 {
        return QUEENS;
    }
    let mut eye = MIDTOWN;
    eye.0[0] += i as f64 * 70. / (60. * 111_320.);
    eye.0[3] += i as f64 * 3.;
    eye
}

fn render(map: &mut NativeScenery, gpu: &HostGpu, i: u64) -> Value {
    let ns = i * 1_000_000_000 / 60;
    let eye = pose(i).eye(ns);
    let start = Instant::now();
    map.render(Duration::from_nanos(ns), eye).unwrap();
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let us = start.elapsed().as_micros();
    let a = map.city_admission().unwrap();
    json!({"us":us,"released":a.released_bytes,"waiting":a.waiting,
      "spacing":a.spacing,"promoted":a.promoted,"cancelled":a.cancelled,"limited":a.rate_limited,
      "payload":a.payload_bytes,"metadata":a.metadata_bytes,
      "writes":map.frame_stats().upload_bytes,"read":map.read_stats().bytes})
}

fn capture(
    map: &mut NativeScenery,
    gpu: &HostGpu,
    dir: &Path,
    mode: &str,
) -> (Value, Vec<Vec<u8>>) {
    map.set_daylight(&Phase::Night.sky_at(MIDTOWN.0[0], MIDTOWN.0[1]))
        .unwrap();
    let mut frames = vec![];
    let mut total = 0;
    for i in 0..30 {
        let frame = render(map, gpu, i);
        total += frame["released"].as_u64().unwrap();
        frames.push(frame);
    }
    let mut checkpoints = json!({});
    let mut final_views = vec![];
    for (start, place) in [(30, "queens"), (30 + SPAN, "return")] {
        let mut captures = vec![];
        for t in 0..SPAN - 1 {
            let frame = render(map, gpu, start + t);
            total += frame["released"].as_u64().unwrap();
            if mode != "unlimited" {
                assert!(total <= RATE / 4 + (start + t) * RATE / 60);
            }
            frames.push(frame);
            if matches!(t, 14 | 29 | 44 | 59 | 89 | 119) {
                captures.push((t + 1, map.read_rgba_blocking().unwrap()));
            }
        }
        let last = map.read_rgba_blocking().unwrap();
        image::save_buffer(
            dir.join(format!("{mode}-{place}.png")),
            &last,
            SIZE[0],
            SIZE[1],
            image::ColorType::Rgba8,
        )
        .unwrap();
        for (t, pixels) in captures {
            checkpoints[place][t.to_string()] = json!(difference(&last, &pixels));
        }
        map.set_street_lights(false);
        let probe = render(map, gpu, start + SPAN - 1);
        assert_eq!(probe["released"], 0);
        frames.push(probe);
        let unlit = map.read_rgba_blocking().unwrap();
        checkpoints[place]["lamps"] = json!(difference(&last, &unlit));
        map.set_street_lights(true);
        final_views.extend([last, unlit]);
    }
    let stats = map.read_stats();
    assert_eq!(stats.failed, 0);
    let data =
        json!({"archive":summary(stats),"frames":frames,"changes":checkpoints,"total":total});
    (data, final_views)
}

#[test]
#[ignore = "requires a GPU and signed NYC–Boston ground, Midtown and LaGuardia subscriptions"]
fn route_city_motion() {
    let (out, workers, gpu, ground, cities) = fixture();
    let mut results = vec![];
    for preferred in [BuildingFormat::Mvt, BuildingFormat::Mlt] {
        if !cfg!(feature = "mlt") && preferred == BuildingFormat::Mlt {
            continue;
        }
        let dir = out.join(format!("{preferred:?}"));
        std::fs::create_dir_all(&dir).unwrap();
        let mut result = json!({"gpu":gpu.adapter.get_info().name,"attribution":cities.attribution(),"rate":RATE});
        let mut reference = vec![];
        for mode in ["unlimited", "fifo", "focus"] {
            let options = NativeOptions {
                tier: CockpitDeviceTier::Desktop,
                preferred,
                budget: ReadBudget::new(2, 2 << 20).unwrap(),
            };
            let mut map = cities
                .native_scenery_with_budget(
                    gpu.clone(),
                    workers.handle().clone(),
                    SIZE,
                    ground.scenery.clone(),
                    options,
                    Some(pacing::LIMIT),
                )
                .unwrap();
            assert_eq!(map.format(), preferred);
            assert!(map.set_city_streaming(CityStreaming {
                bytes_per_second: NonZeroU64::new(RATE).filter(|_| mode != "unlimited"),
                prioritize_view: mode == "focus",
            }));
            let (mut data, views) = capture(&mut map, &gpu, &dir, mode);
            if reference.is_empty() {
                reference = views;
            } else {
                data["drift"] = json!(
                    views
                        .iter()
                        .zip(&reference)
                        .map(|(a, b)| difference(a, b))
                        .collect::<Vec<_>>()
                );
            }
            result[mode] = data;
        }
        std::fs::write(
            dir.join("motion.json"),
            serde_json::to_vec_pretty(&result).unwrap(),
        )
        .unwrap();
        results.push(result);
    }
    for result in results {
        verify_motion(&result);
    }
}

fn verify_motion(result: &Value) {
    for mode in ["fifo", "focus"] {
        let frames = result[mode]["frames"].as_array().unwrap();
        assert!(frames.iter().any(|f| f["limited"] == true));
        assert_eq!(frames.last().unwrap()["waiting"], 0);
        for place in ["queens", "return"] {
            assert!(result[mode]["changes"][place]["lamps"].as_u64().unwrap() > 0);
        }
        let last = frames.last().unwrap();
        assert_eq!(
            result[mode]["total"].as_u64().unwrap() + last["metadata"].as_u64().unwrap(),
            last["read"].as_u64().unwrap()
        );
        assert!(
            result[mode]["drift"]
                .as_array()
                .unwrap()
                .iter()
                .all(|n| n.as_u64().unwrap() < 1000)
        );
    }
    assert!(
        result["focus"]["frames"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["promoted"].as_u64().unwrap() > 0)
    );
}
