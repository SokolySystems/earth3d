//! One renderer crosses two signed cities, then returns to the first camera.
mod motion;
pub(super) mod pacing;
use super::super::corridor::demonstration;
use super::*;
use city::Pose;
use earth3d_publish::library::route::{Options, Source};

const SIZE: [u32; 2] = [1280, 720];
const MIDTOWN: Pose = Pose([40.746, -73.994, 365., 29.8, -34.]);
const QUEENS: Pose = Pose([40.767, -73.884, 330., 65., -35.]);

fn fixture() -> (
    PathBuf,
    tokio::runtime::Runtime,
    HostGpu,
    crate::Ground,
    RouteCities,
) {
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let library = Library::new(&root, &trust);
    let flight = demonstration();
    let report =
        crate::flight_resources_blocking(&library, &flight, Options::default(), Source::Installed)
            .unwrap();
    let workers = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let gpu = host();
    let reads = ReadBudget::new(2, 512 << 10).unwrap();
    let RouteScenery { ground, cities, .. } =
        RouteScenery::open_blocking(&library, &report, &flight, &reads, 64 << 20, None).unwrap();
    let cities = cities.unwrap();
    (out, workers, gpu, ground, cities)
}

fn replay(mut map: NativeScenery, gpu: &HostGpu, out: &Path) -> Value {
    let mut report = json!({"zoom":map.pinned_building_zoom()});
    let mut first = None;
    let mut tick = 0u64;
    for (place, pose) in [
        ("midtown", MIDTOWN),
        ("queens", QUEENS),
        ("return", MIDTOWN),
    ] {
        let mut frames = std::collections::BTreeMap::new();
        for (phase, light) in [
            ("day", Phase::Cold),
            ("night", Phase::Night),
            ("no-streets", Phase::Night),
            ("no-windows", Phase::Night),
            ("restored", Phase::Night),
        ] {
            map.set_daylight(&light.sky_at(pose.0[0], pose.0[1]))
                .unwrap();
            map.set_street_lights(phase != "no-streets");
            map.set_window_lights(phase != "no-windows");
            let sample = air::observe(&mut map, gpu, SceneWeather::default(), tick, |ns| {
                pose.eye(ns)
            });
            tick = tick.wrapping_add(60);
            if place != "return" && phase != "restored" {
                image::save_buffer(
                    out.join(format!("{place}-{phase}.png")),
                    &sample.pixels,
                    SIZE[0],
                    SIZE[1],
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
            report[place][phase] = sample.data;
            frames.insert(phase, sample.pixels);
        }
        for key in ["day", "no-streets", "no-windows", "restored"] {
            report[place]["changes"][key] = json!(difference(&frames["night"], &frames[key]));
        }
        if place == "midtown" {
            first = frames.remove("night");
        }
        if place == "return" {
            report["return_drift"] = json!(difference(first.as_deref().unwrap(), &frames["night"]));
        }
    }
    report["archive"] = summary(map.read_stats());
    std::fs::write(
        out.join("replay.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    report
}

fn verify(report: &Value, limit: u32) {
    for place in ["midtown", "queens", "return"] {
        let sample = &report[place];
        for key in ["day", "no-streets", "no-windows"] {
            assert!(
                sample["changes"][key].as_u64().unwrap() > 0,
                "{place} {key}: {sample}"
            );
        }
        assert_eq!(sample["changes"]["restored"], 0);
        for key in ["night", "no-streets", "no-windows", "restored"] {
            assert_eq!(sample[key]["reads"], 0, "{place} {key}: {sample}");
        }
    }
    assert!(report["return_drift"].as_u64().unwrap() < 1000, "{report}");
    assert!(report["archive"]["peak_bytes"].as_u64().unwrap() <= u64::from(limit));
    assert!(report["archive"]["peak_reads"].as_u64().unwrap() <= 2);
    assert_eq!(report["archive"]["failed"], 0);
}

#[test]
#[ignore = "requires a GPU and signed NYC–Boston ground, Midtown and LaGuardia subscriptions"]
fn route_city_replay() {
    let (out, workers, gpu, ground, cities) = fixture();
    for preferred in [BuildingFormat::Mvt, BuildingFormat::Mlt] {
        if !cfg!(feature = "mlt") && preferred == BuildingFormat::Mlt {
            continue;
        }
        for kib in [512, 2048] {
            let options = NativeOptions {
                preferred,
                tier: CockpitDeviceTier::Desktop,
                budget: ReadBudget::new(2, kib << 10).unwrap(),
            };
            let map = cities
                .native_scenery(
                    gpu.clone(),
                    workers.handle().clone(),
                    SIZE,
                    ground.scenery.clone(),
                    options,
                )
                .unwrap();
            assert_eq!(map.format(), preferred);
            let base = if preferred == BuildingFormat::Mlt {
                14
            } else {
                13
            };
            assert_eq!(
                map.pinned_building_zoom(),
                Some(base + u8::from(kib == 512))
            );
            let dir = out.join(format!("{preferred:?}-{kib}"));
            std::fs::create_dir_all(&dir).unwrap();
            let metrics = replay(map, &gpu, &dir);
            verify(&metrics, kib << 10);
        }
    }
}
