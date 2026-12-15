use super::*;
use crate::resources::APP;
use std::path::PathBuf;

fn complete(panel: &mut ResourcePanel, lib: &Library, job: PanelJob) {
    let result = job.run_blocking(lib, None, ResourceAccess::Offline);
    assert!(panel.finish(result).is_none());
}

#[test]
fn page_select_cancel_and_remove_are_bound_to_the_drawn_region() {
    let temp = tempfile::tempdir().unwrap();
    let lib = Library::new(temp.path(), temp.path());
    for i in 0..9 {
        lib.set_interest_blocking(APP, &format!("map-{i}"), MapScope::Compact)
            .unwrap();
    }
    let mut panel = ResourcePanel::default();
    let job = panel.reload().unwrap();
    assert!(panel.reload().is_none());
    complete(&mut panel, &lib, job);
    let redraw = |panel: &mut ResourcePanel| {
        assert!(!panel.draw([2240, 1360], None, false).unwrap().is_empty());
    };
    redraw(&mut panel);
    assert!(panel.click([702., 370.]).is_none());
    assert_eq!(panel.selected, 7);
    redraw(&mut panel);
    panel.click([99., 570.]);
    assert_eq!(panel.selected, 8);
    redraw(&mut panel);
    panel.click([2000., 1140.]);
    assert!(panel.confirm);
    redraw(&mut panel);
    panel.click([1440., 870.]);
    assert!(!panel.confirm);
    assert_eq!(lib.interests_blocking(APP).unwrap().len(), 9);
    redraw(&mut panel);
    panel.click([2000., 1140.]);
    redraw(&mut panel);
    let remove = panel.click([1000., 880.]).unwrap();
    redraw(&mut panel);
    assert!(panel.hits.is_empty());
    complete(&mut panel, &lib, remove);
    let saved = lib.interests_blocking(APP).unwrap();
    assert_eq!(saved.len(), 8);
    assert_eq!(saved.last().unwrap().region, "map-7");
}

#[test]
fn a_host_withdrawing_permission_does_not_queue_a_download() {
    let temp = tempfile::tempdir().unwrap();
    let lib = Library::new(temp.path(), temp.path());
    let job = PanelJob(Request::Apply("city".into(), MapScope::Vector, true), None);
    let result = job
        .run_blocking(&lib, None, ResourceAccess::Offline)
        .unwrap();
    assert!(result.status.regions.is_empty());
    assert!(!temp.path().join("earth3d-v1").exists());
}

#[test]
#[ignore = "requires a signed NYC Midtown library and a real GPU"]
fn signed_panel_switches_layers_and_renders_the_simulate_overlay() {
    use std::fs;
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let keys = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let original = Library::new(&root, &keys);
    let mut view = ResourcePanel::default();
    let job = view.reload().unwrap();
    complete(&mut view, &original, job);
    let row = view
        .entries
        .iter()
        .position(|(s, _)| s == "nyc-midtown")
        .unwrap();
    assert!(row < PAGE);
    view.draw([1120, 680], None, false).unwrap();
    view.click([77., 236. + row as f32 * 57.]);
    let vertices = view.draw([1280, 800], None, false).unwrap();
    capture_blocking(vertices, "resources.png");
    // Exercise writes only against an isolated copy of the verified Midtown selection.
    let temp = tempfile::tempdir().unwrap();
    let src = root.join("earth3d-v1");
    let dst = temp.path().join("earth3d-v1");
    let dir = dst.join("apps/viewer/nyc-midtown");
    fs::create_dir_all(&dir).unwrap();
    fs::copy(
        src.join("apps/simulate/nyc-midtown/manifest.json"),
        dir.join("manifest.json"),
    )
    .unwrap();
    fs::create_dir_all(dst.join("objects")).unwrap();
    let map = original.open_blocking(APP, "nyc-midtown").unwrap();
    for art in &map.verified().manifest().artifacts {
        fs::copy(
            src.join("objects").join(&art.path),
            dst.join("objects").join(&art.path),
        )
        .unwrap();
    }
    let lib = Library::new(temp.path(), &keys);
    let job = view.reload().unwrap();
    complete(&mut view, &lib, job);
    for (n, scope) in [
        MapScope::Vector,
        MapScope::Compact,
        MapScope::Scenery,
        MapScope::Detailed,
    ]
    .into_iter()
    .enumerate()
    {
        view.draw([1120, 680], None, false).unwrap();
        assert!(!view.hits.iter().any(|h| h.control == Control::Download));
        view.click([500., 300. + 38. * n as f32]);
        assert_eq!(view.tier, Some(scope));
        view.draw([1120, 680], None, false).unwrap();
        let job = view.click([525., 570.]).unwrap();
        let result = job.run_blocking(
            &lib,
            None,
            ResourceAccess::Publisher {
                base: "missing",
                transfer_bytes: 1,
            },
        );
        assert!(view.finish(result).is_none());
        assert_eq!(
            lib.open_blocking(APP, "nyc-midtown")
                .unwrap()
                .verified()
                .scope(),
            scope
        );
        assert_eq!(view.status.as_ref().unwrap().usage.exclusive_bytes, 0);
    }
}

