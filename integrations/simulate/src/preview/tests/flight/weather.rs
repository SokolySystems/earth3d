//! Evaluate Simulate's OTW effects independently of the scenery-only renderer.
use super::*;
use sim_geo::{ecef_to_geodetic, geodetic_to_ecef};
use sim_render::WeatherRenderFrame;
use sim_scenery::{CatalogVerticalDatum, LandingRunwayGeometry, RunwayLightGroupLevels};

fn runway(db: &sim_scenery::AirportDatabase) -> LandingRunwayGeometry {
    let (_, airport) = db.by_code("KLGA").unwrap();
    airport
        .landing_runway("22", CatalogVerticalDatum::OrthometricMslEgm96.into())
        .unwrap()
}

pub(super) fn approach(rwy: &LandingRunwayGeometry, ns: u64) -> ConformalFrameStamp {
    let threshold = Geodetic::from(rwy.threshold);
    let local = LocalFrame::at(&threshold);
    let bearing = rwy.true_bearing_rad;
    let forward = local.north() * bearing.cos() + local.east() * bearing.sin();
    let origin =
        ecef_to_geodetic(geodetic_to_ecef(&threshold) - forward * 1400.0 + local.up() * 95.0);
    let camera = VehicleState::level_flight(&origin, bearing, 70.0);
    let mount = CameraMount::oblique(DVec3::ZERO, 0.0, -4_f64.to_radians(), 0.0);
    conformal_stamp_from_vehicle(
        SimInstant::from_nanos(ns),
        &camera,
        &mount,
        DVec3::ZERO,
        symmetric_frustum(41_f64.to_radians(), 640, 360, 1.0, 300_000.0).unwrap(),
        egm96_undulation_m(origin.lat_rad, origin.lon_rad),
    )
    .unwrap()
}

pub(super) fn conditions(visibility: f32, rain: f32) -> SceneWeather {
    let mut sky = SceneWeather {
        frame: WeatherRenderFrame {
            visibility_m: visibility,
            precip_kind: u32::from(rain > 0.0),
            precip_rate_mm_h: rain,
            ..WeatherRenderFrame::CLEAR
        },
        ..SceneWeather::default()
    };
    sky.atmosphere.fog_extinction_per_m = 3.912 / visibility;
    sky.water.fog_extinction_per_m = sky.atmosphere.fog_extinction_per_m;
    sky.atmosphere.haze_density = 0.45;
    sky.atmosphere.precipitation = rain / 30.0;
    sky
}

pub(super) fn capture(
    view: &mut Preview,
    gpu: &HostGpu,
    mut sky: SceneWeather,
    eye: impl Fn(u64) -> ConformalFrameStamp,
    first: u64,
) -> Sample {
    let mut times = vec![];
    let before = view.read_stats();
    for i in 0..60 {
        let ns = (first + i) * 1_000_000_000 / 60;
        sky.frame.sim_time_s = i as f32 / 60.0;
        view.set_weather(sky);
        let start = Instant::now();
        view.render(Duration::from_nanos(ns), eye(ns)).unwrap();
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        times.push(start.elapsed().as_micros());
    }
    let after = view.read_stats();
    assert!(view.scene.last_sensor_stamp().is_none());
    assert_eq!(after.failed, 0);
    times.sort_unstable();
    Sample {
        pixels: view.read_rgba().unwrap(),
        data: json!({"street_instances":view.street_instances(),"p95_us":times[56],
        "reads":after.reads.wrapping_sub(before.reads),"bytes":after.bytes.wrapping_sub(before.bytes)}),
    }
}

pub(super) struct Sample {
    pub(super) pixels: Vec<u8>,
    pub(super) data: Value,
}

// Reject global frame changes. Count only lights that brighten in the
// projected runway and approach corridor for this fixed 640 x 360 camera.
fn brighter(off: &[u8], auto: &[u8], rows: std::ops::Range<usize>) -> usize {
    rows.flat_map(|y| (280..360).map(move |x| 4 * (640 * y + x)))
        .filter(|&i| (0..3).any(|k| auto[i + k].saturating_sub(off[i + k]) > 24))
        .count()
}

