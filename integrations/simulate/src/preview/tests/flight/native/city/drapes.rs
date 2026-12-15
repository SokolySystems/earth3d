//! Exercise texture pressure and recovery at a constant pose over signed imagery.
use super::*;
use crate::SceneryBudget;

const OPEN: SceneryBudget = SceneryBudget {
    resident_bytes: u64::MAX,
    upload_bytes: u64::MAX,
    reserved_bytes: 0,
    late_upload_reserve: 0,
    adaptive_drapes: true,
};

fn frame(map: &mut NativeScenery, gpu: &HostGpu, pose: Pose, tick: u64) -> u128 {
    let ns = tick * 1_000_000_000 / 60;
    let start = std::time::Instant::now();
    map.render(Duration::from_nanos(ns), pose.eye(ns)).unwrap();
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    start.elapsed().as_micros()
}

pub(super) fn replay(mut map: NativeScenery, gpu: &HostGpu, pose: Pose, out: &Path) -> Value {
    let label = format!("{:?}", map.format()).to_ascii_lowercase();
    map.set_daylight(&Phase::Cold.sky_at(pose.0[0], pose.0[1]))
        .unwrap();
    map.set_scenery_budget(Some(OPEN));
    for tick in 0..90 {
        frame(&mut map, gpu, pose, tick);
    }
    let before = map.read_stats();
    let base = map.scenery_stats().unwrap().pools;
    let mut report = json!({"hz":60,"pressure_bytes":base.bytes()-1});
    let mut frames = std::collections::BTreeMap::new();
    let mut last = base.drape_edge;
    let mut samples = Vec::new();
    for tick in 90..271 {
        // Force one reduction regardless of device-specific pool sizes.
        if tick == 91 {
            map.set_scenery_budget(Some(SceneryBudget {
                resident_bytes: base.bytes() - 1,
                ..OPEN
            }));
        } else if tick == 150 {
            map.set_scenery_budget(Some(OPEN));
        }
        let us = frame(&mut map, gpu, pose, tick);
        let s = map.scenery_stats().unwrap();
        let p = s.pools;
        let pending = map.pending_drapes().unwrap();
        let redraws = map.frame_stats().drape_redraws;
        samples.push(json!({"tick":tick,"pending":pending,"redraws":redraws,
            "render_wait_us":us,"upload":s.upload_bytes,"resident":p.bytes(),"edge":p.drape_edge}));
        let id = match tick {
            90 => "base",
            149 => "reduced",
            270 => "restored",
            _ if p.drape_edge < last => "down",
            _ if p.drape_edge > last => "up",
            _ => continue,
        };
        last = p.drape_edge;
        let pixels = map.read_rgba_blocking().unwrap();
        image::save_buffer(
            out.join(format!("{label}-drape-{id}.png")),
            &pixels,
            SIZE[0],
            SIZE[1],
            image::ColorType::Rgba8,
        )
        .unwrap();
        assert!(frames.insert(id, pixels).is_none(), "{id} at {tick}");
        report[id] = json!({"tick":tick,"pending":pending,"edge":last,"drapes":p.drapes,"scratch":p.scratch,
            "resident":p.bytes(),"upload":s.upload_bytes,"redraws":redraws});
    }
    for id in ["down", "up"] {
        let start = report[id]["tick"].as_u64().unwrap();
        let pending = samples
            .iter()
            .skip_while(|s| s["tick"].as_u64().unwrap() < start)
            .take_while(|s| s["pending"] != 0)
            .count();
        report[id]["pending_frames"] = json!(pending);
    }
    report["frames"] = Value::Array(samples);
    compare(&mut report, &frames);
    let after = map.read_stats();
    assert_eq!(after.failed, 0);
    assert_eq!(after.reads, before.reads);
    report
}

fn compare(report: &mut Value, frames: &std::collections::BTreeMap<&str, Vec<u8>>) {
    for (a, b) in [
        ("down", "reduced"),
        ("up", "restored"),
        ("reduced", "base"),
        ("restored", "base"),
    ] {
        report[a]["reference"] = json!(b);
        report[a]["changed_pixels"] = json!(difference(&frames[a], &frames[b]));
    }
}

pub(super) fn verify(m: &Value) {
    let base = &m["base"];
    let reduced = &m["reduced"];
    let restored = &m["restored"];
    for sample in [base, reduced, restored] {
        assert_eq!(sample["pending"], 0, "{sample}");
    }
    assert_eq!(reduced["edge"], base["edge"].as_u64().unwrap() / 2);
    assert!(reduced["resident"].as_u64().unwrap() < base["resident"].as_u64().unwrap());
    assert_eq!(restored["edge"], base["edge"]);
    assert_eq!(restored["changed_pixels"], 0);
    // A resize must respect the same per-eye redraw limit as a moving view.
    let limit = native_tier().otw_drape_budget().per_eye_frame as u64;
    for frame in m["frames"].as_array().unwrap() {
        assert!(frame["redraws"].as_u64().unwrap() <= limit, "{frame}");
    }
}