pub(super) fn capture_blocking(vertices: &[sim_render::VectorVertex], name: &str) {
    let gpu = pollster::block_on(sim_render::HeadlessGpu::new()).unwrap();
    let d = &gpu.device;
    let pass = pollster::block_on(sim_render::VectorScenePass::new(d)).unwrap();
    let mut target = sim_render::VectorTarget::new(d, "resources", 1280, 800).unwrap();
    let mut encoder = d.create_command_encoder(&Default::default());
    pass.encode(d, &gpu.queue, &mut encoder, &mut target, vertices)
        .unwrap();
    let buf = d.create_buffer(&wgpu::BufferDescriptor {
        label: Some("panel readback"),
        size: 1280 * 800 * 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        target.texture().as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(1280 * 4),
                rows_per_image: None,
            },
        },
        target.texture().size(),
    );
    gpu.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buf.slice(..)
        .map_async(wgpu::MapMode::Read, move |s| tx.send(s).unwrap());
    d.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().unwrap();
    let pixels = buf.slice(..).get_mapped_range().unwrap();
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 180)
            .count()
            > 2000
    );
    if let Some(out) = std::env::var_os("SIMULATE_VISUAL_OUT_DIR") {
        image::save_buffer(
            PathBuf::from(out).join(name),
            &pixels,
            1280,
            800,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    gpu.check_device().unwrap();
}

pub(super) fn midtown_index_blocking(root_out: &std::path::Path) -> (PathBuf, PathBuf) {
    use std::fs;
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let keys = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let region = "nyc-midtown";
    let map = Library::new(&root, &keys)
        .open_blocking(APP, region)
        .unwrap();
    let source = root.join("earth3d-v1");
    let receipt = fs::read(
        source
            .join("apps")
            .join(APP)
            .join(region)
            .join("manifest.json"),
    )
    .unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&receipt).unwrap();
    let envelope = &doc["earth3d_release"]["envelope"];
    let index = root_out.join("publisher");
    let dir = index.join(region);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("release.json"),
        serde_json::to_vec(envelope).unwrap(),
    )
    .unwrap();
    for (kind, name) in [
        (earth3d_core::ArtifactKind::Pmtiles, "buildings.pmtiles"),
        (earth3d_core::ArtifactKind::MeshPmtiles, "landmarks.pmtiles"),
    ] {
        let art = map
            .verified()
            .manifest()
            .artifacts
            .iter()
            .find(|a| a.kind == kind)
            .unwrap();
        fs::copy(source.join("objects").join(&art.path), dir.join(name)).unwrap();
    }
    (keys, index)
}

#[test]
#[ignore = "requires a signed NYC Midtown library and trust directory"]
fn signed_index_download_pauses_and_resumes_without_replacing_the_existing_tier() {
    let tmp = tempfile::tempdir().unwrap();
    let region = "nyc-midtown";
    let (keys, index) = midtown_index_blocking(tmp.path());
    let lib = Library::new(&tmp.path().join("download"), &keys);
    let mut ui = ResourcePanel::default();
    let job = ui.reload().unwrap();
    let initial = job
        .run_blocking(&lib, Some(&index), ResourceAccess::Offline)
        .unwrap();
    assert_eq!(initial.offers.len(), 1);
    assert_eq!(initial.status.storage.stored_bytes, 0);
    assert!(ui.finish(Ok(initial)).is_none());
    for (tier_row, limit, expected) in [
        (0, u64::MAX, MapScope::Vector),
        (1, 1, MapScope::Vector),
        (1, u64::MAX, MapScope::Compact),
    ] {
        ui.draw([1120, 680], None, true).unwrap();
        ui.click([520., 300. + 38. * tier_row as f32]);
        ui.draw([1120, 680], None, true).unwrap();
        let job = ui.click([703., 566.]).unwrap();
        let reply = job.run_blocking(
            &lib,
            Some(&index),
            ResourceAccess::Publisher {
                base: index.to_str().unwrap(),
                transfer_bytes: limit,
            },
        );
        assert!(ui.finish(reply).is_none());
        assert_eq!(
            lib.open_blocking(APP, region).unwrap().verified().scope(),
            expected
        );
        assert_eq!(lib.interests_blocking(APP).unwrap()[0].pending, limit == 1);
        assert_eq!(ui.notice.starts_with("PAUSED"), limit == 1);
    }
}