// White approach lights alone can survive a ridge masking both runway ends.
fn marker(off: &[u8], auto: &[u8], rows: std::ops::Range<usize>, channel: usize) -> usize {
    rows.flat_map(|y| (300..332).map(move |x| 4 * (640 * y + x)))
        .filter(|&i| {
            let bright = auto[i + channel];
            let other = auto[i + 1 - channel].max(auto[i + 2]);
            bright > 65
                && bright.saturating_sub(other) > 25
                && bright.saturating_sub(off[i + channel]) > 24
        })
        .count()
}

fn paired(view: &mut Preview, gpu: &HostGpu, rwy: &LandingRunwayGeometry, out: &Path) -> Value {
    let mut results = json!({});
    let mut first = 60;
    let mut prior: Option<Vec<u8>> = None;
    for (id, sky) in [
        ("clear", SceneWeather::default()),
        ("haze", conditions(4500.0, 0.0)),
        ("rain", conditions(4500.0, 18.0)),
    ] {
        let mut frames = vec![];
        let dark = Some(RunwayLightGroupLevels::OFF);
        for (label, levels, streets) in [
            ("off", dark, true),
            ("auto", None, true),
            ("airport", None, false),
            ("dark", dark, false),
        ] {
            view.set_street_lights(streets);
            view.set_runway_lighting(Some(rwy), levels);
            let sample = capture(view, gpu, sky, |ns| approach(rwy, ns), first);
            first += 60;
            image::save_buffer(
                out.join(format!("klga-{id}-{label}.png")),
                &sample.pixels,
                640,
                360,
                image::ColorType::Rgba8,
            )
            .unwrap();
            results[id][label] = sample.data;
            frames.push(sample.pixels);
        }
        results[id]["city_pixels"] = json!(difference(&frames[1], &frames[2]));
        results[id]["reference_red_end"] = json!(marker(&frames[3], &frames[2], 148..170, 0));
        results[id]["reference_green_threshold"] =
            json!(marker(&frames[3], &frames[2], 171..183, 1));
        results[id]["changed"] = json!(difference(&frames[0], &frames[1]));
        results[id]["runway"] = json!(brighter(&frames[0], &frames[1], 145..180));
        results[id]["approach"] = json!(brighter(&frames[0], &frames[1], 180..230));
        results[id]["red_end"] = json!(marker(&frames[0], &frames[1], 148..170, 0));
        results[id]["green_threshold"] = json!(marker(&frames[0], &frames[1], 171..183, 1));
        if let Some(previous) = prior.as_deref() {
            results[id]["weather_pixels"] = json!(difference(previous, &frames[0]));
        }
        prior = frames.into_iter().next();
    }
    results
}

