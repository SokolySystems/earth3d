use super::*;
use crate::{
    ResourceAccess,
    panel::{Control, tests::capture_blocking},
};
use earth3d_core::{ArtifactKind, ArtifactRecord};
use earth3d_publish::{
    download::release::{MapScope, sign_release_blocking},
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

fn archive(path: &Path) -> ArtifactRecord {
    use pmtiles_write::{Compression, PmTilesWriter, TileCoord, TileType};
    let mut writer = PmTilesWriter::new(TileType::Mvt)
        .min_zoom(0)
        .max_zoom(0)
        .internal_compression(Compression::Gzip)
        .tile_compression(Compression::Gzip)
        .metadata(r#"{"format":"pbf"}"#)
        .create(fs::File::create(path).unwrap())
        .unwrap();
    // Empty gzipped MVT, generated independently of any real-world archive.
    writer
        .add_raw_tile(
            TileCoord::new(0, 0, 0).unwrap(),
            &[
                31, 139, 8, 0, 0, 0, 0, 0, 0, 3, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ],
        )
        .unwrap();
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
    let parent = root.join("publisher");
    let dir = parent.join(REGION);
    let keys = root.join("keys");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir(&keys).unwrap();
    let source = dir.join(FILE);
    let manifest = json!({
        "schema_version":2, "region_id":REGION, "created_utc":"2026-01-01T00:00:00Z",
        "license":"CC0","attribution":"sample","bounds":[-74.01,40.75,-73.99,40.77],
        "sources":[{"source":"sample","license":"CC0","reference":"local","feature_count":0}],
        "artifacts":[archive(&source)],
        "stats":{"building_count":0,"building_part_count":0,"airport_clipped_count":0,
            "max_height_m":0.0,"pmtiles_tile_count":1,"tiles3d_glb_count":0}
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
    let (_, public) = sign_release_blocking(&dir, &grant, &key).unwrap();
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

fn invitation(ui: &mut ResourcePanel, capture: bool) -> PanelJob {
    show(ui, false, false, "");
    assert!(hit(ui, Action::Invite).is_none());
    press(ui, Action::Rate(1));
    press(ui, Action::Minutes(5));
    press(ui, Action::Network);
    show(ui, false, capture, "local-offer.png");
    press(ui, Action::Invite).unwrap()
}

fn exercise(capture: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let (host, guest, base) = publish(tmp.path());
    let mut sender = open(&host, REGION);
    let mut receiver = open(&guest, REGION);
    let offer = invitation(&mut sender, capture);
    press(&mut receiver, Action::Receive(true));
    std::thread::scope(|scope| {
        let mut a = sender;
        let mut b = receiver;
        let sending = scope.spawn(|| offer.run_blocking(&host, None, ResourceAccess::LocalDevices));
        let Phase::Waiting(addr) = event(&mut a) else {
            panic!("expected listener")
        };
        for c in addr.to_string().chars() {
            assert!(b.device_input(Some(c)));
        }
        show(&mut b, true, capture, "local-receive.png");
        let join = press(&mut b, Action::Join).unwrap();
        let receiving = scope.spawn(|| {
            join.run_blocking(
                &guest,
                None,
                ResourceAccess::Publisher {
                    base: &base,
                    transfer_bytes: 1 << 20,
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
        assert!(
            b.finish(receiving.join().unwrap()).is_none(),
            "{}",
            b.notice
        );
        assert!(
            b.notice.starts_with("VERIFIED") && b.notice.ends_with("SOURCE 0 B"),
            "{}",
            b.notice
        );
        assert!(a.finish(sending.join().unwrap()).is_none());
        assert!(!a.device_active() && !b.device_active());
    });
    let id = |lib: &Library| {
        lib.open_blocking(APP, REGION)
            .unwrap()
            .verified()
            .id()
            .to_owned()
    };
    assert_eq!(id(&host), id(&guest));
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
    let job = invitation(&mut ui, false);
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
    let job = invitation(&mut ui, false);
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
