use super::*;
use crate::{
    lan::{DeviceRegistry, Enrollment, MirrorLimits, MirrorStats},
    panel::{PanelSnapshot, UpdatePoll},
};
use std::time::Instant;

mod tests;

const TIMEOUT: Duration = Duration::from_secs(8);
const MIB: u64 = 1 << 20;

fn enroll(root: &Path) -> (DeviceRegistry, DeviceRegistry) {
    let nas = DeviceRegistry::open_blocking(&root.join("nas"), true).unwrap();
    let client = DeviceRegistry::open_blocking(&root.join("client"), true).unwrap();
    let (tx, rx) = mpsc::channel();
    let (answer, prompt) = mpsc::channel();
    std::thread::scope(|scope| {
        let accept = scope.spawn(|| {
            nas.enroll_blocking(
                "desk",
                network().provider,
                Enrollment::Listen(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))),
                |e| tx.send(e).is_ok(),
            )
        });
        let LinkEvent::Listening(addr) = rx.recv_timeout(TIMEOUT).unwrap() else {
            panic!("listener failed")
        };
        let client = &client;
        let connect = scope.spawn(move || {
            client.enroll_blocking("home", network().provider, Enrollment::Connect(addr), |e| {
                answer.send(e).is_ok()
            })
        });
        let LinkEvent::Compare(a) = rx.recv_timeout(TIMEOUT).unwrap() else {
            panic!("host did not prompt")
        };
        let LinkEvent::Compare(b) = prompt.recv_timeout(TIMEOUT).unwrap() else {
            panic!("client did not prompt")
        };
        assert_eq!(a.fingerprint(), b.fingerprint());
        a.approve();
        b.approve();
        accept.join().unwrap().unwrap();
        connect.join().unwrap().unwrap();
    });
    (nas, client)
}

fn serve(
    nas: &DeviceRegistry,
    host: &Library,
    bytes: u64,
    mut ready: impl FnMut(SocketAddr),
) -> MirrorStats {
    let options = host.share_options_blocking(APP, REGION).unwrap();
    let grant = host
        .allow_local_share_blocking(
            APP,
            REGION,
            &options.release_id,
            options.layers[0].kind,
            bytes,
        )
        .unwrap();
    let station = nas.station_blocking(&network().provider).unwrap();
    let peers = vec![nas.peer_blocking("desk").unwrap()];
    let limits = MirrorLimits {
        bind: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        lifetime: TIMEOUT,
        block_timeout: TIMEOUT,
        bytes,
        rate: 16 * MIB,
        conditions: network().conditions,
    };
    let (device, _stop) = Device::new(network().provider);
    device
        .serve_mirror_blocking(&station, peers, vec![grant], limits, |stats| {
            ready(stats.address);
            true
        })
        .unwrap()
}

fn open_client(root: &Path, guest: &Library) -> ResourcePanel {
    let mut ui = ResourcePanel::default();
    ui.set_local_network(Some(network()));
    ui.set_update_registry(Some(root.join("client")));
    ui.set_update_access(true);
    let job = ui.reload().unwrap();
    assert!(
        ui.finish(job.run_blocking(guest, None, ResourceAccess::Offline))
            .is_none()
    );
    ui
}

fn pending(ui: &mut ResourcePanel) -> PanelJob {
    let UpdatePoll::Run(job) = ui.poll_updates(Instant::now()) else {
        panic!("missing automatic job")
    };
    job
}

fn check(
    ui: &mut ResourcePanel,
    guest: &Library,
    base: &str,
    transfer_bytes: u64,
) -> PanelSnapshot {
    pending(ui)
        .run_blocking(
            guest,
            None,
            ResourceAccess::Publisher {
                base,
                transfer_bytes,
            },
        )
        .unwrap()
}

fn finish_direct(ui: &mut ResourcePanel, guest: &Library, base: &str, remaining: u64) {
    let UpdatePoll::Wake(when) = ui.poll_updates(Instant::now()) else {
        panic!("expected a scheduled resume")
    };
    let UpdatePoll::Run(job) = ui.poll_updates(when) else {
        panic!("expected a publisher job")
    };
    let result = job
        .run_blocking(
            guest,
            None,
            ResourceAccess::Publisher {
                base,
                transfer_bytes: remaining,
            },
        )
        .unwrap();
    assert!(result.device_transfer.is_none());
    assert!(ui.finish(Ok(result)).is_none());
}

fn verify_session(ui: &ResourcePanel, guest: &Library, limit: u64) {
    assert_eq!(ui.traffic, guest.delivery_traffic());
    assert_eq!(ui.traffic.mirror_bytes, limit);
    assert_eq!(ui.traffic.archives.requests, 0);
    assert_eq!(ui.traffic.releases.body_bytes, 0);
}

fn replay(root: &Path, edge: u32, fallback: bool, capture: bool) {
    let (guest, base) = grid::publish_grid(root, edge);
    let host = Library::new(&root.join("host"), &root.join("keys"));
    let bytes = host
        .sync_blocking(APP, REGION, MapScope::Vector, Source::Publisher(&base))
        .unwrap()
        .selected_bytes;
    if !fallback {
        fs::remove_file(Path::new(&base).join(REGION).join("buildings.pmtiles")).unwrap();
    }
    let (nas, client) = enroll(root);
    guest
        .follow_blocking(APP, REGION, MapScope::Vector, &base)
        .unwrap();
    assert!(bytes > MIB);
    let limit = if fallback { MIB } else { bytes };
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| {
        let server = scope.spawn(|| {
            let mut sender = Some(tx);
            serve(&nas, &host, limit, |addr| {
                if let Some(s) = sender.take() {
                    s.send(addr).unwrap();
                }
            })
        });
        client
            .prefer_blocking(APP, "home", rx.recv_timeout(TIMEOUT).unwrap())
            .unwrap();
        let mut ui = open_client(root, &guest);
        let first = check(&mut ui, &guest, &base, MIB);
        let progress = first.device_transfer.as_ref().unwrap();
        assert_eq!(
            (progress.accepted_bytes, progress.publisher_requests),
            (MIB, 0)
        );
        assert!(progress.progress.next_bytes.is_some());
        assert!(ui.finish(Ok(first)).is_none());
        assert!(ui.notice.contains("RESUMING"));
        assert!(guest.open_blocking(APP, REGION).is_err());
        drop(ui);
        let mut ui = open_client(root, &guest);
        let step = if fallback && !capture {
            assert!(bytes > 2 * MIB);
            MIB
        } else {
            bytes - MIB
        };
        let second = check(&mut ui, &guest, &base, step);
        let report = second.device_transfer.as_ref().unwrap();
        assert_eq!(report.accepted_bytes, limit - MIB);
        assert_eq!(report.publisher_bytes, if fallback { step } else { 0 });
        assert_eq!(report.publisher_requests, u64::from(fallback));
        assert_eq!(report.progress.transferred_bytes, step);
        assert_eq!(report.rejected_bytes, 0);
        assert!(ui.finish(Ok(second)).is_none());
        verify_session(&ui, &guest, limit);
        assert!(ui.notice.contains("NAS ") && ui.notice.contains("ORIGIN "));
        show(
            &mut ui,
            true,
            capture,
            if fallback {
                "nas-fallback.png"
            } else {
                "nas-ready.png"
            },
        );
        if bytes - MIB > step {
            finish_direct(&mut ui, &guest, &base, bytes - MIB - step);
        }
        let stats = server.join().unwrap();
        assert_eq!(stats.completed_bytes, limit);
        assert_eq!(stats.rejected, 0);
        guest.open_blocking(APP, REGION).unwrap();
    });
}
