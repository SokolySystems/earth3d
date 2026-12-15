use super::*;
use crate::{
    ResourceAccess,
    panel::{Control, tests::capture_blocking},
};
use earth3d_core::{ArtifactKind, ArtifactRecord};
use earth3d_publish::{
    download::release::{MapScope, sign_resumable_release_blocking},
    hash_file_sha256,
    library::Source,
};
use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const REGION: &str = "sample-city";
const FILE: &str = "buildings.pmtiles";

const EDGE: u32 = 16;
const PER_TILE: u32 = 1024;

fn tile(index: u32) -> Vec<u8> {
    use fast_mvt::{MvtCoord, MvtGeomType, MvtLayerBuilder};
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;
    let mut layer = MvtLayerBuilder::new("buildings").unwrap();
    for i in 0..PER_TILE {
        let id = u64::from(index * PER_TILE + i);
        let digest = ring::digest::digest(&ring::digest::SHA256, &id.to_le_bytes());
        let [a, b, c, d, h, ..] = *digest.as_ref() else {
            panic!("short digest")
        };
        let x = (i % 32) as i32 * 128 + i32::from(a % 32);
        let y = (i / 32) as i32 * 128 + i32::from(b % 32);
        let r = x + 32 + i32::from(c % 60);
        let t = y + 32 + i32::from(d % 60);
        let coords = [(x, y), (r, y), (r, t), (x, t), (x, y)].map(|(x, y)| MvtCoord { x, y });
        let mut feature = layer.feature_of(MvtGeomType::Polygon);
        feature
            .id(Some(id))
            .tag_uint("height", u64::from(h) + 5)
            .unwrap()
            .ring(coords, true)
            .unwrap();
        layer = feature.end();
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&layer.encode()).unwrap();
    encoder.finish().unwrap()
}

