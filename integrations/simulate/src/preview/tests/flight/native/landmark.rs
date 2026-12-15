//! Replay the offline harbour wheel from the same application buffers used by the web viewer.
use super::super::weather::conditions;
use super::{city::Pose, *};
use std::fs;
mod cluster;
mod stereo;

const SIZE: [u32; 2] = [1280, 720];
const NEAR: Pose = Pose([60.16645, 24.95992, 62., 341.5, -15.]);
const FAR: Pose = Pose([60.172, 24.95945, 215., 180., -18.]);

fn file(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap())
}

fn emission(rgb: [u8; 3], [x, y, _]: [f32; 3]) -> [u8; 3] {
    match rgb {
        [222, 232, 242] if y < 2. => [0; 3],
        [222, 232, 242] if x.hypot(y - 21.) < 12. => [5, 20, 48],
        [222, 232, 242] => [32, 104, 204],
        [5, 74, 145] => [5, 62, 230],
        [5, 23, 43] | [26, 66, 107] => [247, 146, 38],
        _ => [0; 3],
    }
}

fn wheel_blocking(region: &Region, limit: u64) -> Landmark {
    if std::env::var_os("SIMULATE_LANDMARK_DIR").is_none() {
        let encoded = if limit <= 16 << 10 {
            20 << 10
        } else {
            64 << 10
        };
        return region
            .landmark_blocking("harbour-wheel", encoded, limit, emission)
            .unwrap()
            .unwrap();
    }
    let dir = file("SIMULATE_LANDMARK_DIR");
    let read = |name: &str| fs::read(dir.join(name)).unwrap();
    Landmark::decode(
        &read("tileset.json"),
        &read("coarse.glb"),
        Some(&read("fine.glb")),
        limit,
        emission,
    )
    .unwrap()
}

fn harbour() -> Arc<CatalogScenery> {
    let dir = file("SIMULATE_HARBOUR_DEM");
    let mut scenery = CatalogScenery::new();
    for x in 9327..=9328 {
        for y in 4741..=4743 {
            let tile = TileId { x, y, zoom: 14 };
            let dem =
                TerrariumTile::from_png_bytes(&fs::read(dir.join(format!("{x}-{y}.png"))).unwrap())
                    .unwrap();
            scenery.insert_elevation(tile, dem).unwrap();
        }
    }
    scenery
        .insert_imagery(
            TileId {
                x: 0,
                y: 0,
                zoom: 0,
            },
            ImageryRaster::new(16, 16, vec![120; 1024]).unwrap(),
        )
        .unwrap();
    Arc::new(scenery)
}

fn replay(region: &Region, gpu: &HostGpu, out: &Path, create: impl Fn() -> NativeScenery) -> Value {
    let mut map = create();
    let label = format!("{:?}", map.format()).to_lowercase();
    let site = wheel_blocking(region, 64 << 10);
    let mut report = json!({});
    let mut frames = std::collections::BTreeMap::new();
    for (index, id) in [
        "cold", "baseline", "noon", "noon-off", "dusk", "dusk-off", "night", "unlit", "haze",
        "haze-off", "rain", "far", "far-off", "away", "return", "reload", "limited", "removed",
    ]
    .into_iter()
    .enumerate()
    {
        match id {
            "noon" => map.set_landmark(Some(site.clone())),
            "reload" => {
                drop(map);
                map = create();
                map.set_landmark(Some(wheel_blocking(region, 64 << 10)));
            }
            "limited" => map.set_landmark(Some(wheel_blocking(region, 16 << 10))),
            "removed" => map.set_landmark(None),
            _ => {}
        }
        let pose = match id {
            "far" | "far-off" => FAR,
            "away" => Pose([60.16645, 24.95992, 62., 161.5, -15.]),
            _ => NEAR,
        };
        let weather = match id {
            "haze" | "haze-off" => conditions(350., 0.),
            "rain" => conditions(350., 24.),
            _ => SceneWeather::default(),
        };
        let phase = match id {
            "cold" | "baseline" | "noon" | "noon-off" => Phase::Cold,
            "dusk" | "dusk-off" => Phase::Dusk,
            _ => Phase::Night,
        };
        map.set_daylight(&phase.sky_at(pose.0[0], pose.0[1]))
            .unwrap();
        map.set_landmark_lights(id != "unlit" && !id.ends_with("-off"));
        let sample = air::observe(&mut map, gpu, weather, index as u64 * 60, |ns| pose.eye(ns));
        let stats = map.landmark_stats();
        report[id] = sample.data;
        report[id]["landmark"] = json!({"resident_bytes":stats.resident_bytes,"draws":stats.draws,"fine":stats.fine,"triangles":stats.triangles,"last_upload":stats.upload_bytes});
        image::save_buffer(
            out.join(format!("{label}-{id}.png")),
            &sample.pixels,
            SIZE[0],
            SIZE[1],
            image::ColorType::Rgba8,
        )
        .unwrap();
        frames.insert(id, sample.pixels);
    }
    differences(&mut report, &frames);
    report
}

