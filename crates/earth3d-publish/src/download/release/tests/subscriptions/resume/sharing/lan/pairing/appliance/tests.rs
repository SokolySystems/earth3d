use super::*;

#[test]
fn durable_trust_requires_both_owners_and_cannot_be_substituted_for_game_pairing() {
    let tmp = tempfile::tempdir().unwrap();
    let host = Station::create_blocking(&tmp.path().join("home")).unwrap();
    let guest = Station::create_blocking(&tmp.path().join("game")).unwrap();
    assert!(enroll(&host, &guest, false).is_none());
    let (server, _stop) = devices();
    let (client, _quit) = devices();
    let (tx, events) = mpsc::channel();
    std::thread::scope(|s| {
        let worker = s.spawn(|| {
            server.enroll_blocking(&host, Enrollment::Listen(config(1).bind), |e| {
                tx.send(e).unwrap()
            })
        });
        let addr = listening(&events);
        assert!(
            client
                .join_blocking(addr, TIMEOUT, |_| panic!("unexpected prompt"))
                .is_err()
        );
        assert!(worker.join().unwrap().is_err());
        assert!(events.try_recv().is_err());
    });
    assert!(Station::create_blocking(&tmp.path().join("home")).is_err());
}

#[test]
fn restarted_mirror_serves_enrolled_clients_under_one_limit_and_rejects_others() {
    let f = authorized(true);
    let (id, sha) = install(&f);
    let root = f.site._temp.path();
    let make = |name: &str| Station::create_blocking(&root.join(name)).unwrap();
    let load = |name: &str| Station::open_blocking(&root.join(name), &provider()).unwrap();
    let host = make("home");
    let (first, server_cert) = enroll(&host, &make("first"), true).unwrap();
    let (second, other) = enroll(&host, &make("second"), true).unwrap();
    assert_eq!(other, server_cert);
    drop(host);
    let host = load("home");
    let share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, 4 * LENGTH)
        .unwrap();
    fs::remove_file(f.site.dist.join("buildings.pmtiles")).unwrap();
    let (server, stop) = devices();
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|s| {
        let mut ready = Some(tx);
        let worker = s.spawn(move || {
            server.serve_mirror_blocking(
                &host,
                vec![first, second],
                vec![share],
                config(2 * LENGTH),
                |stats| {
                    if let Some(sender) = ready.take() {
                        sender.send(stats.address).unwrap();
                    }
                    true
                },
            )
        });
        let _stop = stop;
        let addr = rx.recv_timeout(TIMEOUT).unwrap();
        let unknown = make("unknown").pair(&server_cert, provider()).unwrap();
        assert_eq!(
            unknown
                .mirror(addr, TIMEOUT)
                .unwrap()
                .read_blocking(&sha, 2, &mut [0; 71]),
            0
        );
        for peer in ["first", "second"] {
            let client = load(peer).pair(&server_cert, provider()).unwrap();
            let mut mirror = client.mirror(addr, TIMEOUT).unwrap();
            assert_eq!(mirror.read_blocking(&id, 2, &mut [0; 71]), 0);
            let lib = Library::new(&root.join(format!("copy-{peer}")), &root.join("keys"));
            let got = lib
                .sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, LENGTH, &mut mirror)
                .unwrap();
            assert_eq!(
                (got.mirror_hits, got.publisher_requests, got.accepted_bytes),
                (3, 0, LENGTH)
            );
            assert_eq!(lib.open_blocking(BAG, REGION).unwrap().verified().id(), id);
        }
        let stats = worker.join().unwrap().unwrap();
        assert_eq!((stats.blocks, stats.rejected), (6, 3));
        assert_eq!(
            (stats.completed_bytes, stats.charged_bytes),
            (2 * LENGTH, 2 * LENGTH)
        );
        assert!(TcpStream::connect_timeout(&addr, TIMEOUT).is_err());
    });
}

#[test]
fn host_revocation_interrupts_idle_mirror_and_invalid_configuration_cannot_listen() {
    let f = authorized(true);
    let (id, _) = install(&f);
    let root = f.site._temp.path();
    let host = Station::create_blocking(&root.join("home")).unwrap();
    let guest = Station::create_blocking(&root.join("client")).unwrap();
    let (cert, _) = enroll(&host, &guest, true).unwrap();
    let share = || {
        f.library
            .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, LENGTH)
            .unwrap()
    };
    let mut offline = config(LENGTH);
    offline.conditions.unmetered = false;
    for (clients, limits) in [
        (vec![cert.clone()], offline),
        (vec![], config(LENGTH)),
        (vec![cert.clone()], config(0)),
    ] {
        let (server, _stop) = devices();
        assert!(
            server
                .serve_mirror_blocking(&host, clients, vec![share()], limits, |_| panic!(
                    "unexpected listener"
                ))
                .is_err()
        );
    }
    let (server, stop) = devices();
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|s| {
        let worker = s.spawn(|| {
            server.serve_mirror_blocking(
                &host,
                vec![cert],
                vec![share()],
                config(LENGTH),
                |stats| {
                    tx.send(stats.address).unwrap();
                    true
                },
            )
        });
        let addr = rx.recv_timeout(TIMEOUT).unwrap();
        stop.stop();
        assert_eq!(worker.join().unwrap().unwrap().charged_bytes, 0);
        assert!(TcpStream::connect_timeout(&addr, TIMEOUT).is_err());
    });
}

#[cfg(unix)]
#[test]
fn station_rejects_group_readable_identity_and_a_substituted_private_key() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    Station::create_blocking(&a).unwrap();
    Station::create_blocking(&b).unwrap();
    fs::set_permissions(&a, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(matches!(
        Station::open_blocking(&a, &provider()),
        Err(LanError::Denied)
    ));
    fs::set_permissions(&a, fs::Permissions::from_mode(0o600)).unwrap();
    let split = |path: &Path| {
        let data = fs::read(path).unwrap();
        let n = usize::from(u16::from_be_bytes(data[..2].try_into().unwrap()));
        let (cert, key) = data.split_at(2 + n);
        (cert.to_vec(), key.to_vec())
    };
    fs::write(&a, [split(&a).0, split(&b).1].concat()).unwrap();
    assert!(Station::open_blocking(&a, &provider()).is_err());
}
