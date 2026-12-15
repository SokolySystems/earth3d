//! Measure the added draw against an identical host frame with tree submission disabled.
use super::*;

fn installation(region: &str) -> Region {
    let path = |k| PathBuf::from(std::env::var_os(k).unwrap());
    Region::open_blocking(
        &path("SIMULATE_TREE_ROOT"),
        &path("SIMULATE_TREE_TRUST"),
        region,
    )
    .unwrap()
}

struct View {
    name: &'static str,
    size: [u32; 2],
    lat: f64,
    lon: f64,
    altitude: f64,
    pitch: f64,
}

impl View {
    fn eye(&self, ns: u64) -> ConformalFrameStamp {
        let location = Geodetic::from_degrees(self.lat, self.lon, self.altitude);
        conformal_stamp_from_vehicle(
            SimInstant::from_nanos(ns),
            &VehicleState::level_flight(&location, 0., 55.),
            &CameraMount::oblique(DVec3::ZERO, 0., -self.pitch.to_radians(), 0.),
            DVec3::ZERO,
            symmetric_frustum(54_f64.to_radians(), self.size[0], self.size[1], 1., 300000.)
                .unwrap(),
            egm96_undulation_m(location.lat_rad, location.lon_rad),
        )
        .unwrap()
    }

    fn sample(&self, preview: &mut Preview, gpu: &HostGpu, first: u64) -> (Vec<u8>, Value) {
        let before = preview.read_stats();
        let mut times = Vec::new();
        let mut peak = 0;
        let mut upload = 0;
        for frame in first..first + 60 {
            let ns = frame * 1_000_000_000 / 60;
            let start = Instant::now();
            preview
                .render(Duration::from_nanos(ns), self.eye(ns))
                .unwrap();
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            times.push(start.elapsed().as_micros());
            let amount = preview.street_upload_bytes();
            peak = peak.max(amount);
            upload += amount;
        }
        times.sort_unstable();
        let stats = preview.read_stats();
        assert!(peak <= 65536 && stats.failed == 0);
        let data = json!({"trees":preview.tree_instances(),"lights":preview.street_instances(),
            "reads":stats.reads-before.reads,"bytes":stats.bytes-before.bytes,
            "p50_us":times[29],"p95_us":times[56],"max_us":times[59],"upload_bytes":upload,"peak_bytes":peak});
        (preview.read_rgba().unwrap(), data)
    }

    fn run(&self, region: &Region, gpu: &HostGpu, dir: &Path) -> Value {
        let (scenery, ground) = benchmark_catalog(region, None);
        let mut preview = region
            .preview(
                gpu.clone(),
                CockpitDeviceTier::Desktop,
                self.size,
                scenery,
                Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
            )
            .unwrap();
        let mut report =
            json!({"ground":ground,"payload":preview.street_payload_bytes(),"size":self.size});
        assert!(preview.street_payload_bytes() <= 40 << 20);
        preview.set_celestial(&Phase::Night.sky_at(self.lat, self.lon));
        preview.set_weather(weather::conditions(90000., 0.));
        let (_, warm) = self.sample(&mut preview, gpu, 0);
        report["warm"] = warm;
        if self.name == "laguardia" {
            report["min_clearance_m"] = preview.runway_clearances();
        }
        let mut first = 60;
        for (name, phase) in [("day", Phase::Cold), ("night", Phase::Night)] {
            preview.set_celestial(&phase.sky_at(self.lat, self.lon));
            let mut frames = vec![];
            for (mode, enabled) in [("bare", false), ("trees", true), ("repeat", true)] {
                preview.set_trees(enabled);
                let (pixels, data) = self.sample(&mut preview, gpu, first);
                first = first.wrapping_add(60);
                if mode != "repeat" {
                    image::save_buffer(
                        dir.join(format!("{}-{name}-{mode}.png", self.name)),
                        &pixels,
                        self.size[0],
                        self.size[1],
                        image::ColorType::Rgba8,
                    )
                    .unwrap();
                }
                report[name][mode] = data;
                frames.push(pixels);
            }
            report[name]["changed"] = json!(difference(&frames[0], &frames[1]));
            report[name]["active_pixels"] = json!(
                frames[0]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(frames[1].as_chunks::<4>().0)
                    .filter(|(a, b)| a
                        .iter()
                        .zip(b.iter())
                        .take(3)
                        .any(|(x, y)| x.abs_diff(*y) > 5))
                    .count()
            );
            report[name]["unstable"] = json!(frames[1] != frames[2]);
        }
        report
    }
}

