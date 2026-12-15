//! Three signed placements of one test model exercise per-view admission.
use super::*;

pub(super) const VIEW: Pose = Pose([60.16595, 24.95850, 77., 0., -16.]);
const FULL: LandmarkBudget = LandmarkBudget {
    resident_bytes: 25600,
    upload_bytes: 25600,
    triangles: 16668,
    draws: 12,
};

pub(super) fn collection_blocking(region: &Region, separate: bool) -> LandmarkSet {
    let sites = ["test-center", "test-west", "harbour-wheel"]
        .into_iter()
        .map(|id| {
            region
                .landmark_blocking(id, 64 << 10, 64 << 10, |rgb, offset| {
                    let [r, g, b] = emission(rgb, offset);
                    if separate && id == "test-west" {
                        [b, g, r]
                    } else {
                        [r, g, b]
                    }
                })
                .unwrap()
                .unwrap()
        });
    LandmarkSet::new(sites)
}

fn limits(id: &str) -> LandmarkBudget {
    match id {
        "coarse" => LandmarkBudget {
            resident_bytes: 16 << 10,
            ..FULL
        },
        "mixed" => LandmarkBudget {
            resident_bytes: 40 << 10,
            triangles: 10764,
            ..FULL
        },
        "far-hold" => LandmarkBudget {
            upload_bytes: 288,
            ..FULL
        },
        "one" => LandmarkBudget { draws: 4, ..FULL },
        "zero" => LandmarkBudget::default(),
        "separate" => LandmarkBudget {
            resident_bytes: 30 << 10,
            ..FULL
        },
        _ => FULL,
    }
}

fn pose(id: &str, i: u64) -> Pose {
    let mut pose = VIEW;
    match id {
        "far-hold" | "far" => pose = FAR,
        "away" => pose.0[3] = 180.,
        "fly" => pose.0[3] = 60. * (std::f64::consts::TAU * i as f64 / 60.).sin(),
        _ => {}
    }
    pose
}

fn observe(map: &mut NativeScenery, gpu: &HostGpu, id: &str, start: u64) -> Value {
    let cap = limits(id);
    map.set_landmark_budget(cap);
    let mut times = Vec::new();
    let mut peak = 0;
    let mut full_frame = None;
    let mut peak_resident = 0;
    let mut total = 0_u64;
    let mut first = 0;
    let mut staged = 0u64;
    let mut first_fine = 0;
    let mut min_drawn = usize::MAX;
    let mut max_drawn = 0;
    for i in 0..60 {
        let ns = (start + i) * 1_000_000_000 / 60;
        let eye = pose(id, i).eye(ns);
        let start = Instant::now();
        map.render(Duration::from_nanos(ns), eye).unwrap();
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        times.push(start.elapsed().as_micros());
        let stats = map.landmark_stats();
        assert!(stats.upload_bytes <= cap.upload_bytes, "{id} {stats:?}");
        assert!(stats.resident_bytes <= cap.resident_bytes, "{id} {stats:?}");
        assert!(stats.triangles <= cap.triangles, "{id} {stats:?}");
        assert!(stats.draws <= cap.draws, "{id} {stats:?}");
        assert_eq!(stats.draws as usize, 4 * stats.drawn_sites);
        assert_eq!(
            stats.triangles,
            2604 * stats.drawn_sites as u64 + 2952 * stats.fine_sites as u64
        );
        if i == 0 {
            first = stats.drawn_sites;
            first_fine = stats.fine_sites;
        }
        min_drawn = min_drawn.min(stats.drawn_sites);
        max_drawn = max_drawn.max(stats.drawn_sites);
        if stats.fine_sites == 3 && full_frame.is_none() {
            full_frame = Some(i);
        }
        peak_resident = peak_resident.max(stats.resident_bytes);
        peak = peak.max(stats.upload_bytes);
        staged = staged.saturating_add(stats.staged_bytes);
        total = total.saturating_add(stats.upload_bytes);
    }
    times.sort_unstable();
    let s = map.landmark_stats();
    json!({"limits":{"resident":cap.resident_bytes,"upload":cap.upload_bytes,"triangles":cap.triangles,"draws":cap.draws},
        "first_all_fine_frame":full_frame,"peak_resident":peak_resident,"first":first,"first_fine":first_fine,"staged":staged,"min":min_drawn,"max":max_drawn,"drawn":s.drawn_sites,
        "fine":s.fine_sites,"deferred":s.deferred_sites,"buffers":s.geometry_buffers,"palettes":s.palette_buffers,
        "draws":s.draws,"triangles":s.triangles,"resident":s.resident_bytes,
        "peak_upload":peak,"uploaded":total,"last_upload":s.upload_bytes,
        "p50_us":times[29],"p95_us":times[56],"max_us":times[59]})
}

