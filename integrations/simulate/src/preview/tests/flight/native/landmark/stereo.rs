//! Compare synchronized headset poses against each eye rendered alone.
use super::*;
mod allocation;
mod idle;
use cluster::VIEW;

pub(super) const SAMPLES: u64 = 120;
const FULL: LandmarkBudget = LandmarkBudget {
    resident_bytes: 25680,
    upload_bytes: 25680,
    draws: 24,
    triangles: 33336,
};

fn observe(map: &mut NativeScenery, gpu: &HostGpu, id: &str, start: u64) -> Value {
    let cap = if id == "coarse" {
        LandmarkBudget {
            resident_bytes: 16 << 10,
            ..FULL
        }
    } else {
        FULL
    };
    map.set_landmark_budget(cap);
    map.set_weather(if id.starts_with("rain") {
        conditions(350., 24.)
    } else {
        SceneWeather::default()
    });
    let before = map.read_stats();
    let mut times = Vec::new();
    let mut uploaded = 0u64;
    let mut renderer = 0u64;
    let mut peak = 0;
    let mut max_map_upload = 0;
    let mut drapes = 0u64;
    for i in 0..SAMPLES {
        let ns = (start + i) * 1_000_000_000 / 60;
        let mut pose = VIEW;
        if id == "turn" {
            pose.0[3] = 75. * (std::f64::consts::TAU * i as f64 / SAMPLES as f64).sin();
        }
        let left = pose.offset_eye(ns, -0.032);
        let right = pose.offset_eye(ns, if id == "same" { -0.032 } else { 0.032 });
        let now = Instant::now();
        let time = Duration::from_nanos(ns);
        match id {
            "left" => map.render(time, left),
            "right" | "rain-right" => map.render(time, right),
            _ => map.render_stereo(time, left, right),
        }
        .unwrap();
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        times.push(now.elapsed().as_micros());
        let s = map.landmark_stats();
        assert!(
            s.resident_bytes <= cap.resident_bytes && s.upload_bytes <= cap.upload_bytes,
            "{id} {s:?}"
        );
        assert!(s.triangles <= cap.triangles && s.draws <= cap.draws);
        uploaded = uploaded.saturating_add(s.upload_bytes);
        let stats = map.frame_stats();
        renderer = renderer.saturating_add(stats.upload_bytes);
        peak = peak.max(s.upload_bytes);
        max_map_upload = max_map_upload.max(stats.upload_bytes);
        drapes = drapes.saturating_add(u64::from(stats.drape_redraws));
    }
    times.sort_unstable();
    let after = map.read_stats();
    assert_eq!(after.failed, 0);
    let s = map.landmark_stats();
    json!({"p50_us":times[59],"p95_us":times[113],"p99_us":times[118],"max_us":times[119],
        "reads":after.reads.wrapping_sub(before.reads),"bytes":after.bytes.wrapping_sub(before.bytes),
        "map_upload":renderer,"peak_map_upload":max_map_upload,"drape_redraws":drapes,"map_draws":map.frame_stats().draws,
        "uploaded":uploaded,"peak":peak,"last_upload":s.upload_bytes,"resident":s.resident_bytes,
        "fine":s.fine_sites,"drawn":s.drawn_sites,"buffers":s.geometry_buffers,"palettes":s.palette_buffers,
        "draws":s.draws,"triangles":s.triangles})
}

