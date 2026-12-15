use super::*;
use street_view::{View, installation};

fn measure(view: &View, region: &Region, gpu: &HostGpu, dir: &Path) -> Value {
    let (scenery, ground) = benchmark_catalog(region, None);
    let start = Instant::now();
    let mut preview = region
        .preview(
            gpu.clone(),
            CockpitDeviceTier::Desktop,
            view.size,
            scenery,
            Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
        )
        .unwrap();
    let mut report = json!({"build_us":start.elapsed().as_micros(),"ground":ground,"size":view.size,"bytes":preview.street_payload_bytes()});
    let mut first = 0u64;
    for (name, phase, visibility) in [
        ("day", Phase::Cold, 90000.),
        ("dusk", Phase::Dusk, 90000.),
        ("night", Phase::Night, 90000.),
        ("fog", Phase::Night, 220.),
    ] {
        preview.set_celestial(&phase.sky_at(view.lat, view.lon));
        preview.set_weather(weather::conditions(visibility, 0.));
        let mut frames = vec![];
        for (mode, enabled) in [
            ("primed", true),
            ("off", false),
            ("lit", true),
            ("repeat", true),
        ] {
            preview.set_window_lights(enabled);
            let (pixels, mut data) = view.sample(&mut preview, gpu, first);
            first = first.wrapping_add(60);
            data["walls"] = json!(preview.window_segments());
            if mode == "lit" || mode == "off" {
                image::save_buffer(
                    dir.join(format!("{}-{name}-{mode}.png", view.name)),
                    &pixels,
                    view.size[0],
                    view.size[1],
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
            report[name][mode] = data;
            frames.push(pixels);
        }
        report[name]["changed"] = json!(difference(&frames[1], &frames[2]));
        report[name]["drift"] = json!(difference(&frames[2], &frames[3]));
        report[name]["added_rgb"] = json!(energy(&frames[2]) - energy(&frames[1]));
        if name == "night" {
            report["depth"] = depth_control(&mut preview, gpu);
        }
    }
    report["archive"] = summary(preview.read_stats());
    report
}

fn energy(pixels: &[u8]) -> i64 {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|[r, g, b, _]| i64::from(*r) + i64::from(*g) + i64::from(*b))
        .sum()
}

fn depth_control(preview: &mut Preview, gpu: &HostGpu) -> Value {
    // Reuse a real city frame. Removing either the wall depth or all visibility
    // must prevent additive emission, without drawing the trees a second time.
    preview.set_street_lights(false);
    preview.set_trees(false);
    let mut changed = Vec::new();
    for z in [1., 0.] {
        weather::clear_depth(preview, gpu, z);
        let before = preview.read_rgba().unwrap();
        preview
            .lamps
            .as_mut()
            .unwrap()
            .draw(&preview.scene, StreetUploadBudget::default());
        changed.push(difference(&before, &preview.read_rgba().unwrap()));
    }
    preview.set_street_lights(true);
    preview.set_trees(true);
    json!(changed)
}

#[test]
#[ignore = "requires signed NYC Midtown windows and a GPU"]
fn signed_midtown_windows() {
    let gpu = host();
    let dir = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let mut region = installation("nyc-midtown");
    region.set_otw_windows(true);
    region.set_otw_roads(true);
    let mut report = json!({});
    for view in [
        View {
            name: "park",
            lat: 40.7524,
            lon: -73.98365,
            altitude: 171.,
            pitch: 25.,
            size: [960, 540],
        },
        View {
            name: "city",
            lat: 40.750,
            lon: -73.989,
            altitude: 580.,
            pitch: 34.,
            size: [960, 540],
        },
        View {
            name: "hd",
            lat: 40.7524,
            lon: -73.98365,
            altitude: 171.,
            pitch: 25.,
            size: [1920, 1080],
        },
    ] {
        report[view.name] = measure(&view, &region, &gpu, &dir);
    }
    std::fs::write(
        dir.join("windows.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    for pair in report.as_object().unwrap().values() {
        assert_eq!(pair["depth"], json!([0, 0]));
        assert!(pair["bytes"].as_u64().unwrap() <= 40 << 20);
        assert_eq!(pair["day"]["lit"]["walls"], 0);
        assert_eq!(pair["day"]["changed"], 0);
        let night = pair["night"]["added_rgb"].as_i64().unwrap();
        assert!(pair["night"]["changed"].as_u64().unwrap() > 10000);
        let dusk = pair["dusk"]["added_rgb"].as_i64().unwrap();
        assert!(night > dusk && dusk > 0);
        assert!(pair["fog"]["added_rgb"].as_i64().unwrap() < night / 5);
        for phase in ["dusk", "night", "fog"] {
            let data = &pair[phase];
            assert_eq!(data["off"]["walls"], 0);
            assert_eq!(data["off"]["lights"], data["lit"]["lights"]);
            assert!(data["lit"]["walls"].as_u64().unwrap() > 0);
            assert_eq!(data["lit"]["upload_bytes"], 0);
            assert_eq!(data["lit"]["reads"], 0);
            assert_eq!(data["repeat"]["reads"], 0);
            assert!(data["drift"].as_u64().unwrap() < 100);
        }
    }
}

#[test]
#[ignore = "requires both signed NYC packs and a GPU"]
fn night_route_rebases_each_city_and_reuses_the_return_view() {
    let path = |k| PathBuf::from(std::env::var_os(k).unwrap());
    let library = Library::new(&path("SIMULATE_TREE_ROOT"), &path("SIMULATE_TREE_TRUST"));
    let maps: Vec<_> = ["nyc-midtown", "nyc-laguardia"]
        .map(|id| library.open_blocking(crate::resources::APP, id).unwrap())
        .into();
    let reads = ReadBudget::new(2, 512 << 10).unwrap();
    let points = [[-73.98365, 40.7524], [-73.883, 40.7632]];
    let ground = Ground::from_track_blocking(&maps, &points, &reads, 48 << 20, None).unwrap();
    let mut world = RouteScenery::assemble_blocking(ground, maps, None, &reads).unwrap();
    let cities = world.cities.as_mut().unwrap();
    cities.set_otw_windows(true);
    cities.set_otw_roads(true);
    let gpu = host();
    let mut preview = world
        .preview_with_budget(
            gpu.clone(),
            CockpitDeviceTier::Desktop,
            [960, 540],
            Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
            reads.clone(),
        )
        .unwrap();
    preview.set_weather(weather::conditions(90000., 0.));
    preview.set_celestial(&Phase::Night.sky());
    let out = path("SIMULATE_VISUAL_OUT_DIR");
    let mut report = json!({"payload":preview.street_payload_bytes()});
    let mut frames = Vec::new();
    for (name, lon, lat, alt, pitch, time) in [
        ("city", -73.98365, 40.7524, 171., 25., 0),
        ("airport", -73.883, 40.7632, 198., 24., 180),
        ("outside", -72.0, 41.0, 300., 45., 360),
        ("return", -73.98365, 40.7524, 171., 25., 540),
    ] {
        let view = View {
            name,
            lon,
            lat,
            altitude: alt,
            pitch,
            size: [960, 540],
        };
        preview.set_window_lights(true);
        let (_, warm) = view.sample(&mut preview, &gpu, time);
        preview.set_window_lights(false);
        let (bare, off) = view.sample(&mut preview, &gpu, time + 60);
        preview.set_window_lights(true);
        let (pixels, lit) = view.sample(&mut preview, &gpu, time + 120);
        image::save_buffer(
            out.join(format!("route-{name}.png")),
            &pixels,
            960,
            540,
            image::ColorType::Rgba8,
        )
        .unwrap();
        report[name] = json!({"warm":warm,"off":off,"lit":lit,"changed":difference(&pixels,&bare),"walls":preview.window_segments()});
        frames.push(pixels);
    }
    report["drift"] = json!(difference(&frames[0], &frames[3]));
    report["archive"] = summary(reads.stats());
    std::fs::write(
        out.join("window-route.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    assert_eq!(report["outside"]["walls"], 0);
    assert_eq!(report["return"]["warm"]["upload_bytes"], 0);
    assert_eq!(report["return"]["walls"], report["city"]["walls"]);
    assert!(
        report["airport"]["walls"].as_u64().unwrap() < report["city"]["walls"].as_u64().unwrap()
    );
    assert!(reads.stats().peak_bytes <= 512 << 10);
    for name in ["city", "airport", "return"] {
        assert!(report[name]["changed"].as_u64().unwrap() > 1000);
        assert_eq!(report[name]["lit"]["upload_bytes"], 0);
    }
    assert!(report["drift"].as_u64().unwrap() < 1000);
}
