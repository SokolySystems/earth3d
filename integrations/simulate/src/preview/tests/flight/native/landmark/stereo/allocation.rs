//! Vary the room left by the base map while holding the landmark policy fixed.
use super::*;
use crate::{SceneryBudget, SceneryStats};

const HOST: u64 = 16 << 20;
const OPEN: SceneryBudget = SceneryBudget {
    resident_bytes: u64::MAX,
    upload_bytes: u64::MAX,
    reserved_bytes: HOST,
    late_upload_reserve: 0,
    adaptive_drapes: false,
};

fn draw(map: &mut NativeScenery, gpu: &HostGpu, tick: u64, pose: Pose, stereo: bool) {
    let ns = tick * 1_000_000_000 / 60;
    let time = Duration::from_nanos(ns);
    let left = pose.offset_eye(ns, -0.032);
    if stereo {
        map.render_stereo(time, left, pose.offset_eye(ns, 0.032))
            .unwrap();
    } else {
        map.render(time, left).unwrap();
    }
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
}

fn verify(map: &NativeScenery) -> SceneryStats {
    let s = map.scenery_stats().unwrap();
    let sites = map.landmark_stats();
    assert!(sites.resident_bytes <= s.admitted.resident_bytes);
    assert!(sites.upload_bytes <= s.admitted.upload_bytes);
    assert_eq!(
        s.resident_bytes,
        s.pools.bytes() + sites.resident_bytes + HOST
    );
    assert!(s.early_upload_bytes + sites.upload_bytes + s.terrain_warmup_bytes <= s.upload_bytes);
    assert_eq!(s.upload_bytes, map.frame_stats().upload_bytes);
    assert_eq!(
        s.resident_overage,
        s.resident_bytes.saturating_sub(s.budget.resident_bytes)
    );
    assert_eq!(
        s.upload_overage,
        s.upload_bytes.saturating_sub(s.budget.upload_bytes)
    );
    s
}

fn record(map: &NativeScenery) -> Value {
    let s = verify(map);
    let sites = map.landmark_stats();
    let p = s.pools;
    json!({"edge":p.drape_edge,"vectors":p.vectors,"meshes":p.meshes,"symbols":p.symbols,
        "drapes":p.drapes,"dem":p.elevation,"scratch":p.scratch,"targets":p.targets,
        "uniforms":p.uniforms,"protected":p.bytes(),"reserved":s.budget.reserved_bytes,
        "landmark_resident":sites.resident_bytes,"landmark_upload":sites.upload_bytes,
        "fine":sites.fine_sites,"drawn":sites.drawn_sites,"early":s.early_upload_bytes,
        "late_allowance":s.late_allowance,"resident":s.resident_bytes,"upload":s.upload_bytes,
        "resident_overage":s.resident_overage,"upload_overage":s.upload_overage,
        "room":s.admitted.resident_bytes,"upload_room":s.admitted.upload_bytes})
}

pub(super) fn run(
    make: impl Fn() -> NativeScenery,
    gpu: &HostGpu,
    images: &std::collections::BTreeMap<&str, Vec<u8>>,
) -> Value {
    let mut map = make();
    let mut m = json!({});
    for i in 0..60 {
        draw(&mut map, gpu, i, VIEW, true);
    }
    let baseline = map.frame_stats().upload_bytes;
    assert!(map.scenery_stats().is_none());
    map.set_scenery_budget(Some(OPEN));
    draw(&mut map, gpu, 60, VIEW, true);
    let stats = verify(&map);
    let base = stats.pools.bytes() + HOST;
    assert!(stats.pools.targets >= 2 * 1280 * 720 * 8);
    assert!(stats.pools.vectors + stats.pools.meshes > 0);
    assert!(
        stats.pools.drapes > 0 && stats.pools.elevation > 0,
        "{stats:?}"
    );
    assert_eq!(stats.upload_bytes, baseline);
    m["open"] = record(&map);
    exercise_limits(&mut map, gpu, images, &mut m, stats, base);
    map.set_scenery_budget(Some(SceneryBudget {
        upload_bytes: 1,
        ..OPEN
    }));
    draw(&mut map, gpu, 66, VIEW, true);
    m["base_excess"] = record(&map);
    assert_eq!(m["base_excess"]["upload_overage"], baseline - 1);
    map.set_scenery_budget(Some(OPEN));
    draw(&mut map, gpu, 67, VIEW, false);
    m["mono"] = record(&map);
    assert_eq!(verify(&map).pools.targets * 2, stats.pools.targets);

    map.set_scenery_budget(None);
    draw(&mut map, gpu, 200, VIEW, true);
    assert!(map.scenery_stats().is_none());
    drop(map);
    m["fixed"] = sweep(make(), gpu, images, false);
    m["adaptive"] = sweep(make(), gpu, images, true);
    m["waypoint"] = waypoint(make(), gpu, images);
    assert_eq!(
        m["fixed"]["resident_limit"],
        m["adaptive"]["resident_limit"]
    );
    assert_eq!(m["fixed"]["upload_limit"], m["adaptive"]["upload_limit"]);
    for metric in ["mean_resident", "resident_excess_frames"] {
        assert!(
            m["adaptive"][metric].as_u64().unwrap() < m["fixed"][metric].as_u64().unwrap(),
            "{metric}: {m}"
        );
    }
    assert!(
        m["adaptive"]["with_sites"].as_u64().unwrap() > m["fixed"]["with_sites"].as_u64().unwrap()
    );
    m
}

