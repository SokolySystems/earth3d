mod facade;
mod flight;

use glam::DVec3;
use maplibre::io::source_client::{ByteRange, HttpClient};
use sim_core::{CameraMount, SimInstant, VehicleState};
use sim_geo::{Geodetic, egm96_undulation_m};
use std::{path::PathBuf, time::Instant};

use super::*;
use sim_maplibre::{conformal_stamp_from_vehicle, symmetric_frustum};
use sim_scenery::{ImageryRaster, TerrariumTile, TileId};

fn host() -> HostGpu {
    host_for_trace(false)
}

fn host_for_trace(trace: bool) -> HostGpu {
    pollster::block_on(async {
        let instance = wgpu::Instance::default();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .expect("a real GPU");
        let mut descriptor = wgpu::DeviceDescriptor::default();
        if trace {
            descriptor.required_features |= adapter.features() & wgpu::Features::TIMESTAMP_QUERY;
        }
        let (device, queue) = adapter.request_device(&descriptor).await.unwrap();
        HostGpu {
            instance,
            adapter,
            device,
            queue,
        }
    })
}

fn benchmark_ground(region: &Region) -> (Arc<CatalogScenery>, Value) {
    benchmark_catalog(region, None)
}

fn benchmark_catalog(
    region: &Region,
    datum: Option<&sim_scenery::RunwayDatum>,
) -> (Arc<CatalogScenery>, Value) {
    let budget = ReadBudget::new(2, 512 * 1024).unwrap();
    let limit = std::env::var("SIMULATE_GROUND_MIB")
        .map(|v| v.parse::<u32>().unwrap())
        .unwrap_or(16);
    let start = Instant::now();
    let Some(ground) = region
        .ground_with_runways_blocking(&budget, u64::from(limit) << 20, datum)
        .unwrap()
    else {
        return (flat_ground(), json!({"source":"flat"}));
    };
    let elapsed = start.elapsed();
    let stats = budget.stats();
    let c = ground.scenery;
    let summary = json!({"source":"pmtiles","budget_mib":limit,"decoded_bytes":ground.decoded_bytes,
        "dem_tiles":c.elevation_tiles().count(),"dem_zoom":c.elevation_tiles().map(|id|id.zoom).max(),
        "imagery_tiles":c.imagery_tiles().count(),"imagery_zoom":c.imagery_tiles().map(|id|id.zoom).max(),
        "load_us":elapsed.as_micros(),"bytes":stats.bytes,"reads":stats.reads,"peak_bytes":stats.peak_bytes});
    assert_eq!(stats.failed, 0);
    assert!(stats.peak_bytes <= budget.capacity_bytes() as usize);
    (c, summary)
}

fn flat_ground() -> Arc<CatalogScenery> {
    let mut scenery = CatalogScenery::new();
    let tile = TileId {
        zoom: 0,
        x: 0,
        y: 0,
    };
    let dem = TerrariumTile::from_heights(16, 16, vec![0.0; 256]).unwrap();
    let ortho = ImageryRaster::new(16, 16, vec![120; 1024]).unwrap();
    scenery.insert_elevation(tile, dem).unwrap();
    scenery.insert_imagery(tile, ortho).unwrap();
    Arc::new(scenery)
}

#[test]
fn absent_subscription_fails_before_creating_a_map() {
    let missing = Path::new("no-such-earth3d-library");
    assert!(matches!(
        Region::open_blocking(missing, missing, "nyc-midtown"),
        Err(PreviewError::Subscription(_))
    ));
}

pub(crate) fn midtown_eye() -> ConformalFrameStamp {
    midtown_heading(29.8)
}

pub(crate) fn midtown_heading(degrees: f64) -> ConformalFrameStamp {
    let (lat, lon) = (40.746_f64, -73.994_f64);
    let undulation = egm96_undulation_m(lat.to_radians(), lon.to_radians());
    let geo = Geodetic::from_degrees(lat, lon, 245.0 + undulation);
    let vehicle = VehicleState::level_flight(&geo, degrees.to_radians(), 55.0);
    conformal_stamp_from_vehicle(
        SimInstant::START,
        &vehicle,
        &CameraMount::forward_nose(DVec3::ZERO),
        DVec3::ZERO,
        symmetric_frustum(58.0_f64.to_radians(), 640, 360, 1.0, 300_000.0).unwrap(),
        undulation,
    )
    .unwrap()
}

fn capture(mut view: Preview, device: &wgpu::Device) -> (Vec<u8>, Value) {
    let eye = midtown_eye();
    for frame in 0..90 {
        view.render(Duration::from_millis(16 * frame), eye).unwrap();
    }
    // Drain warm-up work, then wait for each submission independently so the
    // timings include GPU completion without measuring screenshot readback.
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let mut times = Vec::new();
    for frame in 90..190 {
        let start = Instant::now();
        view.render(Duration::from_millis(16 * frame), eye).unwrap();
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        times.push(start.elapsed().as_micros());
    }
    times.sort_unstable();
    assert!(view.color_view().is_some());
    assert!(view.scene.last_sensor_stamp().is_none());
    assert_eq!(view.scene.sensor_has_readback_buffer(), Some(false));
    (
        view.read_rgba().unwrap(),
        json!({
            "p50_us": times[49], "p95_us": times[94], "p99_us": times[98]
        }),
    )
}

