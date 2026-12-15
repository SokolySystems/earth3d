//! Distinguish scene construction, first submission, ground draping and
//! instance residency before flying the same route with a smaller allowance.
use super::*;
use street_view::{View, installation};

const FAST: u64 = 192 << 10;
const HOLD: u64 = 60;
const FLY: u64 = 480;
const PARK: View = View {
    name: "park",
    lat: 40.7524,
    lon: -73.98365,
    altitude: 171.,
    pitch: 25.,
    size: [1920, 1080],
};

fn frame(map: &mut Preview, gpu: &HostGpu, i: u64, limit: Option<StreetUploadBudget>) -> Value {
    let ns = i * 1_000_000_000 / 60;
    // Northbound at 55 m/s, crossing the z15 boundary north of Bryant Park.
    let meters = (i.saturating_sub(HOLD) as f64 / 60.) * 55.;
    let view = View {
        lat: PARK.lat + meters / 111050.,
        ..PARK
    };
    let start = Instant::now();
    let eye = view.eye(ns);
    let pose = start.elapsed().as_micros();
    let time = Duration::from_nanos(ns);
    if let Some(budget) = limit {
        map.render_with_street_budget(time, eye, budget).unwrap();
    } else {
        map.render(time, eye).unwrap();
    }
    let submit = start.elapsed().as_micros();
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let complete = start.elapsed().as_micros();
    let allowance = limit.unwrap_or_default().bytes;
    let writes = map.street_upload_bytes();
    assert!(writes <= allowance && writes.is_multiple_of(16));
    assert!(map.scene.last_sensor_stamp().is_none());
    json!({"pose_us":pose, "submit_us":submit, "complete_us":complete,
        "pending_drapes":map.scene.otw_pending_drapes(), "ground_ready":map.ground_settled(),
        "trees":map.tree_instances(), "lamps":map.street_instances(), "walls":map.window_segments(),
        "reads":map.read_stats().reads, "limit":allowance, "uploaded":writes,
        "deadline_set":limit.is_some_and(|budget|budget.deadline.is_some()),"queued":map.pending_street_bytes()})
}

fn save(view: &Preview, dir: &Path, name: &str) -> Vec<u8> {
    let pixels = view.read_rgba().unwrap();
    image::save_buffer(
        dir.join(format!("{name}.png")),
        &pixels,
        PARK.size[0],
        PARK.size[1],
        image::ColorType::Rgba8,
    )
    .unwrap();
    pixels
}

fn allowance(bytes: u64) -> Option<StreetUploadBudget> {
    Some(StreetUploadBudget {
        bytes,
        deadline: None,
    })
}

fn launch(map: &mut Preview, gpu: &HostGpu, mode: &str) -> Vec<Value> {
    let mut frames = vec![];
    let mut probe = (mode == "pause").then_some(0);
    for i in 0..HOLD {
        let limit = match probe {
            Some(0) => allowance(15),
            Some(1) => Some(StreetUploadBudget {
                bytes: FAST,
                deadline: Some(Instant::now()),
            }),
            Some(2) => allowance(31),
            Some(_) => allowance(u64::MAX),
            None if mode == "default" => None,
            None => allowance(FAST),
        };
        let sample = frame(map, gpu, i, limit);
        match probe {
            Some(0 | 1) => {
                assert_eq!(sample["uploaded"], 0);
                assert_eq!(sample["walls"], 0);
                if map.pending_street_bytes() > 0 {
                    probe = if probe == Some(0) { Some(1) } else { Some(2) };
                }
            }
            Some(2) => {
                assert_eq!(sample["uploaded"], 16);
                probe = Some(3);
            }
            _ => probe = None,
        }
        frames.push(sample);
    }
    assert!(probe.is_none());
    assert!(map.ground_settled());
    assert!(map.tree_instances() > 0 && map.street_instances() > 0 && map.window_segments() > 0);
    assert_eq!(map.pending_street_bytes(), 0);
    assert_eq!(map.street_upload_bytes(), 0);
    frames
}

fn fly(map: &mut Preview, gpu: &HostGpu, dir: &Path) -> Vec<Value> {
    let mut frames = vec![];
    let start = save(map, dir, "start");
    for i in 1..=FLY {
        let data = frame(map, gpu, HOLD + i, allowance(32 << 10));
        assert!(map.window_segments() > 0);
        if i == FLY / 2 {
            save(map, dir, "mid");
        } else if i == FLY {
            let end = save(map, dir, "end");
            assert!(difference(&start, &end) > 50000);
        }
        frames.push(data);
    }
    frames
}

#[test]
#[ignore = "requires a signed Midtown road and window pack and a GPU"]
fn night_departure() {
    let gpu = host();
    let dir = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let mut region = installation("nyc-midtown");
    region.set_otw_windows(true);
    region.set_otw_roads(true);
    let (ground, meta) = benchmark_catalog(&region, None);
    let root = ranges::root_blocking(&region);
    let craft = Arc::new(UsdAircraftAsset::embedded_c172().unwrap());
    let mut report = json!({"ground":meta,"size":PARK.size});
    let mut reference = None;
    for mode in ["default", "fast", "pause"] {
        let start = Instant::now();
        let mut map = region
            .preview(
                gpu.clone(),
                CockpitDeviceTier::Desktop,
                PARK.size,
                ground.clone(),
                craft.clone(),
            )
            .unwrap();
        let create = start.elapsed().as_micros();
        map.set_celestial(&Phase::Night.sky_at(PARK.lat, PARK.lon));
        map.set_weather(weather::conditions(90000., 0.));
        let ledger = ranges::Reads::watch(&map);
        let frames = launch(&mut map, &gpu, mode);
        let ranges = ledger.finish(&map, root);
        let ready = save(&map, &dir, mode);
        let resident = map.window_segments();
        let stats = map.read_stats();
        let paused = frame(&mut map, &gpu, HOLD, allowance(0));
        assert_eq!(resident, map.window_segments());
        let drift = difference(&ready, &map.read_rgba().unwrap());
        let uploaded = frames
            .iter()
            .filter_map(|f| f["uploaded"].as_u64())
            .sum::<u64>();
        assert_eq!(
            uploaded,
            (map.tree_instances() + map.street_instances() + resident) as u64 * 16
        );
        let baseline = reference.get_or_insert_with(|| ready.clone());
        report[mode] = json!({"create_us":create,"frames":frames,"uploaded":uploaded,
            "paused":paused,"pause_drift":drift,"difference":difference(baseline,&ready),
            "archive":summary(stats),"ranges":ranges,"reserved":map.street_payload_bytes()});
        if mode == "fast" {
            report["motion"] = json!(fly(&mut map, &gpu, &dir));
            report["after_motion"] = summary(map.read_stats());
        }
        assert_eq!(map.read_stats().failed, 0);
    }
    std::fs::write(
        dir.join("startup.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    for mode in ["default", "fast", "pause"] {
        assert!(report[mode]["pause_drift"].as_u64().unwrap() < 100);
        assert!(report[mode]["difference"].as_u64().unwrap() < 100);
        assert_eq!(report[mode]["uploaded"], report["default"]["uploaded"]);
        assert_eq!(
            report[mode]["ranges"]["payload"],
            report["default"]["ranges"]["payload"]
        );
    }
}
