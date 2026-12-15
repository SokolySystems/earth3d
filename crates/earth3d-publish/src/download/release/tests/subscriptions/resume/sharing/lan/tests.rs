use super::*;

#[test]
fn loopback_install_with_only_the_signed_release_at_origin() {
    let f = authorized(true);
    let (id, sha) = install(&f);
    let share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, LENGTH)
        .unwrap();
    fs::remove_file(f.site.dist.join("buildings.pmtiles")).unwrap();
    let root = f.site._temp.path();
    let dest = Library::new(&root.join("second"), &root.join("keys"));
    let (a, b) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (server, client) = (paired(&a, &b), paired(&b, &a));
    let (mut session, control) = server
        .session(share, Duration::from_secs(60), 4 << 20)
        .unwrap();
    control.update(IDLE);
    let start = std::time::Instant::now();
    for limit in [BYTES, BYTES, 71] {
        let (result, sent) = exchange_blocking(&mut session, &client, |mirror| {
            dest.sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, limit, mirror)
        });
        assert_eq!(sent.unwrap(), limit);
        let progress = result.unwrap();
        assert_eq!(progress.accepted_bytes, limit);
        assert_eq!((progress.mirror_requests, progress.mirror_hits), (1, 1));
        assert_eq!(
            (progress.publisher_requests, progress.publisher_bytes),
            (0, 0)
        );
        assert!(progress.elapsed_us >= progress.mirror_us);
        assert!(progress.mirror_us > 0);
        assert_eq!(progress.rejected_bytes, 0);
        assert_eq!(progress.progress.transferred_bytes, limit);
    }
    assert!(start.elapsed() >= Duration::from_millis(500));
    assert_eq!(session.remaining_bytes(), 0);
    let map = dest.open_blocking(BAG, REGION).unwrap();
    let mut bytes = vec![0; LENGTH as usize];
    map.read_range_blocking(Pmtiles, 0, &mut bytes).unwrap();
    assert_eq!(digest(&bytes), sha);
}

#[test]
fn wrong_client_or_server_and_unapproved_requests_receive_nothing() {
    let f = authorized(false);
    let (id, sha) = install(&f);
    let share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
        .unwrap();
    let size = fs::metadata(f.stored()).unwrap().len() as usize;
    let (a, b, other) = (
        Identity::generate().unwrap(),
        Identity::generate().unwrap(),
        Identity::generate().unwrap(),
    );
    let server = paired(&a, &b);
    let client = paired(&b, &a);
    let (mut session, control) = server
        .session(share, Duration::from_secs(60), 4 << 20)
        .unwrap();
    control.update(IDLE);
    for (requester, digest, length) in [
        (paired(&other, &a), &sha, size),
        (paired(&b, &other), &sha, size),
        (paired(&b, &a), &id, size),
        (paired(&b, &a), &sha, size - 1),
    ] {
        let (received, sent) = exchange_blocking(&mut session, &requester, |mirror| {
            mirror.read_blocking(digest, 0, &mut vec![0; length])
        });
        assert_eq!(received, 0);
        assert!(sent.is_err());
    }
    assert_eq!(session.remaining_bytes(), BYTES);
    let local = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    assert!(client.mirror(local, Duration::ZERO).is_err());
    assert!(
        client
            .mirror(
                std::net::SocketAddr::from(([192, 0, 2, 1], local.port())),
                TIMEOUT
            )
            .is_err()
    );
}

#[test]
fn power_network_and_flight_conditions_gate_serving_and_revocation_interrupts_a_handshake() {
    let f = authorized(false);
    let (id, sha) = install(&f);
    let share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
        .unwrap();
    let size = fs::metadata(f.stored()).unwrap().len() as usize;
    let (a, b) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (server, client) = (paired(&a, &b), paired(&b, &a));
    let (mut session, control) = server
        .session(share, Duration::from_secs(60), 1 << 20)
        .unwrap();
    for conditions in [
        None,
        Some(Conditions {
            external_power: false,
            ..IDLE
        }),
        Some(Conditions {
            unmetered: false,
            ..IDLE
        }),
        Some(Conditions {
            idle: false,
            ..IDLE
        }),
    ] {
        if let Some(conditions) = conditions {
            control.update(conditions);
        }
        let (received, sent) = exchange_blocking(&mut session, &client, |mirror| {
            mirror.read_blocking(&sha, 0, &mut vec![0; size])
        });
        assert_eq!(received, 0);
        assert!(sent.is_err());
    }
    assert_eq!(session.remaining_bytes(), BYTES);
    control.update(IDLE);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let peer = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (socket, _) = listener.accept().unwrap();
    std::thread::scope(|s| {
        let worker = s.spawn(|| session.serve_one_blocking(socket, TIMEOUT));
        control.wait_for_socket_blocking(TIMEOUT);
        control.revoke();
        assert!(worker.join().unwrap().is_err());
    });
    peer.set_read_timeout(Some(TIMEOUT)).unwrap();
    assert_eq!(std::io::Read::read(&mut &peer, &mut [0u8]).unwrap(), 0);
    control.update(IDLE);
    let (received, sent) = exchange_blocking(&mut session, &client, |mirror| {
        mirror.read_blocking(&sha, 0, &mut vec![0; size])
    });
    assert_eq!(received, 0);
    assert!(sent.is_err());
    assert_eq!(session.remaining_bytes(), BYTES);
}

#[test]
fn dropping_control_or_an_impossible_transfer_deadline_preserves_allowance() {
    let f = authorized(false);
    let (id, sha) = install(&f);
    let size = fs::metadata(f.stored()).unwrap().len() as usize;
    let (a, b) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (server, client) = (paired(&a, &b), paired(&b, &a));
    for (rate, close) in [(1, false), (BYTES, true)] {
        let share = f
            .library
            .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
            .unwrap();
        let (mut session, control) = server.session(share, TIMEOUT, rate).unwrap();
        control.update(IDLE);
        if close {
            drop(control);
        }
        let (received, sent) = exchange_blocking(&mut session, &client, |mirror| {
            mirror.read_blocking(&sha, 0, &mut vec![0; size])
        });
        assert_eq!(received, 0);
        assert!(sent.is_err());
        assert_eq!(session.remaining_bytes(), BYTES);
    }
}