pub(super) fn replay(region: &Region, gpu: &HostGpu, out: &Path, mut map: NativeScenery) -> Value {
    let label = format!("{:?}", map.format()).to_lowercase();
    let mut metrics = json!({});
    let mut images = std::collections::BTreeMap::new();
    map.set_daylight(&Phase::Night.sky_at(VIEW.0[0], VIEW.0[1]))
        .unwrap();
    for (i, id) in [
        "cold", "shared", "unlit", "coarse", "mixed", "restored", "one", "away", "return",
        "far-hold", "far", "fly", "zero", "separate", "removed",
    ]
    .into_iter()
    .enumerate()
    {
        match id {
            "shared" | "separate" => {
                map.set_landmarks(collection_blocking(region, id == "separate"), limits(id))
            }
            "removed" => map.set_landmark(None),
            _ => {}
        }
        map.set_landmark_lights(id != "unlit");
        metrics[id] = observe(&mut map, gpu, id, i as u64 * 60);
        let pixels = map.read_rgba_blocking().unwrap();
        image::save_buffer(
            out.join(format!("{label}-{id}.png")),
            &pixels,
            SIZE[0],
            SIZE[1],
            image::ColorType::Rgba8,
        )
        .unwrap();
        images.insert(id, pixels);
    }
    for (a, b) in [
        ("cold", "shared"),
        ("shared", "unlit"),
        ("shared", "coarse"),
        ("shared", "mixed"),
        ("shared", "restored"),
        ("shared", "return"),
        ("shared", "separate"),
        ("cold", "removed"),
    ] {
        metrics["difference"][format!("{a}-{b}")] = json!(difference(&images[a], &images[b]));
    }
    fs::write(
        out.join(format!("{label}-cluster.json")),
        serde_json::to_vec_pretty(&metrics).unwrap(),
    )
    .unwrap();
    verify_cluster(&metrics);
    metrics
}

fn verify_cluster(m: &Value) {
    for id in [
        "shared", "coarse", "mixed", "restored", "separate", "return",
    ] {
        assert_eq!(m[id]["drawn"], 3, "{id} {}", m[id]);
        assert_eq!(m[id]["last_upload"], 0);
    }
    assert_eq!(m["shared"]["resident"], 25392);
    assert_eq!(m["shared"]["uploaded"], 25392);
    assert_eq!(m["shared"]["buffers"], 1);
    assert_eq!(m["unlit"]["uploaded"], 288);
    assert_eq!(m["coarse"]["resident"], 13584);
    assert_eq!(m["coarse"]["fine"], 0);
    assert_eq!(m["mixed"]["fine"], 1);
    assert_eq!(m["mixed"]["buffers"], 2);
    assert_eq!(m["one"]["deferred"], 2);
    assert_eq!(m["away"]["drawn"], 0);
    assert_eq!(m["return"]["uploaded"], 0);
    assert_eq!(m["far-hold"]["min"], 3);
    assert_eq!(m["far-hold"]["fine"], 3);
    assert_eq!(m["far-hold"]["uploaded"], 288);
    assert_eq!(m["far"]["fine"], 0);
    assert_eq!(m["far"]["drawn"], 3);
    assert_eq!(m["fly"]["max"], 3);
    assert!(m["fly"]["min"].as_u64().unwrap() < 3);
    assert_eq!(m["zero"]["resident"], 0);
    assert_eq!(m["zero"]["deferred"], 3);
    assert_eq!(m["separate"]["buffers"], 1);
    assert_eq!(m["separate"]["palettes"], 2);
    assert_eq!(m["separate"]["resident"], 29096);
    assert_eq!(m["separate"]["min"], 3);
    assert_eq!(m["separate"]["first_all_fine_frame"], 1);
    assert_eq!(m["separate"]["first_fine"], 0);
    assert_eq!(m["separate"]["staged"], 7408);
    assert_eq!(m["separate"]["fine"], 3);
    assert_eq!(m["removed"]["resident"], 0);
    for pair in ["shared-restored", "shared-return", "cold-removed"] {
        assert_eq!(m["difference"][pair], 0, "{pair}");
    }
    for pair in [
        "cold-shared",
        "shared-unlit",
        "shared-coarse",
        "shared-mixed",
        "shared-separate",
    ] {
        assert!(m["difference"][pair].as_u64().unwrap() > 100, "{pair}");
    }
}