fn publish_corridor_blocking(
    root: &std::path::Path,
    trust: &std::path::Path,
    index: &std::path::Path,
) {
    use earth3d_core::ArtifactKind;
    use std::fs;
    let source = Library::new(root, trust);
    let store = root.join("earth3d-v1");
    for sub in source.subscriptions_blocking(APP).unwrap() {
        let region = &sub.region;
        let map = source.open_blocking(APP, region).unwrap();
        let active = fs::read(
            store
                .join("apps")
                .join(APP)
                .join(region)
                .join("manifest.json"),
        )
        .unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&active).unwrap();
        let dir = index.join(region);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("release.json"),
            serde_json::to_vec(&doc["earth3d_release"]["envelope"]).unwrap(),
        )
        .unwrap();
        for art in &map.verified().manifest().artifacts {
            let file = match art.kind {
                ArtifactKind::Pmtiles => "buildings.pmtiles",
                ArtifactKind::MeshPmtiles => "landmarks.pmtiles",
                ArtifactKind::ImageryPmtiles => "imagery.pmtiles",
                ArtifactKind::TerrainPmtiles => "terrain.pmtiles",
                _ => continue,
            };
            fs::copy(store.join("objects").join(&art.path), dir.join(file)).unwrap();
        }
    }
}

#[test]
#[ignore = "requires the signed NYC-Boston corridor, its GeoJSON route and a GPU"]
fn signed_corridor_panel_plans_pauses_installs_and_replays_without_publisher() {
    use earth3d_publish::library::route::{Options, read_geojson_blocking};
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let keys = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let fixes = read_geojson_blocking(&root.with_file_name("route.geojson")).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let index = temp.path().join("index");
    publish_corridor_blocking(&root, &keys, &index);
    let lib = Library::new(&temp.path().join("client"), &keys);
    let mut ui = ResourcePanel::default();
    let job = ui
        .load_route(
            fixes,
            Options {
                fit_quota: true,
                ..Options::default()
            },
        )
        .unwrap();
    let first = job
        .run_blocking(&lib, Some(&index), ResourceAccess::Offline)
        .unwrap();
    let coverage = first.coverage.as_ref().unwrap();
    assert_eq!(coverage.installed.as_ref().unwrap().ground_gaps.len(), 1);
    let plan = coverage.forecast.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(plan.regions.len(), 7);
    assert!(plan.ground_gaps.is_empty() && !plan.vector_gaps.is_empty());
    let needed = plan.transfer_bytes;
    assert_eq!(needed, plan.selected_bytes);
    assert!(ui.finish(Ok(first)).is_none());
    for limit in [15_000_000, u64::MAX] {
        assert!(!ui.forecast);
        ui.draw([1120, 680], None, true).unwrap();
        assert!(ui.click([792., 566.]).is_none());
        ui.draw([1120, 680], None, true).unwrap();
        assert!(ui.forecast);
        let job = ui.click([965., 566.]).unwrap();
        let reply = job.run_blocking(
            &lib,
            Some(&index),
            ResourceAccess::Publisher {
                base: index.to_str().unwrap(),
                transfer_bytes: limit,
            },
        );
        assert!(ui.finish(reply).is_none());
        if limit != u64::MAX {
            assert!(ui.notice.starts_with("PAUSED"));
            let status = lib.storage_blocking().unwrap();
            assert!(status.stored_bytes > 0 && status.stored_bytes <= limit);
            assert_eq!(status.subscriptions, 0);
        }
    }
    std::fs::remove_dir_all(&index).unwrap();
    assert_eq!(lib.storage_blocking().unwrap().stored_bytes, needed);
    let job = ui.reload().unwrap();
    complete(&mut ui, &lib, job);
    let local = ui.coverage.as_ref().unwrap().installed.as_ref().unwrap();
    assert!(local.ground_gaps.is_empty() && !local.vector_gaps.is_empty());
    assert_eq!(local.reused_bytes, needed);
    assert_eq!(local.transfer_bytes, 0);
    check_ground(&mut ui, &lib);
    capture_blocking(
        ui.draw([1280, 800], None, false).unwrap(),
        "ground-route.png",
    );
    ui.draw([1120, 680], None, false).unwrap();
    assert!(ui.click([662., 570.]).is_none());
    assert!(ui.vector);
    capture_blocking(ui.draw([1280, 800], None, false).unwrap(), "city-route.png");
    assert!(!ui.hits.iter().any(|h| h.control == Control::CheckGround));
    check_zoom(&mut ui);
    let job = ui.reload().unwrap();
    complete(&mut ui, &lib, job);
    assert!(ui.ground_check().is_none());
}

