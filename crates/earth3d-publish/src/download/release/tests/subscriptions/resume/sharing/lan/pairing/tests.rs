use super::*;

#[test]
fn paired_install_uses_only_the_confirmed_archive_and_releases_the_listener() {
    let f = authorized(true);
    let (id, sha) = install(&f);
    let options = f.library.share_options_blocking(SIM, REGION).unwrap();
    assert_eq!(options.release_id, id);
    assert_eq!(options.layers.len(), 1);
    let layer = &options.layers[0];
    assert_eq!((layer.kind, layer.bytes), (Pmtiles, LENGTH));
    let share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, layer.kind, layer.bytes)
        .unwrap();
    fs::remove_file(f.site.dist.join("buildings.pmtiles")).unwrap();
    let root = f.site._temp.path();
    let dest = Library::new(&root.join("recipient"), &root.join("keys"));
    let (server, _host_stop) = devices();
    let (guest, _guest_stop) = devices();
    let (tx, state) = mpsc::channel();
    let (rx, peer) = mpsc::channel();
    std::thread::scope(|s| {
        let worker =
            s.spawn(move || server.offer_blocking(share, limits(), |e| tx.send(e).unwrap()));
        let addr = listening(&state);
        let client = s.spawn(move || guest.join_blocking(addr, TIMEOUT, |e| rx.send(e).unwrap()));
        let a = compare(&state);
        let b = compare(&peer);
        assert_eq!(a.fingerprint(), b.fingerprint());
        assert_eq!(a.fingerprint().split_whitespace().count(), 8);
        a.approve();
        assert!(state.try_recv().is_err());
        b.approve();
        let mut joined = client.join().unwrap().unwrap();
        assert!(matches!(
            state.recv_timeout(TIMEOUT).unwrap(),
            LinkEvent::Serving
        ));
        assert!(joined.offers(&sha));
        assert!(!joined.offers(&id));
        assert_eq!(joined.read_blocking(&id, 0, &mut [0; 32]), 0);
        let got = dest
            .sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, LENGTH, &mut joined)
            .unwrap();
        assert_eq!(
            (got.accepted_bytes, got.publisher_bytes, got.mirror_hits),
            (LENGTH, 0, 3)
        );
        for expected in [BYTES, BYTES * 2, LENGTH] {
            assert!(
                matches!(state.recv_timeout(TIMEOUT).unwrap(), LinkEvent::Sent(n) if n==expected)
            );
        }
        assert_eq!(worker.join().unwrap().unwrap(), LENGTH);
        assert!(TcpStream::connect_timeout(&addr, TIMEOUT).is_err());
        assert_eq!(dest.open_blocking(BAG, REGION).unwrap().verified().id(), id);
    });
}

#[test]
fn either_owner_can_decline_before_any_archive_is_offered() {
    let f = authorized(false);
    let (id, _) = install(&f);
    for refuse_sender in [true, false] {
        let share = f
            .library
            .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
            .unwrap();
        let (server, _stop) = devices();
        let (client, _end) = devices();
        let (tx, state) = mpsc::channel();
        let (rx, peer) = mpsc::channel();
        std::thread::scope(|s| {
            let sender =
                s.spawn(move || server.offer_blocking(share, limits(), |e| tx.send(e).unwrap()));
            let addr = listening(&state);
            let receiver =
                s.spawn(move || client.join_blocking(addr, TIMEOUT, |e| rx.send(e).unwrap()));
            let a = compare(&state);
            let b = compare(&peer);
            if refuse_sender {
                drop(a);
                b.approve();
            } else {
                drop(b);
                a.approve();
            }
            assert!(sender.join().unwrap().is_err());
            assert!(receiver.join().unwrap().is_err());
            assert!(state.try_recv().is_err());
            assert!(TcpStream::connect_timeout(&addr, TIMEOUT).is_err());
        });
    }
}

#[test]
fn closing_the_window_or_losing_power_releases_a_waiting_invitation() {
    let f = authorized(false);
    let (id, _) = install(&f);
    for before in [true, false] {
        let share = f
            .library
            .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
            .unwrap();
        let (device, stop) = devices();
        let (tx, state) = mpsc::channel();
        std::thread::scope(|s| {
            let worker =
                s.spawn(move || device.offer_blocking(share, limits(), |e| tx.send(e).unwrap()));
            let addr = listening(&state);
            let peer = if before {
                drop(stop);
                None
            } else {
                let stream = TcpStream::connect_timeout(&addr, TIMEOUT).unwrap();
                stop.update(Conditions {
                    external_power: false,
                    ..IDLE
                });
                Some(stream)
            };
            assert!(worker.join().unwrap().is_err());
            drop(peer);
            assert!(TcpStream::connect_timeout(&addr, TIMEOUT).is_err());
        });
    }
}

#[test]
fn invalid_addresses_and_missing_permission_never_issue_an_invitation() {
    let f = Shared::new();
    install(&f);
    assert!(
        f.library
            .share_options_blocking(SIM, REGION)
            .unwrap()
            .layers
            .is_empty()
    );
    let f = authorized(false);
    let (id, _) = install(&f);
    for invalid in [
        OfferLimits {
            conditions: Conditions::default(),
            ..limits()
        },
        OfferLimits {
            address: Ipv4Addr::UNSPECIFIED.into(),
            ..limits()
        },
        OfferLimits {
            address: Ipv4Addr::new(192, 0, 2, 1).into(),
            ..limits()
        },
        OfferLimits {
            rate: 0,
            ..limits()
        },
    ] {
        let share = f
            .library
            .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
            .unwrap();
        let (device, _stop) = devices();
        assert!(
            device
                .offer_blocking(share, invalid, |_| panic!("unexpected invitation"))
                .is_err()
        );
    }
}

#[test]
fn idle_paired_service_expires_even_when_the_recipient_sends_no_requests() {
    let f = authorized(false);
    let (id, _) = install(&f);
    let share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
        .unwrap();
    let (server, _stop) = devices();
    let (client, _end) = devices();
    let (tx, state) = mpsc::channel();
    let (rx, peer) = mpsc::channel();
    let policy = OfferLimits {
        lifetime: std::time::Duration::from_millis(80),
        ..limits()
    };
    std::thread::scope(|s| {
        let sender = s.spawn(move || server.offer_blocking(share, policy, |e| tx.send(e).unwrap()));
        let addr = listening(&state);
        let receiver =
            s.spawn(move || client.join_blocking(addr, TIMEOUT, |e| rx.send(e).unwrap()));
        let a = compare(&state);
        let b = compare(&peer);
        assert_eq!(a.fingerprint(), b.fingerprint());
        b.approve();
        a.approve();
        let _link = receiver.join().unwrap().unwrap();
        assert_eq!(sender.join().unwrap().unwrap(), 0);
        assert!(TcpStream::connect_timeout(&addr, TIMEOUT).is_err());
    });
}