fn check_reads(region: &Region, scenery: Arc<CatalogScenery>) {
    let offline = transport::Offline {
        gate: None,
        street_archive: None,
        budget: ReadBudget::for_tier(CockpitDeviceTier::Desktop),
        catalog: CatalogTileLoader::new(scenery),
        map: region.map.clone(),
        archive: region.archive.clone(),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async {
        let url = &region.archive;
        let range = ByteRange {
            offset: 0,
            length: 8,
        };
        assert_eq!(
            offline.fetch_range(url, range).await.unwrap(),
            b"PMTiles\x03"
        );
        assert!(offline.fetch(url).await.unwrap_err().is_not_found());
        assert!(
            offline
                .fetch_range(&format!("{url}?invalid"), range)
                .await
                .unwrap_err()
                .is_not_found()
        );
        assert!(
            offline
                .fetch_range(
                    url,
                    ByteRange {
                        offset: u64::MAX - 8,
                        length: 8
                    }
                )
                .await
                .is_err()
        );
        if let Some((mesh, _)) = &region.mesh {
            let mut dual = transport::Offline {
                archive: mesh.clone(),
                ..offline.clone()
            };
            assert!(
                dual.fetch_range(url, range)
                    .await
                    .unwrap_err()
                    .is_not_found()
            );
            dual.street_archive = Some(url.clone());
            for path in [url, mesh] {
                assert_eq!(dual.fetch_range(path, range).await.unwrap(), b"PMTiles\x03");
            }
            assert!(
                dual.fetch_range(&format!("{url}?invalid"), range)
                    .await
                    .unwrap_err()
                    .is_not_found()
            );
        }
        let loader = SharedLoader::new(offline);
        let tile = loader
            .fetch(&format!("pmtiles://{url}/15/9649/12315"))
            .await
            .unwrap();
        assert!(!tile.is_empty());
    });
}

#[test]
#[ignore = "requires a real GPU and SIMULATE_EARTH3D_ROOT / SIMULATE_EARTH3D_TRUST with signed nyc-midtown"]
fn signed_midtown_changes_otw_pixels_without_rendering_sensor() {
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let region = Region::open_blocking(&root, &trust, "nyc-midtown").unwrap();
    assert!(!region.attribution().is_empty());
    let gpu = host();
    let (catalog, ground) = benchmark_ground(&region);
    check_reads(&region, catalog.clone());
    let render = |region: &Region| {
        capture(
            region
                .preview(
                    gpu.clone(),
                    CockpitDeviceTier::Desktop,
                    [640, 360],
                    catalog.clone(),
                    Arc::new(UsdAircraftAsset::embedded_c172().unwrap()),
                )
                .unwrap(),
            &gpu.device,
        )
    };
    let (buildings, visible) = render(&region);
    let mut hidden = region;
    hidden.layer["layout"] = json!({"visibility":"none"});
    let (base, baseline) = render(&hidden);
    assert_eq!(buildings.len(), 640 * 360 * 4);
    assert_eq!(base.len(), buildings.len());
    let changed = buildings
        .as_chunks::<4>()
        .0
        .iter()
        .zip(base.as_chunks::<4>().0)
        .filter(|(a, b)| a.iter().zip(*b).take(3).any(|(x, y)| x.abs_diff(*y) > 24))
        .count();
    if let Some(out) = std::env::var_os("SIMULATE_VISUAL_OUT_DIR") {
        let stats = json!({
            "ground":ground, "release": hidden.release_id(), "attribution": hidden.attribution(),
            "adapter": gpu.adapter.get_info().name, "viewport": [640,360],
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "warmup_frames":90, "measured_frames":100, "changed_pixels":changed,
            "frame_to_gpu_completion":{"buildings":visible,"hidden":baseline}
        });
        std::fs::write(
            Path::new(&out).join("otw.json"),
            serde_json::to_vec_pretty(&stats).unwrap(),
        )
        .unwrap();
        for (name, pixels) in [("midtown", &buildings), ("baseline", &base)] {
            image::save_buffer(
                Path::new(&out).join(format!("{name}.png")),
                pixels,
                640,
                360,
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
    assert!(changed > 2000, "only {changed} changed pixels");
}

#[test]
fn uncovered_ground_is_muted_below_all_host_layers() {
    let endpoints = catalog_endpoints(&flat_ground());
    let host = truth_real_world_style(&endpoints).unwrap();
    let style = offline_style(&endpoints).unwrap();
    let (base, layers) = style.layers.split_first().unwrap();
    assert_eq!(base.type_, "background");
    assert!(!base.is_hidden());
    let fill = base.paint.as_ref().unwrap().get_color().unwrap();
    assert_eq!(fill.alpha, 1.0);
    // Drape clear channels feed an sRGB target as linear values.
    for channel in [fill.color.r, fill.color.g, fill.color.b] {
        assert!((0.2..0.45).contains(&channel));
    }
    assert!(
        layers
            .iter()
            .map(|v| &v.id)
            .eq(host.layers.iter().map(|v| &v.id))
    );
}