#[test]
#[ignore = "requires signed NYC Midtown and LaGuardia z13 tree packs and a GPU"]
fn signed_stands_draw_in_day_and_night_without_new_reads() {
    let gpu = host();
    let dir = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let mut report = json!({});
    for (id, view) in [
        (
            "nyc-midtown",
            View {
                name: "bryant",
                lat: 40.7524,
                lon: -73.98365,
                altitude: 171.,
                pitch: 47.,
                size: [640, 360],
            },
        ),
        (
            "nyc-laguardia",
            View {
                name: "laguardia",
                lat: 40.7735,
                lon: -73.8895,
                altitude: 280.,
                pitch: 39.,
                size: [640, 360],
            },
        ),
    ] {
        report[view.name] = view.run(&installation(id), &gpu, &dir);
    }
    std::fs::write(
        dir.join("trees.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    for end in ["04", "13"] {
        assert!(
            report["laguardia"]["min_clearance_m"][end]
                .as_f64()
                .unwrap()
                >= 75.
        );
    }
    for city in ["bryant", "laguardia"] {
        let data = &report[city];
        for phase in ["day", "night"] {
            let pair = &data[phase];
            assert_eq!(pair["bare"]["trees"], 0);
            assert!(pair["trees"]["trees"].as_u64().unwrap() > 0);
            assert_eq!(pair["repeat"]["reads"], 0);
            assert_eq!(pair["repeat"]["upload_bytes"], 0);
            assert_eq!(pair["unstable"], false);
            assert_eq!(pair["bare"]["lights"], pair["trees"]["lights"]);
            assert!(pair["active_pixels"].as_u64().unwrap() > 1_000);
        }
        assert!(data["day"]["changed"].as_u64().unwrap() > 1000);
        assert!(data["night"]["changed"].as_u64().unwrap() > 0);
        assert_eq!(data["day"]["trees"]["lights"], 0);
        assert!(data["night"]["trees"]["lights"].as_u64().unwrap() > 0);
    }
}

#[test]
#[ignore = "requires the signed NYC tree pack and a GPU supporting 3840x2160"]
fn high_resolution_stands_share_depth_and_stay_resident() {
    let gpu = host();
    let region = installation("nyc-midtown");
    let dir = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let mut report = json!({});
    for (name, size) in [("bryant-hd", [1920, 1080]), ("bryant-4k", [3840, 2160])] {
        let view = View {
            name,
            size,
            lat: 40.7524,
            lon: -73.98365,
            altitude: 171.,
            pitch: 47.,
        };
        let data = view.run(&region, &gpu, &dir);
        let points = data["night"]["trees"]["trees"].as_u64().unwrap()
            + data["night"]["trees"]["lights"].as_u64().unwrap();
        // The viewport can request a subset of the signed window. Reserve
        // capacity once so a pan never reallocates the point buffers.
        let capacity: u64 = region
            .map
            .verified()
            .manifest()
            .vector_layers
            .iter()
            .filter(|info| matches!(info.id.as_str(), "trees" | "street_lights"))
            .map(|info| info.feature_count as u64)
            .sum();
        assert!(points > 0 && points <= capacity);
        assert_eq!(data["warm"]["upload_bytes"], points * 16);
        let bytes = u64::from(size[0]) * u64::from(size[1]) * 4 + capacity * 32 + 2 * 96;
        assert_eq!(data["payload"], bytes);
        for phase in ["day", "night"] {
            assert_eq!(data[phase]["repeat"]["reads"], 0);
            assert_eq!(data[phase]["repeat"]["upload_bytes"], 0);
            assert_eq!(data[phase]["unstable"], false);
            assert!(data[phase]["active_pixels"].as_u64().unwrap() > 10_000);
        }
        report[name] = data;
    }
    std::fs::write(
        dir.join("high.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
}
