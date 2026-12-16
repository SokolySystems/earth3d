//! Audit mixed LOD submissions against independent signed building IDs
//! throughout an approach, a turn and a climb back to skyline altitude.
mod archive;
mod delivery;
use super::*;
use crate::CityStreaming;
use archive::Archive;
use city::Pose;
use delivery::Delivery;
use earth3d_maplibre::audit;
use sim_maplibre::{clip_from_anchor_enu, local_enu_from_geodetic};

const SIZE: [u32; 2] = [1280, 720];
const FRAMES: u64 = 480;
const HOLD: u64 = 90;

fn pose(mut base: Pose, i: u64) -> Pose {
    let progress = (i.saturating_sub(HOLD) as f64 / 300.).min(1.);
    let t = (std::f64::consts::TAU * progress).cos() * 0.5 + 0.5;
    base.0[0] += 0.004 * (1. - t);
    base.0[1] += 0.003 * (1. - t);
    base.0[2] += 1500. * t;
    base.0[3] += 60. * (std::f64::consts::TAU * progress).sin();
    base.0[4] = -35. - 25. * t;
    base
}

#[derive(Default)]
struct History {
    previous: Vec<u8>,
    continuous: Vec<bool>,
    rows: Vec<Value>,
    gaps: usize,
    upgrades: usize,
    downgrades: usize,
    mixed: usize,
}

