//! Paired OTW frames using the same signed imagery and street tile population.
use super::*;
use street_view::{View, installation};

fn open_bytes_blocking(region: &Region) -> u64 {
    let budget = ReadBudget::new(1, 512 << 10).unwrap();
    let reader =
        transport::reader_blocking(&region.map, &budget, earth3d_core::ArtifactKind::Pmtiles)
            .unwrap();
    127 + reader.get_header().root_length()
}

fn pair(view: &View, id: &str, gpu: &HostGpu, dir: &Path) -> Value {
    let mut region = installation(id);
    let (scenery, mut ground) = benchmark_catalog(&region, None);
    ground["header_and_root_bytes"] = json!(open_bytes_blocking(&region));
    compare(view, gpu, dir, ground, |enabled| {
        region.set_otw_roads(enabled);
        region
            .preview(
                gpu.clone(),
                CockpitDeviceTier::Desktop,
                view.size,
                scenery.clone(),
                Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
            )
            .unwrap()
    })
}

fn departure(gpu: &HostGpu, dir: &Path, low: bool) -> Value {
    let path = |key| PathBuf::from(std::env::var_os(key).unwrap());
    let library = Library::new(&path("SIMULATE_TREE_ROOT"), &path("SIMULATE_TREE_TRUST"));
    let budget = || ReadBudget::new(2, 512 << 10).unwrap();
    let mut world = base::open_blocking()
        .airport_in_library_blocking(
            &library,
            "KLGA",
            &budget(),
            32 << 20,
            &sim_scenery::RunwayDatum::builtin(),
        )
        .unwrap();
    assert!(world.airport_bytes() > 0);
    let view = if low {
        View {
            name: "threshold",
            lat: 40.7624,
            lon: -73.883,
            altitude: 465.,
            pitch: 53.,
            size: [1280, 720],
        }
    } else {
        View {
            name: "departure",
            lat: 40.7632,
            lon: -73.883,
            altitude: 615.,
            pitch: 53.,
            size: [1280, 720],
        }
    };
    let root = open_bytes_blocking(&world.cities.as_ref().unwrap().first);
    let ground = json!({"header_and_root_bytes":root,"decoded_bytes":world.ground.decoded_bytes,"airport_bytes":world.airport_bytes()});
    compare(&view, gpu, dir, ground, |enabled| {
        world.cities.as_mut().unwrap().set_otw_roads(enabled);
        world
            .preview_with_budget(
                gpu.clone(),
                CockpitDeviceTier::Desktop,
                view.size,
                Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
                budget(),
            )
            .unwrap()
    })
}

// A busy loader may deliver the last tiles after the first sample. Require a
// complete quiet window before measuring, and retain all startup work.
fn settle(view: &View, preview: &mut Preview, gpu: &HostGpu, report: &mut Value) -> u64 {
    let (_, cold) = view.sample(preview, gpu, 0);
    report["warm"] = cold;
    let mut windows = Vec::new();
    for first in [60, 120, 180, 240] {
        let (_, data) = view.sample(preview, gpu, first);
        let ready =
            data["reads"] == 0 && data["upload_bytes"] == 0 && data["trees"].as_u64().unwrap() > 0;
        windows.push(data);
        if ready {
            break;
        }
    }
    let frames = 60 * (windows.len() as u64 + 1);
    report["settle"] = json!(windows);
    report["startup_frames"] = json!(frames);
    frames
}

