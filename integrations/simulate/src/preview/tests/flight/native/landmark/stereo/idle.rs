//! Replay the same 60 Hz host clock, measuring only work actually submitted.
use super::*;

const AGE: Duration = Duration::from_millis(100);

fn capture(map: &mut NativeScenery, gpu: &HostGpu, id: &str, first: u64) -> Value {
    let mut times = Vec::new();
    let before = map.read_stats();
    let mut uploaded = 0u64;
    let mut draws = 0u64;
    let mut submitted = 0u64;
    let mut last = None;
    let mut longest = Duration::ZERO;
    let mut first_reused = None;
    let mut previous = map.frame_stats().frame;
    for i in 0..SAMPLES {
        let ns = (first + i) * 1_000_000_000 / 60;
        let mut pose = VIEW;
        if id == "turn" {
            pose.0[3] = 75. * (std::f64::consts::TAU * i as f64 / SAMPLES as f64).sin();
        }
        let mut sky = if id == "rain" {
            conditions(350., 24.)
        } else {
            SceneWeather::default()
        };
        sky.frame.sim_time_s = ns as f32 * 1e-9;
        map.set_weather(sky);
        let left = pose.offset_eye(ns, -0.032);
        let right = (id != "mono").then(|| pose.offset_eye(ns, 0.032));
        let now = Duration::from_nanos(ns);
        let age = if id == "forced" { Duration::ZERO } else { AGE };
        let begin = Instant::now();
        let rendered = map.render_if_needed(now, left, right, age).unwrap();
        if rendered {
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }
        times.push(begin.elapsed().as_nanos());
        let stats = map.frame_stats();
        assert_eq!(rendered, previous != stats.frame);
        previous = stats.frame;
        if rendered {
            last = Some(now);
            submitted = submitted.wrapping_add(1);
            uploaded = uploaded.saturating_add(stats.upload_bytes);
            draws = draws.saturating_add(u64::from(stats.draws));
        } else {
            first_reused.get_or_insert(i);
            if let Some(time) = last {
                longest = longest.max(now - time);
                assert!(now - time < age);
            }
        }
    }
    times.sort_unstable();
    let after = map.read_stats();
    assert_eq!(after.failed, 0);
    json!({"submitted":submitted,"first_reuse":first_reused,"max_reuse_age_ns":longest.as_nanos(),
        "map_upload":uploaded,"draws":draws,"reads":after.reads.wrapping_sub(before.reads),
        "p50_ns":times[59],"p95_ns":times[113],"p99_ns":times[118],"max_ns":times[119]})
}

pub(super) fn run(
    mut map: NativeScenery,
    gpu: &HostGpu,
    images: &std::collections::BTreeMap<&str, Vec<u8>>,
) -> Value {
    let mut m = json!({"max_age_ms":AGE.as_millis(),"host_hz":60});
    for (i, id) in ["cold", "forced", "quiet", "rain", "turn", "mono"]
        .into_iter()
        .enumerate()
    {
        m[id] = capture(&mut map, gpu, id, i as u64 * SAMPLES);
        if id == "quiet" {
            let ns = (i as u64 + 1) * SAMPLES * 1_000_000_000 / 60 - 1;
            assert!(
                !map.render_if_needed(
                    Duration::from_nanos(ns),
                    VIEW.offset_eye(ns, -0.032),
                    Some(VIEW.offset_eye(ns, 0.032)),
                    AGE
                )
                .unwrap()
            );
        }
        if matches!(id, "cold" | "forced" | "quiet" | "mono") {
            let left = map.read_rgba_blocking().unwrap();
            assert!(left == images["lit-left"], "{id} left");
            if id == "mono" {
                assert!(map.right_color_view().is_none());
            } else {
                assert!(
                    map.read_right_rgba_blocking().unwrap() == images["lit-right"],
                    "{id} right"
                );
            }
        }
    }
    for id in ["rain", "turn", "forced"] {
        assert_eq!(m[id]["submitted"], SAMPLES, "{id} {m}");
    }
    for id in ["quiet", "mono"] {
        assert!(
            m[id]["submitted"].as_u64().unwrap() < SAMPLES / 2,
            "{id} {m}"
        );
    }
    assert!(
        m["quiet"]["map_upload"].as_u64().unwrap() * 4
            < m["forced"]["map_upload"].as_u64().unwrap()
    );
    assert_eq!(m["quiet"]["reads"], 0);
    transitions(&mut map);
    m
}

fn transitions(map: &mut NativeScenery) {
    let mut t = 13_000_000_000u64;
    let mut present = |map: &mut NativeScenery, offset: f64| {
        t = t.wrapping_add(16_666_667);
        map.render_if_needed(
            Duration::from_nanos(t),
            VIEW.offset_eye(t, -0.032),
            Some(VIEW.offset_eye(t, offset)),
            AGE,
        )
        .unwrap()
    };
    assert!((0..60).any(|_| !present(map, 0.032)));
    map.set_landmark_budget(LandmarkBudget {
        resident_bytes: 16 << 10,
        ..FULL
    });
    assert!(present(map, 0.032));
    assert_eq!(map.landmark_stats().fine_sites, 0);
    assert_eq!(map.landmark_stats().drawn_sites, 3);
    assert!((0..60).any(|_| !present(map, 0.032)));
    assert!(present(map, 0.033));
    assert_eq!(map.landmark_stats().upload_bytes, 288);
    assert!((0..60).any(|_| !present(map, 0.032)));
    map.set_weather(conditions(350., 0.));
    assert!(present(map, 0.032));
    assert!((0..60).any(|_| !present(map, 0.032)));
    map.set_window_lights(false);
    assert!(present(map, 0.032));
    assert!((0..60).any(|_| !present(map, 0.032)));
    map.set_landmark_lights(false);
    assert!(present(map, 0.032));
    assert!((0..60).any(|_| !present(map, 0.032)));
    map.set_street_lights(false);
    assert!(present(map, 0.032));
    assert!((0..60).any(|_| !present(map, 0.032)));
    map.set_daylight(&Phase::Dusk.sky_at(VIEW.0[0], VIEW.0[1]))
        .unwrap();
    assert!(present(map, 0.032));
    assert!((0..60).any(|_| !present(map, 0.032)));
    map.set_landmark(None);
    assert!(present(map, 0.032));
    assert_eq!(map.landmark_stats().resident_bytes, 0);
    assert!((0..60).any(|_| !present(map, 0.032)));
    let ns = t.wrapping_add(16_666_667);
    assert!(
        map.render_if_needed(
            Duration::from_nanos(ns),
            VIEW.offset_eye(ns, -0.032),
            Some(VIEW.offset_eye(ns + 1, 0.032)),
            AGE
        )
        .is_err()
    );
    assert!(map.right_color_view().is_none());
}