fn archive(path: &Path, edge: u32) -> ArtifactRecord {
    use pmtiles_write::{Compression, PmTilesWriter, TileCoord, TileId, TileType};
    let mut writer = PmTilesWriter::new(TileType::Mvt)
        .min_zoom(14)
        .max_zoom(14)
        .internal_compression(Compression::Gzip)
        .tile_compression(Compression::Gzip)
        .metadata(r#"{"format":"pbf"}"#)
        .create(fs::File::create(path).unwrap())
        .unwrap();
    let mut ids = (0..edge * edge)
        .map(|i| TileId::from(TileCoord::new(14, 4817 + i % edge, 6150 + i / edge).unwrap()))
        .collect::<Vec<_>>();
    ids.sort_unstable();
    for (index, id) in ids.into_iter().enumerate() {
        writer
            .add_raw_tile(TileCoord::from(id), &tile(index as u32))
            .unwrap();
    }
    writer.finalize().unwrap();
    let (size_bytes, sha256_hex) = hash_file_sha256(path).unwrap();
    ArtifactRecord {
        kind: ArtifactKind::Pmtiles,
        path: FILE.into(),
        size_bytes,
        sha256_hex,
        ipfs_cid: None,
    }
}

fn publish(root: &Path) -> (Library, Library, String) {
    publish_grid(root, 1)
}

fn publish_grid(root: &Path, edge: u32) -> (Library, Library, String) {
    let parent = root.join("publisher");
    let dir = parent.join(REGION);
    let keys = root.join("keys");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir(&keys).unwrap();
    let source = dir.join(FILE);
    let features = edge * edge * PER_TILE;
    let lon = |x: u32| f64::from(x) * 360. / 16384. - 180.;
    let lat = |y: u32| {
        (std::f64::consts::PI * (1. - f64::from(y) / 8192.))
            .sinh()
            .atan()
            .to_degrees()
    };
    let manifest = json!({
        "schema_version":2, "region_id":REGION, "created_utc":"2026-01-01T00:00:00Z",
        "license":"CC0","attribution":"sample","bounds":[lon(4817),lat(6150+edge),lon(4817+edge),lat(6150)],
        "sources":[{"source":"sample","license":"CC0","reference":"local","feature_count":features}],
        "artifacts":[archive(&source,edge)],
        "stats":{"building_count":features,"building_part_count":0,"airport_clipped_count":0,
            "max_height_m":260.0,"pmtiles_tile_count":edge*edge,"tiles3d_glb_count":0}
    });
    let path = dir.join("manifest.json");
    fs::write(&path, manifest.to_string()).unwrap();
    let policy = json!({
        "region_id":REGION,"revision":1,"manifest_sha256":hash_file_sha256(&path).unwrap().1,
        "valid_from":"2000-01-01T00:00:00Z","expires":"9999-01-01T00:00:00Z",
        "layers":{(FILE):{"origin":"generated","uses":["offline","redistribute","peer_share"],"share_alike":false}}
    });
    let grant = root.join("policy.json");
    fs::write(&grant, policy.to_string()).unwrap();
    let key = root.join("key.der");
    fs::write(
        &key,
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .unwrap()
            .as_ref(),
    )
    .unwrap();
    let (_, public) = sign_resumable_release_blocking(&dir, &grant, &key).unwrap();
    let trust = json!({"region_id":REGION,"keys":[public],"min_revision":1});
    fs::write(keys.join(format!("{REGION}.json")), trust.to_string()).unwrap();
    let host = Library::new(&root.join("host"), &keys);
    let guest = Library::new(&root.join("guest"), &keys);
    let base = parent.to_str().unwrap();
    host.sync_blocking(APP, REGION, MapScope::Vector, Source::Publisher(base))
        .unwrap();
    guest
        .set_interest_blocking(APP, REGION, MapScope::Vector)
        .unwrap();
    fs::remove_file(source).unwrap();
    (host, guest, base.into())
}

fn network() -> LocalNetwork {
    #[allow(
        deprecated,
        reason = "use the ring backend selected by the standalone LAN build without installing a global TLS provider"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    LocalNetwork {
        address: Some(Ipv4Addr::LOCALHOST),
        conditions: Conditions {
            idle: true,
            external_power: true,
            unmetered: true,
        },
        provider,
    }
}

fn show(ui: &mut ResourcePanel, online: bool, capture: bool, name: &str) {
    let vertices = ui.draw([1280, 800], None, online).unwrap();
    if capture {
        capture_blocking(vertices, name);
    }
}

fn hit(ui: &ResourcePanel, action: Action) -> Option<[f32; 2]> {
    let [x, y, w, h] = ui
        .hits
        .iter()
        .find(|h| h.control == Control::Device(action))?
        .bounds;
    Some([x + w / 2., y + h / 2.])
}

fn press(ui: &mut ResourcePanel, action: Action) -> Option<PanelJob> {
    ui.draw([1280, 800], None, true).unwrap();
    ui.click(hit(ui, action).unwrap())
}

fn open(lib: &Library, region: &str) -> ResourcePanel {
    let mut ui = ResourcePanel::default();
    ui.set_local_network(Some(network()));
    let job = ui.reload().unwrap();
    assert!(
        ui.finish(job.run_blocking(lib, None, ResourceAccess::Offline))
            .is_none()
    );
    let row = ui.entries.iter().position(|(s, _)| s == region).unwrap();
    ui.choose(row);
    let job = press(&mut ui, Action::Open).unwrap();
    assert!(
        ui.finish(job.run_blocking(lib, None, ResourceAccess::Offline))
            .is_none()
    );
    ui
}

fn event(ui: &mut ResourcePanel) -> &Phase {
    let live = ui.devices.live.as_mut().unwrap();
    live.apply(live.events.recv_timeout(Duration::from_secs(10)).unwrap());
    &live.phase
}

fn invitation(ui: &mut ResourcePanel, capture: bool, mode: Action, rate: u64) -> PanelJob {
    show(ui, false, false, "");
    assert!(hit(ui, Action::Invite).is_none() && hit(ui, Action::Advertise).is_none());
    press(ui, Action::Rate(rate));
    press(ui, Action::Minutes(5));
    press(ui, Action::Network);
    show(ui, false, capture, "local-offer.png");
    press(ui, mode).unwrap()
}

fn exercise(capture: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let (host, guest, base) = publish(tmp.path());
    install(&host, &guest, &base, capture, Action::Invite, 1);
}

fn install(
    host: &Library,
    guest: &Library,
    base: &str,
    capture: bool,
    mode: Action,
    rate: u64,
) -> Box<earth3d_publish::library::MirrorProgress> {
    let mut sender = open(host, REGION);
    let mut receiver = open(guest, REGION);
    let offer = invitation(&mut sender, capture, mode, rate);
    press(&mut receiver, Action::Receive(true));
    let report = std::thread::scope(|scope| {
        let mut a = sender;
        let mut b = receiver;
        let sending = scope.spawn(|| offer.run_blocking(host, None, ResourceAccess::LocalDevices));
        let join = select(&mut a, &mut b, guest, base, capture);
        let receiving = scope.spawn(|| {
            join.run_blocking(
                guest,
                None,
                ResourceAccess::Publisher {
                    base,
                    transfer_bytes: 16 << 20,
                },
            )
        });
        let Phase::Match(first) = event(&mut a) else {
            panic!("missing host comparison")
        };
        let Phase::Match(second) = event(&mut b) else {
            panic!("missing recipient comparison")
        };
        assert_eq!(first.fingerprint(), second.fingerprint());
        assert!(guest.open_blocking(APP, REGION).is_err());
        show(&mut a, false, capture, "local-confirm.png");
        press(&mut a, Action::Approve);
        press(&mut b, Action::Approve);
        let mut reply = receiving.join().unwrap().unwrap();
        let receipt = reply.device_transfer.take().unwrap();
        assert!(b.finish(Ok(reply)).is_none(), "{}", b.notice);
        assert!(
            b.notice.starts_with("VERIFIED") && b.notice.ends_with("SOURCE 0 B"),
            "{}",
            b.notice
        );
        assert!(a.finish(sending.join().unwrap()).is_none());
        assert!(!a.device_active() && !b.device_active());
        receipt
    });
    let id = |lib: &Library| {
        lib.open_blocking(APP, REGION)
            .unwrap()
            .verified()
            .id()
            .to_owned()
    };
    assert_eq!(id(host), id(guest));
    report
}

#[test]
fn two_panels_install_a_signed_layer_with_no_publisher_payload() {
    exercise(false);
}

#[test]
fn withdrawing_permission_interrupts_an_open_offer_and_clears_consent() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, _, _) = publish(tmp.path());
    let mut ui = open(&host, REGION);
    let job = invitation(&mut ui, false, Action::Invite, 1);
    std::thread::scope(|scope| {
        let mut panel = ui;
        let task = scope.spawn(|| job.run_blocking(&host, None, ResourceAccess::LocalDevices));
        assert!(matches!(event(&mut panel), Phase::Waiting(_)));
        let mut battery = network();
        battery.conditions.external_power = false;
        panel.set_local_network(Some(battery));
        assert!(matches!(
            panel.devices.live.as_ref().unwrap().phase,
            Phase::Stopping
        ));
        assert!(panel.finish(task.join().unwrap()).is_none());
        assert!(!panel.device_active() && !panel.devices.open());
    });
}