fn compare(
    view: &View,
    gpu: &HostGpu,
    dir: &Path,
    ground: Value,
    mut create: impl FnMut(bool) -> Preview,
) -> Value {
    let mut report = json!({"ground":ground,"size":view.size});
    let mut frames = vec![];
    for (mode, enabled) in [("bare", false), ("roads", true)] {
        let mut preview = create(enabled);
        preview.set_weather(weather::conditions(90000., 0.));
        preview.set_celestial(&Phase::Cold.sky_at(view.lat, view.lon));
        let start = settle(view, &mut preview, gpu, &mut report[mode]);
        for (first, name, phase) in [
            (start, "day", Phase::Cold),
            (start + 60, "night", Phase::Night),
        ] {
            preview.set_celestial(&phase.sky_at(view.lat, view.lon));
            let (pixels, data) = view.sample(&mut preview, gpu, first);
            image::save_buffer(
                dir.join(format!("{}-{name}-{mode}.png", view.name)),
                &pixels,
                view.size[0],
                view.size[1],
                image::ColorType::Rgba8,
            )
            .unwrap();
            if matches!(view.name, "departure" | "threshold") && name == "day" {
                // The runway pavement sits between the threshold and aiming marks.
                let luma = |x: usize, y: usize| {
                    let rgb = &pixels[(1280 * y + x) * 4..][..3];
                    rgb.iter().map(|&v| i32::from(v)).sum::<i32>() / 3
                };
                report[mode]["runway_contrast"] = json!(if view.name == "departure" {
                    luma(624, 177) - luma(600, 215)
                } else {
                    luma(625, 40) - luma(610, 62)
                });
            }
            report[mode][name] = data;
            frames.push(pixels);
        }
        report[mode]["archive"] = summary(preview.read_stats());
    }
    report["changed"] = json!([
        difference(&frames[0], &frames[2]),
        difference(&frames[1], &frames[3])
    ]);
    report
}

fn check(pair: &Value) {
    assert!(pair["changed"][0].as_u64().unwrap() > 1000);
    assert!(pair["changed"][1].as_u64().unwrap() < 1000);
    let a = &pair["bare"];
    let b = &pair["roads"];
    assert!(a["archive"]["reads"].as_u64().unwrap() > 0);
    // Simultaneous cold misses can each open the archive before MapLibre
    // caches it. Allow only complete header + root pairs in the difference.
    let delta =
        |key: &str| b["archive"][key].as_i64().unwrap() - a["archive"][key].as_i64().unwrap();
    let reads = delta("reads");
    assert_eq!(reads % 2, 0);
    assert_eq!(
        delta("bytes"),
        reads / 2 * pair["ground"]["header_and_root_bytes"].as_i64().unwrap()
    );
    for scene in [a, b] {
        let last = scene["settle"].as_array().unwrap().last().unwrap();
        assert_eq!(last["reads"], 0);
        assert_eq!(last["upload_bytes"], 0);
        assert!(last["trees"].as_u64().unwrap() > 0);
    }
    for phase in ["day", "night"] {
        assert_eq!(a[phase]["reads"], 0);
        assert_eq!(b[phase]["reads"], 0);
        assert_eq!(a[phase]["trees"], b[phase]["trees"]);
        assert_eq!(a[phase]["lights"], b[phase]["lights"]);
    }
    assert!(b["night"]["lights"].as_u64().unwrap() > 0);
}

#[test]
#[ignore = "requires signed NYC roads, the base Earth bundle and a GPU"]
fn signed_road_drapes_share_the_building_archive() {
    let gpu = host();
    let dir = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let mut report = json!({});
    for (id, view) in [
        (
            "nyc-midtown",
            View {
                name: "park",
                lat: 40.7524,
                lon: -73.98365,
                altitude: 171.,
                pitch: 47.,
                size: [640, 360],
            },
        ),
        (
            "nyc-midtown",
            View {
                name: "park-hd",
                lat: 40.7524,
                lon: -73.98365,
                altitude: 171.,
                pitch: 47.,
                size: [1920, 1080],
            },
        ),
        (
            "nyc-midtown",
            View {
                name: "park-far",
                lat: 40.7524,
                lon: -73.98365,
                altitude: 730.,
                pitch: 60.,
                size: [640, 360],
            },
        ),
        (
            "nyc-laguardia",
            View {
                name: "field",
                lat: 40.7735,
                lon: -73.8895,
                altitude: 280.,
                pitch: 39.,
                size: [640, 360],
            },
        ),
    ] {
        report[view.name] = pair(&view, id, &gpu, &dir);
    }
    report["departure"] = departure(&gpu, &dir, false);
    report["threshold"] = departure(&gpu, &dir, true);
    std::fs::write(
        dir.join("roads.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    for pair in report.as_object().unwrap().values() {
        check(pair);
    }
    for view in ["threshold", "departure"] {
        for mode in ["bare", "roads"] {
            let sample = &report[view][mode];
            assert!(sample["archive"]["peak_bytes"].as_u64().unwrap() <= 512 << 10);
            assert!(sample["runway_contrast"].as_i64().unwrap() > 40);
        }
    }
}
