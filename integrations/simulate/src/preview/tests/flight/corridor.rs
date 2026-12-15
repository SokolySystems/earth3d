//! Sample a public demonstration track independently of the subscription
//! footprint calculation. No publisher directory is required at replay time.
use super::*;
use earth3d_publish::library::route::{Options, Source};
use geographiclib_rs::{DirectGeodesic, Geodesic, InverseGeodesic};
use sim_maplibre::{FixId, FlightPlan, RouteFix};
use sim_scenery::ElevationSource;

pub(super) fn demonstration() -> FlightPlan {
    let fix = |id, lat_deg, lon_deg, alt| RouteFix {
        id: FixId(id),
        ident: String::new(),
        lat_deg,
        lon_deg,
        altitude_m: Some(alt),
    };
    FlightPlan {
        origin: Some([40.75, -73.99]),
        fixes: vec![
            fix(1, 40.78, -73.87, 800.),
            fix(2, 41.50, -72.55, 5100.),
            fix(3, 42.36, -71.01, 50.),
        ],
    }
}

struct Position {
    geo: Geodetic,
    bearing: f64,
}

fn samples(plan: &FlightPlan) -> Vec<Position> {
    let earth = Geodesic::wgs84();
    let mut track = Vec::new();
    let [mut lat, mut lon] = plan.origin.unwrap();
    let mut altitude = 500.;
    for fix in &plan.fixes {
        let (length, bearing, _, _): (f64, f64, f64, f64) =
            earth.inverse(lat, lon, fix.lat_deg, fix.lon_deg);
        let n = (length / 500.).ceil() as usize;
        let next = fix.altitude_m.unwrap().max(500.);
        for i in 0..n {
            let t = i as f64 / n as f64;
            let (a, b): (f64, f64) = earth.direct(lat, lon, bearing, length * t);
            track.push(Position {
                geo: Geodetic::from_degrees(a, b, altitude + (next - altitude) * t),
                bearing: bearing.to_radians(),
            });
        }
        lat = fix.lat_deg;
        lon = fix.lon_deg;
        altitude = next;
    }
    track.push(Position {
        geo: Geodetic::from_degrees(lat, lon, altitude),
        bearing: track.last().unwrap().bearing,
    });
    track
}

// Measure resident detail independently of the renderer's asynchronous uploads.
// The fixed replay samples more often than the route planner selects tiles.
fn resident_levels(catalog: &CatalogScenery, positions: &[Position]) -> Value {
    let mut terrain = std::collections::BTreeMap::<u8, usize>::new();
    let mut imagery = std::collections::BTreeMap::<u8, usize>::new();
    let mut approach = Vec::new();
    for (i, pos) in positions.iter().enumerate() {
        let deepest = |photo: bool| {
            (0..=22)
                .rev()
                .find(|&z| {
                    sim_scenery::project_to_tile(&pos.geo, z).is_some_and(|c| {
                        if photo {
                            catalog.imagery_tile(c.tile).is_some()
                        } else {
                            catalog.elevation_tile(c.tile).is_some()
                        }
                    })
                })
                .unwrap()
        };
        let z = deepest(true);
        let count = imagery.entry(z).or_default();
        *count = count.wrapping_add(1);
        let count = terrain.entry(deepest(false)).or_default();
        *count = count.wrapping_add(1);
        if positions.len() - i <= 21 {
            approach.push(z);
        }
    }
    json!({"terrain":terrain,"imagery":imagery,"arrival_imagery":approach})
}