fn differences(report: &mut Value, frames: &std::collections::BTreeMap<&str, Vec<u8>>) {
    for (a, b) in [
        ("noon", "noon-off"),
        ("dusk", "dusk-off"),
        ("far", "far-off"),
        ("haze", "haze-off"),
        ("baseline", "noon"),
        ("noon", "dusk"),
        ("dusk", "night"),
        ("night", "unlit"),
        ("night", "haze"),
        ("haze", "rain"),
        ("night", "return"),
        ("night", "reload"),
        ("night", "limited"),
        ("limited", "removed"),
    ] {
        report["difference"][format!("{a}-{b}")] = json!(difference(&frames[a], &frames[b]));
    }
}

fn verify(metrics: &Value) {
    for id in [
        "dusk-dusk-off",
        "far-far-off",
        "haze-haze-off",
        "baseline-noon",
        "night-unlit",
        "night-haze",
        "haze-rain",
        "limited-removed",
    ] {
        assert!(
            metrics["difference"][id].as_u64().unwrap() > 100,
            "{id} {metrics}"
        );
    }
    assert_eq!(metrics["difference"]["noon-noon-off"], 0);
    assert_eq!(metrics["away"]["landmark"]["draws"], 0);
    assert_eq!(metrics["return"]["landmark_upload_bytes"], 96);
    assert_eq!(metrics["unlit"]["uploads"], 96);
    assert_eq!(
        metrics["noon"]["uploads"],
        metrics["noon"]["landmark"]["resident_bytes"]
    );
    for id in ["night-return", "night-reload"] {
        assert!(
            metrics["difference"][id].as_u64().unwrap() < 1000,
            "{id} {metrics}"
        );
    }
    for id in ["dusk", "night", "unlit", "haze", "rain"] {
        assert_eq!(metrics[id]["reads"], 0);
        assert_eq!(metrics[id]["landmark"]["last_upload"], 0);
        assert_eq!(metrics[id]["landmark"]["fine"], true);
        assert_eq!(metrics[id]["landmark"]["draws"], 4);
    }
    for id in ["far", "limited"] {
        assert_eq!(metrics[id]["landmark"]["fine"], false);
        assert_eq!(metrics[id]["landmark"]["triangles"], 2604);
    }
    assert_eq!(metrics["night"]["landmark"]["triangles"], 5556);
    assert!(
        metrics["limited"]["landmark"]["resident_bytes"]
            .as_u64()
            .unwrap()
            <= 16 << 10
    );
    assert_eq!(metrics["removed"]["landmark"]["resident_bytes"], 0);
}

#[test]
#[ignore = "requires GPU, signed Helsinki subscription, harbour DEM and instanced wheel"]
fn harbour_replay() {
    let region = Region::open_blocking(
        &file("SIMULATE_EARTH3D_ROOT"),
        &file("SIMULATE_EARTH3D_TRUST"),
        "helsinki-port",
    )
    .unwrap();
    let gpu = host();
    let workers = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let out = file("SIMULATE_VISUAL_OUT_DIR");
    let scenery = harbour();
    let multi = std::env::var_os("SIMULATE_LANDMARK_CLUSTER").is_some();
    let near = if multi { cluster::VIEW } else { NEAR };
    let mut report = json!({"release":region.release_id(),"attribution":region.attribution(),"adapter":gpu.adapter.get_info().name,"near":near.0,"far":FAR.0,"viewport":SIZE,"samples":60,"formats":{}});
    if std::env::var_os("SIMULATE_LANDMARK_DIR").is_none() {
        report["landmarks"] = json!(region.landmark_ids().collect::<Vec<_>>());
    }
    let mut order = [BuildingFormat::Mvt, BuildingFormat::Mlt];
    if std::env::var_os("SIMULATE_MLT_FIRST").is_some() {
        order.reverse();
    }
    let mut rendered = Vec::new();
    for preferred in order {
        let options = NativeOptions {
            preferred,
            tier: CockpitDeviceTier::Desktop,
            budget: ReadBudget::new(2, 2 << 20).unwrap(),
        };
        if region.select_format(&options).unwrap() != preferred {
            continue;
        }
        let create = || {
            region
                .native_scenery(
                    gpu.clone(),
                    workers.handle().clone(),
                    SIZE,
                    scenery.clone(),
                    options.clone(),
                )
                .unwrap()
        };
        let metrics = if std::env::var_os("SIMULATE_LANDMARK_STEREO").is_some() {
            report["samples"] = json!(stereo::SAMPLES);
            stereo::replay(&region, &gpu, &out, create)
        } else if multi {
            cluster::replay(&region, &gpu, &out, create())
        } else {
            let sample = replay(&region, &gpu, &out, create);
            verify(&sample);
            sample
        };
        let label = format!("{preferred:?}");
        rendered.push(label.clone());
        report["order"] = json!(rendered);
        report["formats"][label] = metrics;
        fs::write(
            out.join("harbour.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    }
    assert!(report["formats"]["Mvt"].is_object());
    if cfg!(feature = "mlt") {
        assert!(report["formats"]["Mlt"].is_object());
        assert_eq!(rendered, order.map(|format| format!("{format:?}")));
    }
}