#[test]
#[ignore = "requires a GPU and signed nyc-laguardia with 3DEP and street_lights"]
fn airport_weather() {
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let mut region = Region::open_blocking(&root, &trust, "nyc-laguardia").unwrap();
    let gpu = host();
    let db = Arc::new(sim_scenery::decode_builtin_airport_database().unwrap());
    let rwy = runway(&db);
    let datum = sim_scenery::RunwayDatum::new(db);
    let (scenery, ground) = benchmark_catalog(&region, Some(&datum));
    assert_eq!(ground["source"], "pmtiles");
    let rwy = datum.touchdown_plane(&rwy, scenery.vertical_datum());
    let mut view = region
        .preview(
            gpu.clone(),
            CockpitDeviceTier::Desktop,
            [640, 360],
            scenery.clone(),
            Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
        )
        .unwrap();
    view.set_celestial(&Phase::Cold.sky());
    let root_range = ranges::root_blocking(&region);
    let ledger = ranges::Reads::watch(&view);
    let mut day = capture(
        &mut view,
        &gpu,
        SceneWeather::default(),
        |ns| approach(&rwy, ns),
        0,
    );
    image::save_buffer(
        out.join("klga-noon.png"),
        &day.pixels,
        640,
        360,
        image::ColorType::Rgba8,
    )
    .unwrap();
    day.data["ranges"] = ledger.finish(&view, root_range);
    assert_eq!(view.street_instances(), 0);
    view.set_celestial(&Phase::Night.sky());
    let results = paired(&mut view, &gpu, &rwy, &out);
    let coverage = depth_control(&mut view, &gpu, &rwy);
    let reserved = view.street_payload_bytes();
    drop(view);
    let baseline = without_lamps(&mut region, &gpu, scenery, &rwy);
    let report = json!({"ground":ground,"noon":day.data,"without_layer":baseline.data,"depth_control":coverage,"street_payload_bytes":reserved,"runway":"KLGA 22","weather":results,"release":region.release_id(),"attribution":region.attribution()});
    std::fs::write(
        out.join("airport.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    assert_eq!(difference(&day.pixels, &baseline.pixels), 0);
    assert_eq!(
        day.data["ranges"]["payload"],
        baseline.data["ranges"]["payload"]
    );
    assert!(coverage["occluded"].as_u64().unwrap() > 0, "{coverage}");
    verify_lamps(&results);
}

fn verify_lamps(results: &Value) {
    let clear = results["clear"]["city_pixels"].as_u64().unwrap();
    assert!(clear > 100, "{results}");
    assert!(results["haze"]["city_pixels"].as_u64().unwrap() < clear);
    for phase in ["clear", "haze", "rain"] {
        let pair = &results[phase];
        assert!(pair["auto"]["street_instances"].as_u64().unwrap() > 0);
        assert_eq!(pair["auto"]["reads"], 0);
        assert_eq!(pair["airport"]["street_instances"], 0);
        assert_eq!(pair["airport"]["reads"], 0);
        assert!(pair["runway"].as_u64().unwrap() > 10, "{pair}");
        assert!(pair["approach"].as_u64().unwrap() > 10, "{pair}");
        for light in ["red_end", "green_threshold"] {
            let count = pair[light].as_u64().unwrap();
            let reference = pair[format!("reference_{light}")].as_u64().unwrap();
            assert!(
                count > 3 && count * 10 >= reference * 9,
                "{phase} {light} obscured: {pair}"
            );
        }
        if phase != "clear" {
            assert!(pair["weather_pixels"].as_u64().unwrap() > 10, "{pair}");
        }
    }
}

fn without_lamps(
    region: &mut Region,
    gpu: &HostGpu,
    scenery: Arc<CatalogScenery>,
    rwy: &LandingRunwayGeometry,
) -> Sample {
    region.set_otw_street_budget(0);
    let mut base = region
        .preview(
            gpu.clone(),
            CockpitDeviceTier::Desktop,
            [640, 360],
            scenery,
            Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
        )
        .unwrap();
    base.set_celestial(&Phase::Cold.sky());
    let ledger = ranges::Reads::watch(&base);
    let mut frame = capture(
        &mut base,
        gpu,
        SceneWeather::default(),
        |ns| approach(rwy, ns),
        0,
    );
    frame.data["ranges"] = ledger.finish(&base, ranges::root_blocking(region));
    assert_eq!(base.street_payload_bytes(), 0);
    assert!(base.scene.otw_depth_view().is_none());
    frame
}

// Reuse a real rendered frame. Compare the frozen color attachment under
// the actual depth, total occlusion and no occlusion, changing only depth.
fn depth_control(view: &mut Preview, gpu: &HostGpu, rwy: &LandingRunwayGeometry) -> Value {
    view.set_street_lights(false);
    view.set_runway_lighting(None, None);
    let baseline = capture(
        view,
        gpu,
        SceneWeather::default(),
        |ns| approach(rwy, ns),
        780,
    );
    view.set_street_lights(true);
    let redraw = |view: &mut Preview| {
        view.lamps
            .as_mut()
            .unwrap()
            .draw(&view.scene, StreetUploadBudget::default());
        view.read_rgba().unwrap()
    };
    let visible = difference(&baseline.pixels, &redraw(view));
    assert!(visible > 100);
    view.set_street_lights(false);
    let clean = capture(
        view,
        gpu,
        SceneWeather::default(),
        |ns| approach(rwy, ns),
        840,
    );
    view.set_street_lights(true);
    for z in [1., 0.] {
        clear_depth(view, gpu, z);
        if z == 1. {
            assert_eq!(difference(&redraw(view), &clean.pixels), 0);
        }
    }
    let unobstructed = difference(&clean.pixels, &redraw(view));
    json!({"visible":visible,"unobstructed":unobstructed,"occluded":unobstructed.saturating_sub(visible)})
}

pub(super) fn clear_depth(view: &Preview, gpu: &HostGpu, z: f32) {
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("depth control"),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: view.scene.otw_depth_view().unwrap(),
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(z),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        ..Default::default()
    }));
    gpu.queue.submit([encoder.finish()]);
}