#[test]
fn offline_worker_refuses_a_prepared_invitation() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, _, _) = publish(tmp.path());
    let mut ui = open(&host, REGION);
    let job = invitation(&mut ui, false, Action::Invite, 1);
    assert!(
        ui.finish(job.run_blocking(&host, None, ResourceAccess::Offline))
            .is_none()
    );
    assert_eq!(ui.notice, "DEVICES DISABLED BY HOST");
}

#[test]
#[ignore = "requires a real GPU"]
fn draw_paired_loopback() {
    exercise(true);
}

#[test]
#[ignore = "requires the offline-only Midtown release and GPU"]
fn draw_private_midtown() {
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let keys = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let mut ui = open(&Library::new(&root, &keys), "nyc-midtown");
    show(&mut ui, false, true, "local-private.png");
    assert!(hit(&ui, Action::Invite).is_none() && hit(&ui, Action::Network).is_none());
    press(&mut ui, Action::Receive(true));
    for c in "8.8.8.8:100".chars() {
        assert!(ui.device_input(Some(c)));
    }
    show(&mut ui, true, false, "");
    assert!(hit(&ui, Action::Join).is_none());
    press(&mut ui, Action::Clear);
    for c in "192.168.1.22:39276".chars() {
        assert!(ui.device_input(Some(c)));
    }
    show(&mut ui, false, false, "");
    assert!(hit(&ui, Action::Join).is_none());
    show(&mut ui, true, false, "");
    assert!(hit(&ui, Action::Join).is_some());
}