fn render(
    view: &mut Preview,
    device: &wgpu::Device,
    positions: &[Position],
    out: &Path,
) -> (Vec<u128>, usize) {
    assert!(!view.ground_settled());
    let mut warmup = 0_usize;
    let mut times = Vec::new();
    for (i, position) in positions.iter().enumerate() {
        let ns = i as u64 * 1_000_000_000 / 60;
        let geo = position.geo;
        let camera = VehicleState::level_flight(&geo, position.bearing, 80.);
        let stamp = conformal_stamp_from_vehicle(
            SimInstant::from_nanos(ns),
            &camera,
            &CameraMount::oblique(DVec3::ZERO, 0., -52_f64.to_radians(), 0.),
            DVec3::ZERO,
            symmetric_frustum(58_f64.to_radians(), 640, 360, 1., 300_000.).unwrap(),
            egm96_undulation_m(geo.lat_rad, geo.lon_rad),
        )
        .unwrap();
        let start = Instant::now();
        view.render(Duration::from_nanos(ns), stamp).unwrap();
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        if i == 0 {
            image::save_buffer(
                out.join("cold.png"),
                &view.read_rgba().unwrap(),
                640,
                360,
                image::ColorType::Rgba8,
            )
            .unwrap();
            for _ in 0..60 {
                if view.ground_settled() {
                    break;
                }
                view.render(Duration::from_nanos(ns), stamp).unwrap();
                device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                warmup = warmup.wrapping_add(1usize);
            }
            assert!(view.ground_settled());
        } else {
            times.push(start.elapsed().as_micros());
        }
        assert_eq!(view.scene.last_otw_stamp().unwrap().instant, stamp.instant);
        assert!(view.scene.last_sensor_stamp().is_none());
        if i % 100 == 0 || i + 1 == positions.len() {
            image::save_buffer(
                out.join(format!("route-{i}.png")),
                &view.read_rgba().unwrap(),
                640,
                360,
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
    times.sort_unstable();
    (times, warmup)
}

#[test]
#[ignore = "requires a GPU and signed NYC–Boston route subscriptions including nyc-midtown"]
fn nyc_to_boston() {
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let library = Library::new(&root, &trust);
    let route = demonstration();
    let report =
        crate::flight_resources_blocking(&library, &route, Options::default(), Source::Installed)
            .unwrap();
    assert!(report.installed && report.ground_gaps.is_empty());
    assert_eq!(report.transfer_bytes, 0);
    let budget = ReadBudget::new(2, 512 * 1024).unwrap();
    let limit = std::env::var("SIMULATE_GROUND_MIB")
        .map(|v| v.parse::<u64>().unwrap())
        .unwrap_or(64)
        << 20;
    let start = Instant::now();
    let RouteScenery { ground, cities, .. } =
        RouteScenery::open_blocking(&library, &report, &route, &budget, limit, None).unwrap();
    let load_us = start.elapsed().as_micros();
    let stats = budget.stats();
    assert_eq!(stats.failed, 0);
    let c = ground.scenery;
    let positions = samples(&route);
    let mut elevations = Vec::new();
    for pos in &positions {
        let h = c.ground_height_m(&pos.geo).unwrap().unwrap();
        assert!(h.is_finite());
        elevations.push(h);
        assert!(c.imagery_luma_at(&pos.geo).unwrap().is_finite());
    }
    assert!(elevations.iter().any(|&h| h > 50.));
    let tiles = c.elevation_tiles().count() + c.imagery_tiles().count();
    assert_eq!(ground.decoded_bytes, tiles as u64 * 256 * 256 * 4);
    assert!(ground.decoded_bytes <= limit);
    let resident = resident_levels(&c, &positions);
    let gpu = host();
    let cities = cities.unwrap();
    assert!(cities.regions().count() >= 2);
    let mut view = cities
        .preview_with_budget(
            gpu.clone(),
            CockpitDeviceTier::Desktop,
            [640, 360],
            c,
            Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
            budget.clone(),
        )
        .unwrap();
    view.set_celestial(&Phase::Cold.sky());
    let (times, warmup) = render(&mut view, &gpu.device, &positions, &out);
    let all = view.read_stats();
    assert_eq!(all.failed, 0);
    assert!(all.peak_reads <= 2 && all.peak_bytes <= 512 * 1024);
    assert!(all.reads > stats.reads);

    let pct = |p: usize| times[(p * times.len()).div_ceil(100) - 1];
    let result = json!({"frames":positions.len(),"timed_frames":times.len(),"startup_redraws":warmup,"distance_m":report.length_m,"tiles":tiles,"resident_zoom_samples":resident,
        "decoded_bytes":ground.decoded_bytes,"load_us":load_us,"archive_bytes":stats.bytes,"archive_reads":stats.reads,
        "total_archive":summary(all),"peak_read_bytes":stats.peak_bytes,"p50_us":pct(50),"p95_us":pct(95),"p99_us":pct(99)});
    std::fs::write(
        out.join("route.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
}

#[test]
#[ignore = "requires the signed offline NYC–Boston sample library"]
fn route_snapshot_rejects_changed_release_and_handles_raster_only_flight() {
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let library = Library::new(&root, &trust);
    let budget = ReadBudget::new(2, 512 << 10).unwrap();
    let resolve = |plan: &FlightPlan| {
        crate::flight_resources_blocking(&library, plan, Options::default(), Source::Installed)
            .unwrap()
    };
    let mut plan = demonstration();
    let mut selection = resolve(&plan);
    let other = selection
        .regions
        .iter()
        .find(|r| r.region == "nyc-midtown")
        .unwrap()
        .release_id
        .clone();
    selection
        .regions
        .iter_mut()
        .find(|r| r.region == "nyc-laguardia")
        .unwrap()
        .release_id = other;
    assert!(
        matches!(RouteScenery::open_blocking(&library,&selection,&plan,&budget,64<<20,None),
        Err(PreviewError::Ground(GroundError::Changed(name))) if name=="nyc-laguardia")
    );
    assert_eq!(budget.stats().reads, 0);
    plan.origin = Some([41.5, -72.55]);
    plan.fixes.remove(0);
    plan.fixes.remove(0);
    let selection = resolve(&plan);
    assert!(
        selection.installed
            && selection.ground_gaps.is_empty()
            && !selection.vector_gaps.is_empty()
    );
    let snapshot =
        RouteScenery::open_blocking(&library, &selection, &plan, &budget, 64 << 20, None).unwrap();
    assert!(snapshot.cities.is_none());
    assert!(!snapshot.attribution().is_empty());
    assert!(snapshot.ground.scenery.elevation_tiles().count() > 0);
    assert_eq!(budget.stats().failed, 0);
}