fn save_pair(out: &Path, label: &str, id: &str, a: &[u8], b: &[u8]) {
    if matches!(id, "lit" | "rain" | "coarse") {
        for (side, pixels) in [("left", a), ("right", b)] {
            image::save_buffer(
                out.join(format!("{label}-{id}-{side}.png")),
                pixels,
                SIZE[0],
                SIZE[1],
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
}

pub(super) fn replay(
    region: &Region,
    gpu: &HostGpu,
    out: &Path,
    create: impl Fn() -> NativeScenery,
) -> Value {
    let sites = cluster::collection_blocking(region, false);
    let make = || {
        let mut map = create();
        map.set_daylight(&Phase::Night.sky_at(VIEW.0[0], VIEW.0[1]))
            .unwrap();
        map.set_landmarks(sites.clone(), FULL);
        map
    };
    let mut map = make();
    let label = format!("{:?}", map.format()).to_lowercase();
    let mut m = json!({"ipd_mm":64});
    let mut images = std::collections::BTreeMap::new();
    for (i, id) in [
        "left",
        "cold",
        "lit",
        "same",
        "restored",
        "rain",
        "coarse",
        "turn",
        "right",
        "rain-right",
    ]
    .into_iter()
    .enumerate()
    {
        if id == "cold" {
            drop(map);
            map = make();
        }
        m[id] = observe(&mut map, gpu, id, i as u64 * SAMPLES);
        let a = map.read_rgba_blocking().unwrap();
        if matches!(id, "left" | "right" | "rain-right") {
            assert!(map.right_color_view().is_none());
            assert!(matches!(
                map.read_right_rgba_blocking(),
                Err(PreviewError::NoFrame)
            ));
            images.insert(id, a);
            continue;
        }
        assert!(map.right_color_view().is_some());
        let b = map.read_right_rgba_blocking().unwrap();
        m[id]["disparity"] = json!(difference(&a, &b));
        save_pair(out, &label, id, &a, &b);
        if id == "lit" {
            images.insert("lit-left", a);
            images.insert("lit-right", b);
        } else if id == "rain" {
            images.insert("rain-pair", b);
        }
    }
    for (single, paired) in [
        ("left", "lit-left"),
        ("right", "lit-right"),
        ("rain-right", "rain-pair"),
    ] {
        m[format!("{single}_diff")] = json!(difference(&images[single], &images[paired]));
    }
    verify_mismatched_stamps(&mut map);
    drop(map);
    m["idle"] = idle::run(make(), gpu, &images);
    m["allocation"] = allocation::run(make, gpu, &images);
    fs::write(
        out.join(format!("{label}-stereo.json")),
        serde_json::to_vec_pretty(&m).unwrap(),
    )
    .unwrap();
    verify_pair(&m);
    m
}

fn verify_mismatched_stamps(map: &mut NativeScenery) {
    let ns = 21_000_000_000;
    map.render_stereo(Duration::from_nanos(ns), VIEW.eye(ns), VIEW.eye(ns))
        .unwrap();
    assert!(map.right_color_view().is_some());
    assert!(
        map.render_stereo(Duration::from_nanos(ns), VIEW.eye(ns), VIEW.eye(ns + 1))
            .is_err()
    );
    assert!(map.right_color_view().is_none());
}

fn verify_pair(m: &Value) {
    // Header and directory reads can race. Reject a duplicated tile payload
    // while allowing small differences in archive metadata traffic.
    let mono = m["left"]["bytes"].as_u64().unwrap();
    let stereo = m["cold"]["bytes"].as_u64().unwrap();
    assert!(mono > 0 && stereo > 0 && stereo < mono + mono / 2);
    // The host supplies the harbour DEM separately. Unrelated DEM arrivals
    // must not trigger a full city mesh upload during the turn.
    assert!(
        m["turn"]["peak_map_upload"].as_u64().unwrap() < 512 << 10,
        "{m}"
    );
    assert_eq!(m["rain"]["reads"], 0);
    assert_eq!(m["same"]["reads"], 0);
    assert_eq!(m["rain-right_diff"], 0);
    assert_eq!(
        m["rain"]["map_draws"].as_u64().unwrap(),
        m["lit"]["map_draws"].as_u64().unwrap() + 4
    );
    assert_eq!(m["left"]["resident"], 25392);
    assert_eq!(m["cold"]["uploaded"], 25680);
    assert_eq!(m["lit"]["resident"], 25680);
    assert_eq!(m["lit"]["fine"], 3);
    assert_eq!(m["lit"]["draws"], 24);
    assert_eq!(m["lit"]["triangles"], 33336);
    assert_eq!(m["lit"]["buffers"], 1);
    assert_eq!(m["lit"]["palettes"], 1);
    assert_eq!(m["lit"]["uploaded"], 0);
    assert_eq!(m["lit"]["reads"], 0);
    assert_eq!(m["same"]["disparity"], 0);
    assert_eq!(m["same"]["uploaded"], 288);
    assert_eq!(m["restored"]["uploaded"], 288);
    assert_eq!(m["coarse"]["resident"], 13872);
    assert_eq!(m["coarse"]["fine"], 0);
    assert_eq!(m["coarse"]["draws"], 24);
    assert_eq!(m["right"]["resident"], 25392);
    assert_eq!(m["left_diff"], 0);
    assert_eq!(m["right_diff"], 0);
    for id in ["lit", "coarse", "rain"] {
        assert!(m[id]["disparity"].as_u64().unwrap() > 100, "{id}");
        assert_eq!(m[id]["last_upload"], 0);
    }
}
