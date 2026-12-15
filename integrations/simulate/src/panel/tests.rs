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
    let job = PanelJob(Request::Apply("city".into(), MapScope::Vector, true));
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
    capture_blocking(vertices);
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

fn capture_blocking(vertices: &[sim_render::VectorVertex]) {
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
            PathBuf::from(out).join("resources.png"),
            &pixels,
            1280,
            800,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    gpu.check_device().unwrap();
}

#[test]
#[ignore = "requires a signed NYC Midtown library and trust directory"]
fn signed_index_download_pauses_and_resumes_without_replacing_the_existing_tier() {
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
    let tmp = tempfile::tempdir().unwrap();
    let index = tmp.path().join("publisher");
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