impl History {
    fn observe(
        &mut self,
        db: &Archive,
        view: &ConformalFrameStamp,
        drawn: Vec<u8>,
        frame: &audit::Frame,
        eye: usize,
    ) {
        let calls = frame.draws.iter().filter(|d| d.eye == eye).count();
        let coarse: Vec<_> = frame.targets[eye]
            .iter()
            .filter_map(|t| {
                let z = u8::from(t.z);
                (z < 15).then(|| (15 - z, t.x as u32, t.y as u32))
            })
            .collect();
        let mut below = 0usize;
        let mut skyline = 0usize;
        let mut missing_skyline = 0usize;
        self.previous.resize(drawn.len(), 0);
        self.continuous.resize(drawn.len(), false);
        let clip = clip_from_anchor_enu(view);
        let (mut waiting, mut missing, mut parents, mut children, mut up, mut down) =
            (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        for (&id, (point, [x, y])) in &db.points {
            let enu = local_enu_from_geodetic(view, point, 0.).unwrap();
            let p = clip * enu.extend(1.);
            if p.w <= 0. || p.z < 0. || p.z > p.w || p.x.abs() > p.w || p.y.abs() > p.w {
                self.continuous[id] = false;
                continue;
            }
            // Separate z14 fallback from more distant targets that may
            // legitimately lie outside the skyline footprint.
            let covering = coarse
                .iter()
                .find(|&&(shift, u, v)| x >> shift == u && y >> shift == v);
            if let Some((1, _, _)) = covering {
                skyline = skyline.wrapping_add(1);
                if drawn[id] == 0 {
                    missing_skyline = missing_skyline.wrapping_add(1);
                }
            }
            if drawn[id] == 0 && covering.is_some() {
                below = below.wrapping_add(1);
                if !matches!(covering, Some((1, _, _))) {
                    self.continuous[id] = false;
                    continue;
                }
            }
            match drawn[id] {
                0 if self.continuous[id] => missing = missing.wrapping_add(1),
                0 => waiting = waiting.wrapping_add(1),
                15 => parents = parents.wrapping_add(1),
                16 => children = children.wrapping_add(1),
                _ => panic!("unrecognized zoom"),
            }
            if self.continuous[id] {
                match (self.previous[id], drawn[id]) {
                    (15, 16) => up = up.wrapping_add(1),
                    (16, 15) => down = down.wrapping_add(1),
                    _ => {}
                }
            }
            self.continuous[id] |= drawn[id] != 0;
        }
        self.previous = drawn;
        self.upgrades = self.upgrades.saturating_add(up);
        self.downgrades = self.downgrades.saturating_add(down);
        self.gaps = self.gaps.saturating_add(missing);
        if parents > 0 && children > 0 {
            self.mixed = self.mixed.wrapping_add(1);
        }
        self.rows.push(json!({
            "below_minzoom":below, "z14_anchors":skyline, "z14_missing":missing_skyline,
            "waiting":waiting,"missing":missing,"parents":parents,"children":children,
            "up":up,"down":down,"calls":calls
        }));
    }

    // Use the same eligible anchors for both means so a coarse fallback
    // cannot hide an entire flight spent waiting for detail.
    fn coverage(&self, frames: u64) -> Option<(f64, f64)> {
        let mut sum = 0.;
        let mut detail = 0.;
        let mut samples = 0_u64;
        for row in self.rows.iter().take(frames as usize) {
            let count = |key: &str| row[key].as_u64().unwrap();
            let drawn = count("parents") + count("children");
            let total = drawn + count("waiting") + count("missing");
            if total > 0 {
                sum += drawn as f64 / total as f64;
                detail += count("children") as f64 / total as f64;
                samples = samples.wrapping_add(1);
            }
        }
        (samples > 0).then(|| (sum / samples as f64, detail / samples as f64))
    }

    fn report(&self, flight_frames: u64) -> Value {
        // Read grants and draw calls may precede any visible building.
        // Ignore the stationary drain at the end of a constrained flight.
        let first = self
            .rows
            .iter()
            .take(flight_frames as usize)
            .position(|row| {
                row["parents"].as_u64().unwrap() + row["children"].as_u64().unwrap() > 0
            });
        let (visible, detail) = self
            .coverage(flight_frames)
            .expect("flight never saw the signed city");
        json!({"up":self.upgrades,"down":self.downgrades,"mixed":self.mixed,"gaps":self.gaps,
            "first_visible_frame":first,
            "initial_hold_coverage":self.coverage(HOLD.min(flight_frames)).map(|(mean, _)| mean),
            "first_lap_coverage":self.coverage(FRAMES.min(flight_frames)).map(|(mean, _)| mean),
            "flight_mean_anchor_coverage":visible, "flight_mean_detail_coverage":detail,
            "frames":self.rows})
    }

    fn verify(&self, delivery: &Delivery) {
        if !delivery.constrained() {
            assert!(self.upgrades > 0 && self.downgrades > 0 && self.mixed > 0);
        }
        assert_eq!(self.gaps, 0);
        for row in self.rows[60..90]
            .iter()
            .filter(|_| !delivery.constrained())
            .chain(&self.rows[self.rows.len() - 30..])
        {
            assert_eq!(row["z14_missing"], 0, "settled skyline {row}");
            assert_eq!(row["waiting"], 0);
            assert!(row["parents"].as_u64().unwrap() > 0);
        }
    }
}

fn capture_eyes(map: &NativeScenery, out: &Path, i: u64, stereo: bool) {
    let save = |suffix: &str, pixels: &[u8]| {
        image::save_buffer(
            out.join(format!("frame-{i}{suffix}.png")),
            pixels,
            SIZE[0],
            SIZE[1],
            image::ColorType::Rgba8,
        )
        .unwrap();
    };
    let left = map.read_rgba_blocking().unwrap();
    save("", &left);
    if stereo {
        let right = map.read_right_rgba_blocking().unwrap();
        save("-right", &right);
        if i == FRAMES - 1 {
            // Separate sRGB passes can round the same edge to adjacent
            // 8-bit values. IDs and index coverage still have to agree exactly.
            let mut different = 0usize;
            for (&a, &b) in left.iter().zip(&right) {
                assert!(a.abs_diff(b) <= 1, "same-pose channel delta: {a} vs {b}");
                different = different.saturating_add(usize::from(a != b));
            }
            assert!(
                different <= left.len() / 10_000,
                "{different} differing channels"
            );
        } else if i == 240 {
            assert!(difference(&left, &right) > 0, "missing stereo parallax");
        }
    }
}

fn fly(
    db: &Archive,
    map: &mut NativeScenery,
    gpu: &HostGpu,
    base: Pose,
    out: &Path,
    stereo: bool,
    delivery: &mut Delivery,
) -> (Vec<History>, Value) {
    let mut times = Vec::new();
    let mut max_upload = 0;
    let mut histories = vec![History::default()];
    if stereo {
        histories.push(History::default());
    }
    for i in 0..delivery.end() {
        delivery.prepare(i, map);
        let ns = i * 1_000_000_000 / 60;
        let camera = pose(base, i.min(delivery.flight_frames - 1) % FRAMES);
        let left = camera.offset_eye(ns, if stereo { -0.032 } else { 0. });
        let right = if i == FRAMES - 1 {
            left
        } else {
            camera.offset_eye(ns, 0.032)
        };
        assert!(audit::begin(map.draw_world()));
        let time = Duration::from_nanos(ns);
        let start = Instant::now();
        if stereo {
            map.render_stereo(time, left, right).unwrap();
        } else {
            map.render(time, left).unwrap();
        }
        let submit = start.elapsed();
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let elapsed = start.elapsed();
        let us = elapsed.as_micros();
        if i < delivery.flight_frames {
            times.push(us);
            max_upload = max_upload.max(map.frame_stats().upload_bytes);
        }
        delivery.observe(i, map, submit, elapsed);
        let world = map.draw_world();
        let frame = audit::finish(world).unwrap();
        assert_eq!(frame.targets.len(), histories.len());
        for (eye, history) in histories.iter_mut().enumerate() {
            let ids = db.submitted(world, &frame.draws, eye);
            history.observe(db, if eye == 0 { &left } else { &right }, ids, &frame, eye);
        }
        if stereo {
            assert!(
                histories[0].previous == histories[1].previous,
                "stereo disagrees at frame {i}"
            );
        }
        if matches!(i, 89 | 165 | 240 | 315 | 479) || i + 1 == delivery.end() {
            capture_eyes(map, out, i, stereo);
        }
    }
    times.sort_unstable();
    let percentile = |n: usize| times[(times.len() * n).div_ceil(100) - 1];
    (
        histories,
        json!({"p50_us":percentile(50),"p95_us":percentile(95),"p99_us":percentile(99),"max_us":percentile(100),"max_upload_bytes":max_upload}),
    )
}

fn mount_route_blocking(
    pack: earth3d_publish::library::OpenMap,
    attribution: &str,
    budget: &ReadBudget,
) -> (RouteCities, Value) {
    use earth3d_core::ArtifactKind::{MeshPmtiles, Pmtiles};
    let indexed = [Pmtiles, MeshPmtiles]
        .iter()
        .all(|&kind| pack.tile_levels(kind).is_some());
    let cities = RouteCities::from_maps_blocking(vec![pack], attribution.into(), budget)
        .unwrap()
        .unwrap();
    let stats = budget.stats();
    if indexed {
        assert_eq!(
            stats,
            Default::default(),
            "level selection touched the archive"
        );
    }
    (cities, summary(stats))
}

fn preload_blocking(
    map: &mut NativeScenery,
    region: &Region,
    budget: &ReadBudget,
    base: Pose,
    stereo: bool,
) -> Value {
    let maximum = std::env::var("SIMULATE_DEPARTURE_BYTES")
        .map(|v| v.parse::<u32>().unwrap())
        .unwrap_or(0);
    let first = pose(base, 0);
    let left = first.offset_eye(0, if stereo { -0.032 } else { 0. });
    let right = stereo.then(|| first.offset_eye(0, 0.032));
    let before = budget.stats();
    let start = Instant::now();
    let staged = region
        .preload_departure_blocking(budget, &left, right.as_ref(), maximum)
        .unwrap();
    let elapsed = start.elapsed();
    let after = budget.stats();
    assert_eq!(after.bytes - before.bytes, staged.read_bytes());
    assert!(staged.cached_bytes() <= staged.read_bytes());
    assert!(staged.read_bytes() <= u64::from(maximum));
    let report = json!({"max":maximum,"bytes":staged.read_bytes(),"cached":staged.cached_bytes(),
        "reads":after.reads-before.reads,"tiles":staged.tiles(),"elapsed_us":elapsed.as_micros()});
    if staged.tiles() > 0 {
        assert!(map.install_departure(staged));
    }
    report
}

#[test]
#[ignore = "requires GPU and a signed two-level skyline pack"]
fn mesh_flight() {
    let path = |name| PathBuf::from(std::env::var_os(name).unwrap());
    let name = std::env::var("SIMULATE_CITY_REGION").unwrap();
    let out = path("SIMULATE_VISUAL_OUT_DIR");
    let base = Pose(serde_json::from_str(&std::env::var("SIMULATE_CITY_POSE").unwrap()).unwrap());
    let region = Region::open_blocking(
        &path("SIMULATE_EARTH3D_ROOT"),
        &path("SIMULATE_EARTH3D_TRUST"),
        &name,
    )
    .unwrap();
    let (scene, _) = benchmark_ground(&region);
    let db = Archive::read_blocking(&region, &scene);
    let trace = std::env::var("SIMULATE_MESH_TRACE").is_ok_and(|v| v == "1");
    let gpu = host_for_trace(trace);
    let workers = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let options = NativeOptions {
        preferred: BuildingFormat::Mlt,
        tier: CockpitDeviceTier::Desktop,
        budget: ReadBudget::new(2, 2 << 20).unwrap(),
    };
    let pool = options.budget.clone();
    let route = std::env::var("SIMULATE_MESH_ROUTE").is_ok_and(|v| v == "1");
    let driver = workers.handle().clone();
    let mut delivery = Delivery::new(&region);
    let limit = Some(delivery.limit);
    let mut probes = None;
    let mut map = if route {
        let library = Library::new(
            &path("SIMULATE_EARTH3D_ROOT"),
            &path("SIMULATE_EARTH3D_TRUST"),
        );
        let pack = library.open_blocking(crate::resources::APP, &name).unwrap();
        let (cities, reads) = mount_route_blocking(pack, region.attribution(), &options.budget);
        probes = Some(reads);
        cities.native_scenery_with_budget(gpu.clone(), driver, SIZE, scene, options, limit)
    } else {
        region.native_scenery_with_budget(gpu.clone(), driver, SIZE, scene, options, limit)
    }
    .unwrap();
    assert_eq!(map.format(), BuildingFormat::Mlt);
    assert_eq!(map.building_zoom_range(), Some((15, 16)));
    delivery.configure(&mut map);
    if trace {
        map.set_frame_trace_capacity(delivery.end() as usize);
    }
    let stereo = !std::env::var("SIMULATE_MESH_STEREO").is_ok_and(|v| v == "0");
    let departure = preload_blocking(&mut map, &region, &pool, base, stereo);
    let phase = if stereo { Phase::Night } else { Phase::Cold };
    map.set_daylight(&phase.sky_at(base.0[0], base.0[1]))
        .unwrap();
    let (histories, timings) = fly(&db, &mut map, &gpu, base, &out, stereo, &mut delivery);
    delivery.export_trace(&mut map, &out, trace);
    let report = json!({"departure":departure,"region":name,"attribution":region.attribution(),"release":region.release_id(),"gpu":gpu.adapter.get_info().name,
        "delivery":delivery.report(),"buildings":db.points.len(),"level_probes":probes,"reads":summary(map.read_stats()),"stereo":stereo,"route":route,"audited_render_wait":timings,"base_pose":base.0,"eyes":histories.iter().map(|h| h.report(delivery.flight_frames)).collect::<Vec<_>>()});
    std::fs::write(
        out.join("flight.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    assert_eq!(map.read_stats().failed, 0);
    for history in histories {
        history.verify(&delivery);
    }
}