fn exercise_limits(
    map: &mut NativeScenery,
    gpu: &HostGpu,
    images: &std::collections::BTreeMap<&str, Vec<u8>>,
    m: &mut Value,
    stats: SceneryStats,
    base: u64,
) {
    for (i, (id, room)) in [
        ("coarse", 16 << 10),
        ("hold", 25680),
        ("restore", 25680),
        ("rain", 25680),
        ("clear", 25680),
    ]
    .into_iter()
    .enumerate()
    {
        let upload_bytes = if id == "hold" {
            stats.early_upload_bytes + stats.late_allowance
        } else {
            u64::MAX
        };
        map.set_scenery_budget(Some(SceneryBudget {
            resident_bytes: base + room,
            upload_bytes,
            ..OPEN
        }));
        map.set_weather(if id == "rain" {
            conditions(350., 24.)
        } else {
            SceneWeather::default()
        });
        draw(map, gpu, 61 + i as u64, VIEW, true);
        m[id] = record(map);
        if matches!(id, "restore" | "clear") {
            assert!(
                map.read_rgba_blocking().unwrap() == images["lit-left"],
                "{id} left"
            );
            assert!(
                map.read_right_rgba_blocking().unwrap() == images["lit-right"],
                "{id} right"
            );
        }
    }
    assert_eq!(m["coarse"]["drawn"], 3, "{m}");
    assert_eq!(m["coarse"]["fine"], 0);
    assert_eq!(m["hold"]["drawn"], 3);
    assert_eq!(m["hold"]["fine"], 0);
    assert_eq!(m["hold"]["landmark_upload"], 0);
    assert_eq!(m["restore"]["fine"], 3);
    assert_eq!(m["rain"]["landmark_resident"], 0);
    assert!(m["rain"]["resident_overage"].as_u64().unwrap() > 0);
    assert_eq!(m["clear"]["fine"], 3);
}

fn sweep(
    mut map: NativeScenery,
    gpu: &HostGpu,
    images: &std::collections::BTreeMap<&str, Vec<u8>>,
    adaptive: bool,
) -> Value {
    map.set_scenery_budget(Some(OPEN));
    for i in 0..70 {
        draw(&mut map, gpu, i, VIEW, true);
    }
    let stats = verify(&map);
    let base = stats.pools.bytes() + HOST;
    let mut metrics = turn(&mut map, gpu, base, adaptive);
    if !adaptive {
        assert_eq!(verify(&map).pools.drape_edge, stats.pools.drape_edge);
        return metrics;
    }
    metrics["reduced"] = record(&map);
    assert_eq!(
        verify(&map).pools.drape_edge,
        stats.pools.drape_edge / 2,
        "{metrics}"
    );
    map.set_scenery_budget(Some(SceneryBudget {
        adaptive_drapes: true,
        ..OPEN
    }));
    for i in 0..120 {
        draw(&mut map, gpu, 200 + i, VIEW, true);
        if i == 59 || i == 60 {
            let a = map.read_rgba_blocking().unwrap();
            let b = map.read_right_rgba_blocking().unwrap();
            let diff = difference(&a, &images["lit-left"]) + difference(&b, &images["lit-right"]);
            // With neutral imagery the tier transition should not flash a
            // missing ground surface behind the same buildings.
            assert_eq!(diff, 0, "transition frame {i}");
            metrics[if i == 59 {
                "reduced_diff"
            } else {
                "switch_diff"
            }] = json!(diff);
        }
        if i < 60 {
            assert_eq!(verify(&map).pools.drape_edge, stats.pools.drape_edge / 2);
        }
    }
    metrics["restored"] = record(&map);
    assert_eq!(verify(&map).pools.drape_edge, stats.pools.drape_edge);
    assert!(map.read_rgba_blocking().unwrap() == images["lit-left"]);
    assert!(map.read_right_rgba_blocking().unwrap() == images["lit-right"]);
    metrics
}

