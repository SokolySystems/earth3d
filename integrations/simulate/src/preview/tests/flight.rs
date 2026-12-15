//! A short, deterministic visual replay. The host camera flies north-east, looks
//! to the right, teleports outside coverage, then returns to the original pose.

mod base;
mod corridor;
mod native;
mod ranges;
mod roads;
mod startup;
mod street_view;
mod trees;
mod weather;
mod windows;

use super::*;
use sim_geo::LocalFrame;
use sim_maplibre::CelestialTwilight;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Cold,
    Flyby,
    LookRight,
    Outside,
    Return,
    Dusk,
    Night,
    Streets,
}

const PHASES: [Phase; 7] = [
    Phase::Cold,
    Phase::Flyby,
    Phase::LookRight,
    Phase::Outside,
    Phase::Return,
    Phase::Dusk,
    Phase::Night,
];

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Cold => "cold",
            Self::Flyby => "flyby",
            Self::LookRight => "look-right",
            Self::Outside => "outside",
            Self::Return => "return",
            Self::Dusk => "dusk",
            Self::Night => "night",
            Self::Streets => "streets",
        }
    }

    fn frames(self) -> u64 {
        if self == Self::Flyby { 420 } else { 120 }
    }

    fn sky(self) -> CelestialSkyInput<'static> {
        self.sky_at(40.755, -73.9875)
    }

    fn sky_at(self, lat: f64, lon: f64) -> CelestialSkyInput<'static> {
        let frame = LocalFrame::at(&Geodetic::from_degrees(lat, lon, 0.0));
        let altitude = match self {
            Self::Dusk => -1_f64,
            Self::Night | Self::Streets => -22_f64,
            _ => 55_f64,
        }
        .to_radians();
        CelestialSkyInput {
            sun_direction_ecef: frame.up() * altitude.sin() - frame.east() * altitude.cos(),
            sun_angular_radius_deg: Some(0.27),
            sun_visible_fraction: 1.0,
            moon: None,
            earth_shadow: None,
            twilight: CelestialTwilight {
                night_end_deg: -6.0,
                day_start_deg: 2.0,
                night_brightness: 0.08,
            },
            stars: None,
        }
    }

    fn eye(self, local: u64, time_ns: u64) -> ConformalFrameStamp {
        let scan = self == Self::LookRight;
        let seconds = match self {
            Self::Flyby => (local + 1) as f64 / 60.0,
            Self::LookRight => (Phase::Flyby.frames() + local + 1) as f64 / 60.0,
            _ => 0.0,
        };
        let yaw = if scan {
            110.0 * (local + 1) as f64 / self.frames() as f64
        } else {
            0.0
        };
        let (lat, lon, heading) = if self == Self::Outside {
            (40.60_f64, -73.77_f64, 145.0_f64)
        } else {
            (40.746_f64, -73.994_f64, 29.8 + yaw)
        };
        let undulation = egm96_undulation_m(lat.to_radians(), lon.to_radians());
        let geo = Geodetic::from_degrees(lat, lon, 365.0 + undulation);
        let track = 29.8_f64.to_radians();
        // Keep the ground track independent of the look direction.
        let mut camera = VehicleState::level_flight(&geo, heading.to_radians(), 70.0);
        let local_frame = LocalFrame::at(&geo);
        let forward = local_frame.north() * track.cos() + local_frame.east() * track.sin();
        camera.position_ecef += forward * (70.0 * seconds);
        let mount = if self == Self::Streets {
            CameraMount::oblique(DVec3::ZERO, 0.0, -38_f64.to_radians(), 0.0)
        } else {
            CameraMount::forward_nose(DVec3::ZERO)
        };
        conformal_stamp_from_vehicle(
            SimInstant::from_nanos(time_ns),
            &camera,
            &mount,
            DVec3::ZERO,
            symmetric_frustum(58.0_f64.to_radians(), 640, 360, 1.0, 300_000.0).unwrap(),
            undulation,
        )
        .unwrap()
    }
}

struct Capture {
    phase: Phase,
    pixels: Vec<u8>,
    metrics: Value,
}

fn capture_phase(view: &mut Preview, device: &wgpu::Device, phase: Phase, first: u64) -> Capture {
    let before = view.read_stats();
    let mut times = Vec::new();
    view.set_celestial(&phase.sky());
    let mut drapes = 0_u64;
    for i in 0..phase.frames() {
        let ns = (first + i) * 1_000_000_000 / 60;
        let stamp = phase.eye(i, ns);
        let start = Instant::now();
        view.render(Duration::from_nanos(ns), stamp).unwrap();
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        times.push(start.elapsed().as_micros());
        assert_eq!(view.scene.last_otw_stamp().unwrap().instant, stamp.instant);
        assert!(view.scene.last_sensor_stamp().is_none());
        drapes = drapes.saturating_add(u64::from(view.scene.drape_redraws_last_frame()));
    }
    let after = view.read_stats();
    let first_frame = times[0];
    times.sort_unstable();
    let percentile = |p: usize| times[(p * times.len()).div_ceil(100) - 1];
    let metrics = json!({
        "frames": times.len(), "first_frame_us":first_frame,
        "p50_us":percentile(50), "p95_us":percentile(95), "p99_us":percentile(99),
        "max_us": times.last(), "over_60hz":times.iter().filter(|t| **t > 16_666).count(),
        "drape_redraws":drapes, "pending_drapes":view.scene.otw_pending_drapes(),
        "reads":after.reads.wrapping_sub(before.reads),
        "bytes":after.bytes.wrapping_sub(before.bytes), "failed":after.failed.wrapping_sub(before.failed)
    });
    assert_eq!(after.failed, 0);
    assert_eq!(view.scene.sensor_has_readback_buffer(), Some(false));
    let pixels = view.read_rgba().unwrap();
    assert_eq!(pixels.len(), 640 * 360 * 4);
    Capture {
        phase,
        metrics,
        pixels,
    }
}

