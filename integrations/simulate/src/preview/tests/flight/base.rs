//! Exercise the host with only the local base and a real GPU.
mod airport;
mod cover;
mod igbp;
mod relief;
mod vicinity;
use super::*;
use earth3d_publish::library::route::Options;
use sim_scenery::ElevationSource;

pub(super) fn open_blocking() -> BaseEarth {
    let path = |name| PathBuf::from(std::env::var_os(name).unwrap());
    BaseEarth::open_blocking(&path("SIMULATE_BASE_EARTH"), &path("SIMULATE_BASE_TRUST")).unwrap()
}

#[test]
#[ignore = "requires the signed z6 Earth bundle and a GPU"]
fn standalone_world_displays_coast_mountain_airport_and_high_arctic() {
    let start = Instant::now();
    let base = open_blocking();
    let verify_ms = start.elapsed().as_millis();
    let gpu = host();
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let mut data = Vec::new();
    let mut images = Vec::new();
    for (name, lat, lon) in [
        ("jfk", 40.6413, -73.7781),
        ("iceland", 63.46, -19.01),
        ("everest", 27.9881, 86.925),
        ("svalbard", 78.22, 15.64),
    ] {
        let budget = ReadBudget::new(2, 512 << 10).unwrap();
        let start = Instant::now();
        let world = base.at_blocking(lon, lat, &budget, 16 << 20).unwrap();
        let load_ms = start.elapsed().as_millis();
        let ground = &world.ground;
        assert!(ground.decoded_bytes <= 16 << 20 && world.cities.is_none());
        assert!(world.attribution().contains("NOAA") && world.attribution().contains("NASA"));
        let geo = Geodetic::from_degrees(lat, lon, 0.);
        let h = ground.scenery.ground_height_m(&geo).unwrap().unwrap();
        assert!(ground.scenery.imagery_luma_at(&geo).unwrap().is_finite());
        if name == "everest" {
            assert!(h > 4500., "{h}");
        }
        if name == "jfk" {
            assert!(h < 100., "{h}");
        }
        let pixels = capture_location(&gpu, &world, lat, lon, budget.clone());
        image::save_buffer(
            out.join(format!("{name}.png")),
            &pixels,
            640,
            360,
            image::ColorType::Rgba8,
        )
        .unwrap();
        let s = budget.stats();
        assert!(s.reads > 0 && s.failed == 0 && s.peak_bytes <= 512 << 10);
        data.push(json!({"spot":name,"height":h,"load_ms":load_ms,"bytes":ground.decoded_bytes,"read_bytes":s.bytes,"reads":s.reads}));
        images.push(pixels);
    }
    std::fs::write(
        out.join("base.json"),
        serde_json::to_vec_pretty(&json!({"verify_ms":verify_ms,"scenes":data})).unwrap(),
    )
    .unwrap();
    assert!(images.array_windows().all(|[a, b]| a != b));
}

fn capture_location(
    gpu: &HostGpu,
    world: &RouteScenery,
    lat: f64,
    lon: f64,
    budget: ReadBudget,
) -> Vec<u8> {
    let mut view = world
        .preview_with_budget(
            gpu.clone(),
            CockpitDeviceTier::Desktop,
            [640, 360],
            Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
            budget,
        )
        .unwrap();
    view.set_celestial(&Phase::Cold.sky_at(lat, lon));
    let geo = Geodetic::from_degrees(lat, lon, 55_000.);
    let vehicle = VehicleState::level_flight(&geo, 0., 120.);
    let eye = conformal_stamp_from_vehicle(
        SimInstant::START,
        &vehicle,
        &CameraMount::oblique(DVec3::ZERO, 0., -72_f64.to_radians(), 0.),
        DVec3::ZERO,
        symmetric_frustum(58_f64.to_radians(), 640, 360, 1., 600_000.).unwrap(),
        0.,
    )
    .unwrap();
    for i in 0..40 {
        view.render(Duration::from_millis(i * 16), eye).unwrap();
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        if view.ground_settled() {
            break;
        }
    }
    assert!(view.ground_settled());
    view.read_rgba().unwrap()
}

#[test]
#[ignore = "requires the signed Earth bundle and NYC-Boston subscriptions"]
fn flight_blends_only_when_local_coverage_has_gaps() {
    let base = open_blocking();
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let lib = Library::new(&root, &trust);
    let tmp = tempfile::tempdir().unwrap();
    let empty = Library::new(tmp.path(), tmp.path());
    let budget = ReadBudget::new(2, 512 << 10).unwrap();
    assert!(base.at_blocking(0., 87., &budget, 16 << 20).is_err());
    assert!(base.at_blocking(0., 0., &budget, 1).is_err());
    assert_eq!(budget.stats().reads, 0);
    let mut flight = corridor::demonstration();
    let fly = |library: &Library, plan: &sim_maplibre::FlightPlan| {
        base.flight_blocking(library, plan, Options::default(), &budget, 32 << 20, None)
            .unwrap()
    };
    let only = fly(&empty, &flight);
    assert!(only.cities.is_none() && only.attribution().contains("Blue Marble"));
    assert!(std::fs::read_dir(tmp.path()).unwrap().next().is_none());
    let full = fly(&lib, &flight);
    assert!(full.cities.is_some() && !full.attribution().contains("Blue Marble"));
    flight.fixes[2].lat_deg = 43.2;
    let mixed = fly(&lib, &flight);
    assert!(mixed.cities.is_some() && mixed.attribution().contains("Blue Marble"));
    assert!(mixed.ground.decoded_bytes <= 32 << 20);
    assert!(mixed.ground.scenery.imagery_tiles().any(|t| t.zoom == 15));
    let outside = Geodetic::from_degrees(43.2, -71.01, 0.);
    assert!(mixed.ground.scenery.imagery_luma_at(&outside).is_some());
    assert_eq!(budget.stats().failed, 0);
}