fn turn(map: &mut NativeScenery, gpu: &HostGpu, base: u64, adaptive_drapes: bool) -> Value {
    let cap = SceneryBudget {
        resident_bytes: base + (32 << 20),
        upload_bytes: 256 << 10,
        late_upload_reserve: 32 << 10,
        adaptive_drapes,
        ..OPEN
    };
    map.set_scenery_budget(Some(cap));
    let mut over = 0u64;
    let mut residency = 0u64;
    let mut uploads = 0u64;
    let mut covered = 0u64;
    let mut deferred = 0u64;
    let mut sum = 0u64;
    let mut uploaded = 0u64;
    let mut max_upload = 0;
    let mut max_resident = 0;
    let mut peak_overshoot = 0;
    let mut times = Vec::new();
    let mut excess = Vec::new();
    let start_dem = map.dem_writes();
    for i in 0..SAMPLES {
        let before = map.dem_writes();
        let mut pose = VIEW;
        pose.0[3] = 75. * (std::f64::consts::TAU * i as f64 / SAMPLES as f64).sin();
        let begin = Instant::now();
        draw(map, gpu, 70 + i, pose, true);
        times.push(begin.elapsed().as_micros());
        let stats = verify(map);
        uploaded = uploaded.saturating_add(stats.upload_bytes);
        max_resident = max_resident.max(stats.resident_bytes);
        max_upload = max_upload.max(stats.upload_bytes);
        peak_overshoot = peak_overshoot.max(stats.upload_overage);
        sum = sum.saturating_add(stats.resident_bytes);
        if stats.resident_overage > 0 {
            residency = residency.wrapping_add(1);
        }
        if stats.upload_overage > 0 {
            uploads = uploads.wrapping_add(1);
            excess.push(json!({"frame":i,"stats":record(map),"dem_writes":map.dem_writes().wrapping_sub(before)}));
        }
        deferred = deferred.saturating_add(map.landmark_stats().deferred_sites as u64);
        if map.landmark_stats().drawn_sites > 0 {
            covered = covered.wrapping_add(1);
        }
        if stats.upload_overage > 0 || stats.resident_overage > 0 {
            over = over.wrapping_add(1);
        }
    }
    times.sort_unstable();
    json!({"uploaded":uploaded,"excess":excess,"initial_dem":start_dem,"final_dem":map.dem_writes(),"resident_limit":cap.resident_bytes,"upload_limit":cap.upload_bytes,"over_frames":over,"resident_excess_frames":residency,"upload_excess_frames":uploads,"with_sites":covered,"deferred_placements":deferred,"mean_resident":sum/SAMPLES,
        "max_upload":max_upload,"max_resident":max_resident,"peak_upload_overage":peak_overshoot,
        "p50_us":times[59],"p95_us":times[113],"p99_us":times[118],"max_us":times[119]})
}

fn waypoint(
    mut map: NativeScenery,
    gpu: &HostGpu,
    images: &std::collections::BTreeMap<&str, Vec<u8>>,
) -> Value {
    map.set_scenery_budget(Some(OPEN));
    for i in 0..60 {
        draw(&mut map, gpu, i, VIEW, true);
    }
    let start = verify(&map);
    let base = start.resident_bytes - map.landmark_stats().resident_bytes;
    let center = Geodetic::from_degrees(VIEW.0[0], VIEW.0[1], VIEW.0[2]);
    let loading = SceneryBudget {
        resident_bytes: base + (2 << 20),
        upload_bytes: 384 << 10,
        late_upload_reserve: 32 << 10,
        ..OPEN
    };
    map.set_terrain_warmup(Some(&center));
    let mut frames = Vec::new();
    let mut staged = 0u64;
    for i in 60..70 {
        map.set_scenery_budget(Some(match i {
            60 => SceneryBudget {
                upload_bytes: 256 << 10,
                ..loading
            },
            61 => SceneryBudget {
                resident_bytes: start.resident_bytes,
                ..loading
            },
            _ => loading,
        }));
        if i == 62 {
            map.set_terrain_warmup(None);
        }
        if i == 63 {
            map.set_terrain_warmup(Some(&center));
        }
        let begin = Instant::now();
        draw(&mut map, gpu, i, VIEW, true);
        let us = begin.elapsed().as_micros();
        let s = verify(&map);
        staged = staged.saturating_add(s.terrain_warmup_bytes);
        frames.push(json!({"frame":i,"total":s.upload_bytes,"dem":s.terrain_warmup_bytes,"elevation":s.pools.elevation,"us":us}));
        assert_eq!(s.upload_overage, 0);
        assert_eq!(s.resident_overage, 0);
        assert_eq!(
            s.terrain_warmup_bytes,
            if matches!(i, 63 | 64) {
                260 * 260 * 4
            } else {
                0
            }
        );
    }
    assert!(map.read_rgba_blocking().unwrap() == images["lit-left"]);
    assert!(map.read_right_rgba_blocking().unwrap() == images["lit-right"]);
    // One new tile per loading frame, with both eyes reusing the pool.
    assert_eq!(staged, 2 * 260 * 260 * 4);
    assert_eq!(verify(&map).pools.elevation, start.pools.elevation + staged);
    let mut metrics = turn(&mut map, gpu, base, true);
    assert_eq!(metrics["initial_dem"], metrics["final_dem"]);
    if map.format() == BuildingFormat::Mlt {
        assert_eq!(metrics["upload_excess_frames"], 0, "{metrics}");
    }
    metrics["loading"] = json!(frames);
    metrics["preloaded_bytes"] = json!(staged);
    metrics
}