fn select(
    a: &mut ResourcePanel,
    b: &mut ResourcePanel,
    guest: &Library,
    base: &str,
    capture: bool,
) -> PanelJob {
    match event(a) {
        Phase::Waiting(addr) => {
            for c in addr.to_string().chars() {
                assert!(b.device_input(Some(c)));
            }
            show(b, true, capture, "local-receive.png");
            press(b, Action::Join).unwrap()
        }
        Phase::Visible(_, code) => {
            let expected = code.clone();
            show(a, false, capture, "local-visible.png");
            show(b, true, capture, "local-search.png");
            let job = press(b, Action::Find).unwrap();
            let result = job.run_blocking(
                guest,
                None,
                ResourceAccess::Publisher {
                    base,
                    transfer_bytes: 0,
                },
            );
            assert!(b.finish(result).is_none());
            assert!(guest.open_blocking(APP, REGION).is_err());
            let review = b.devices.review.as_ref().unwrap();
            assert!(review.endpoint.is_empty());
            let list = review.nearby.as_ref().unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].code(), expected);
            show(b, true, capture, "local-results.png");
            press(b, Action::Pair(0)).unwrap()
        }
        _ => panic!("expected invitation"),
    }
}

#[test]
#[ignore = "requires IPv4 multicast on loopback and a real GPU"]
fn local_discovery_installs_on_two_clients_with_one_original_download() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, guest, base) = publish_grid(tmp.path(), EDGE);
    let second = Library::new(&tmp.path().join("second"), &tmp.path().join("keys"));
    second
        .set_interest_blocking(APP, REGION, MapScope::Vector)
        .unwrap();
    let bytes = host.share_options_blocking(APP, REGION).unwrap().layers[0].bytes;
    assert!(bytes > 2 << 20);
    for (client, capture, name, rate) in
        [(&guest, true, "first", 1), (&second, false, "second", 16)]
    {
        let r = install(&host, client, &base, capture, Action::Advertise, rate);
        assert_eq!(r.accepted_bytes, bytes);
        assert!(r.mirror_us >= u128::from(bytes * 1_000_000 / (rate << 20)));
        assert_eq!(r.mirror_hits, bytes.div_ceil(1 << 20));
        assert_eq!(r.mirror_requests, r.mirror_hits);
        assert_eq!(
            (r.publisher_requests, r.publisher_bytes, r.rejected_bytes),
            (0, 0, 0)
        );
        if let Some(dir) = std::env::var_os("SIMULATE_VISUAL_OUT_DIR") {
            let data = json!({"bytes":bytes,"rate_mib_s":rate,"tiles":EDGE*EDGE,"hits":r.mirror_hits,
                "publisher_requests":r.publisher_requests,"publisher_bytes":r.publisher_bytes,
                "mirror_us":r.mirror_us,"elapsed_us":r.elapsed_us});
            fs::write(
                PathBuf::from(dir).join(format!("local-{name}.json")),
                data.to_string(),
            )
            .unwrap();
        }
    }
}

#[test]
fn offline_policy_blocks_search_and_an_already_queued_visible_invitation() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, guest, _) = publish(tmp.path());
    let mut sender = open(&host, REGION);
    let job = invitation(&mut sender, false, Action::Advertise, 1);
    assert!(
        sender
            .finish(job.run_blocking(&host, None, ResourceAccess::Offline))
            .is_none()
    );
    assert_eq!(sender.notice, "DEVICES DISABLED BY HOST");
    let mut ui = open(&guest, REGION);
    press(&mut ui, Action::Receive(true));
    show(&mut ui, false, false, "");
    assert!(hit(&ui, Action::Find).is_none());
    let job = press(&mut ui, Action::Find).unwrap();
    assert!(
        ui.finish(job.run_blocking(&guest, None, ResourceAccess::Offline))
            .is_none()
    );
    assert_eq!(ui.notice, "DEVICES DISABLED BY HOST");
    assert!(!ui.devices.open());
}

#[test]
#[ignore = "requires IPv4 multicast on loopback"]
fn stop_search_drops_the_listener_without_retaining_suggestions() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, guest, base) = publish(tmp.path());
    let mut ui = open(&guest, REGION);
    press(&mut ui, Action::Receive(true));
    let job = press(&mut ui, Action::Find).unwrap();
    std::thread::scope(|s| {
        let worker = s.spawn(|| {
            job.run_blocking(
                &guest,
                None,
                ResourceAccess::Publisher {
                    base: &base,
                    transfer_bytes: 0,
                },
            )
        });
        assert!(matches!(event(&mut ui), Phase::Searching(_)));
        press(&mut ui, Action::Stop);
        assert!(ui.finish(worker.join().unwrap()).is_none());
    });
    assert!(!ui.device_active() && !ui.devices.open());
    show(&mut ui, true, false, "");
    assert!(hit(&ui, Action::Pair(0)).is_none());
}