fn check_zoom(ui: &mut ResourcePanel) {
    let region = "nyc-midtown";
    let row = ui
        .entries
        .iter()
        .position(|(name, _)| name == region)
        .unwrap();
    let shape = ui
        .hits
        .iter()
        .find(|h| h.control == Control::Row(row) && !h.polygon.is_empty())
        .unwrap();
    let [x, y] = shape.polygon[0];
    let [r, t] = shape.polygon[2];
    let center = [(x + r) * 0.5, (y + t) * 0.5];
    assert!(ui.hover_changed(None, Some(center)));
    ui.click(center);
    assert_eq!(ui.entries[ui.selected].0, region);
    ui.draw([1120, 680], None, false).unwrap();
    ui.click([898., 194.]);
    assert!(ui.focus);
    capture_blocking(ui.draw([1280, 800], None, false).unwrap(), "zoom-route.png");
    ui.draw([1120, 680], None, false).unwrap();
    ui.click([1000., 194.]);
    assert!(!ui.map);
    assert_eq!(ui.entries[ui.selected].0, region);
}

fn check_ground(ui: &mut ResourcePanel, lib: &Library) {
    assert!(ui.ground_check().is_none());
    let budget = crate::ReadBudget::new(2, 512 << 10).unwrap();
    let run = |ui: &mut ResourcePanel, limit| {
        ui.ground_budget = Some((budget.clone(), limit));
        ui.draw([1120, 680], None, false).unwrap();
        let job = ui.click([974., 565.]).unwrap();
        complete(ui, lib, job);
    };
    run(ui, 1);
    assert!(matches!(
        ui.ground_check(),
        Some(Err(crate::GroundError::Capacity { .. }))
    ));
    assert_eq!(budget.stats().reads, 0);
    run(ui, 64 << 20);
    let check = ui.ground_check().unwrap().unwrap();
    assert!(check.terrain > 0 && check.imagery > 0);
    assert_eq!(
        check.decoded_bytes,
        (check.terrain + check.imagery) as u64 * 256 * 256 * 4
    );
    assert!(check.decoded_bytes <= 64 << 20);
    assert_eq!(check.samples, ui.coverage.as_ref().unwrap().samples.len());
    assert!(check.samples > 150);
    let stats = budget.stats();
    assert!(stats.reads > 0 && stats.failed == 0 && stats.peak_bytes <= 512 << 10);
}

#[test]
#[ignore = "requires the signed Earth bundle and a GPU"]
fn base_only_preflight_preserves_download_gaps_and_leaves_library_empty() {
    use earth3d_publish::library::route::{Options, Waypoint};
    let path = |name| PathBuf::from(std::env::var_os(name).unwrap());
    let base =
        crate::BaseEarth::open_blocking(&path("SIMULATE_BASE_EARTH"), &path("SIMULATE_BASE_TRUST"))
            .unwrap();
    let mut ui = ResourcePanel::default().with_base_earth(base);
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::new(tmp.path(), tmp.path());
    let points =
        [(-73.99, 40.75), (-72.55, 41.5), (-71.01, 42.36)].map(|(lon_deg, lat_deg)| Waypoint {
            lon_deg,
            lat_deg,
            altitude_m: None,
        });
    let job = ui.reload().unwrap();
    complete(&mut ui, &lib, job);
    assert!(ui.notice.contains("BASE EARTH READY"));
    capture_blocking(
        ui.draw([1280, 800], None, false).unwrap(),
        "base-details.png",
    );
    let job = ui.load_route(points.to_vec(), Options::default()).unwrap();
    complete(&mut ui, &lib, job);
    ui.draw([1120, 680], None, false).unwrap();
    assert!(ui.ground_check().is_none());
    let job = ui.click([974., 565.]).unwrap();
    complete(&mut ui, &lib, job);
    let snapshot = ui.coverage.as_ref().unwrap().installed.as_ref().unwrap();
    assert!(!snapshot.installed && !snapshot.ground_gaps.is_empty());
    assert!(ui.ground_check().unwrap().unwrap().used_base);
    assert!(std::fs::read_dir(tmp.path()).unwrap().next().is_none());
    capture_blocking(ui.draw([1280, 800], None, false).unwrap(), "base-check.png");
}