const MAX_READS: usize = 2;
const MAX_BYTES: u32 = 512 * 1024;

fn replay(
    gpu: &HostGpu,
    region: &Region,
    scenery: Arc<CatalogScenery>,
) -> (Vec<Capture>, ReadStats) {
    let budget = ReadBudget::new(MAX_READS, MAX_BYTES).unwrap();
    let mut view = region
        .preview_with_budget(
            gpu.clone(),
            CockpitDeviceTier::Desktop,
            [640, 360],
            scenery,
            Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
            budget.clone(),
        )
        .unwrap();
    let mut frames = 0;
    let mut captures = Vec::new();
    for phase in PHASES {
        captures.push(capture_phase(&mut view, &gpu.device, phase, frames));
        frames += phase.frames();
    }
    drop(view);
    let stats = budget.stats();
    assert!(stats.peak_bytes <= MAX_BYTES as usize && stats.peak_reads <= MAX_READS);
    assert_eq!(stats.failed, 0);
    (captures, stats)
}

fn difference(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(a, b)| a.iter().zip(*b).take(3).any(|(x, y)| x.abs_diff(*y) > 24))
        .count()
}

fn summary(stats: ReadStats) -> Value {
    json!({"reads":stats.reads, "bytes":stats.bytes, "failed":stats.failed,
        "peak_bytes":stats.peak_bytes,"peak_reads":stats.peak_reads})
}

#[test]
fn flight_path_leaves_coverage_then_restores_the_exact_pose() {
    let pose = |phase: Phase| phase.eye(phase.frames() - 1, 0).projection_fingerprint;
    for phase in [Phase::Flyby, Phase::LookRight, Phase::Outside] {
        assert_ne!(pose(phase), pose(Phase::Cold));
    }
    for phase in [Phase::Return, Phase::Dusk, Phase::Night] {
        assert_eq!(pose(phase), pose(Phase::Cold));
    }
}

#[test]
#[ignore = "requires a real GPU and signed nyc-midtown simulate subscription"]
fn signed_midtown_flight() {
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let out = std::env::var_os("SIMULATE_VISUAL_OUT_DIR").map(PathBuf::from);
    let mut region = Region::open_blocking(&root, &trust, "nyc-midtown").unwrap();
    let gpu = host();
    let (scenery, ground) = benchmark_ground(&region);
    let (visible, enabled) = replay(&gpu, &region, scenery.clone());
    region.layer["layout"] = json!({"visibility":"none"});
    let (base, hidden) = replay(&gpu, &region, scenery);
    let mut phases = Vec::new();
    for (a, b) in visible.iter().zip(&base) {
        let name = a.phase.name();
        let changed = difference(&a.pixels, &b.pixels);
        phases.push(
            json!({"name":name, "buildings":a.metrics, "hidden":b.metrics,
            "changed_pixels":changed}),
        );
        if let Some(out) = &out {
            image::save_buffer(
                out.join(format!("flight-{name}.png")),
                &a.pixels,
                640,
                360,
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
    if let Some(out) = out {
        let report = json!({
            "return_drift":difference(&visible[0].pixels, &visible[4].pixels),
            "ground":ground,"release":region.release_id(),"attribution":region.attribution(),
            "adapter":gpu.adapter.get_info().name, "viewport":[640,360],"simulation_hz":60,
            "read_limits":{"bytes":MAX_BYTES,"reads":MAX_READS},
            "archive":{"buildings":summary(enabled),"hidden":summary(hidden)},
            "phases":phases
        });
        std::fs::write(
            out.join("flight.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    }
    assert!(enabled.reads > 0 && enabled.bytes > 0);
    assert_eq!(hidden, ReadStats::default());
    verify_phases(&visible, &base);
}

fn verify_phases(visible: &[Capture], base: &[Capture]) {
    let sample = |phase| visible.iter().find(|s| s.phase == phase).unwrap();
    let initial = sample(Phase::Cold);
    let returned = sample(Phase::Return);
    let dusk = sample(Phase::Dusk);
    let night = sample(Phase::Night);
    assert!(difference(&initial.pixels, &returned.pixels) < 1000);
    assert!(difference(&returned.pixels, &dusk.pixels) > 2000);
    assert!(difference(&dusk.pixels, &night.pixels) > 2000);
    assert!(
        returned.metrics["bytes"].as_u64().unwrap() < initial.metrics["bytes"].as_u64().unwrap()
    );
    for (a, b) in visible.iter().zip(base) {
        let changed = difference(&a.pixels, &b.pixels);
        match a.phase {
            Phase::Cold | Phase::Flyby | Phase::LookRight | Phase::Return => {
                assert!(changed > 2000, "{:?}: {changed}", a.phase)
            }
            Phase::Outside => assert!(changed < 1000, "away: {changed}"),
            Phase::Dusk | Phase::Night | Phase::Streets => assert_eq!(a.metrics["reads"], 0),
        }
    }
}
