use super::*;

#[test]
fn loopback_install_with_only_the_signed_release_at_origin() {
    let f = authorized(true);
    let (id, sha) = install(&f);
    let mut share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, LENGTH)
        .unwrap();
    fs::remove_file(f.site.dist.join("buildings.pmtiles")).unwrap();
    let root = f.site._temp.path();
    let dest = Library::new(&root.join("second"), &root.join("keys"));
    let (a, b) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (server, client) = (paired(&a, &b), paired(&b, &a));
    for limit in [BYTES, BYTES, 71] {
        let (result, sent) = exchange_blocking(&server, &client, &mut share, |mirror| {
            dest.sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, limit, mirror)
        });
        assert_eq!(sent.unwrap(), limit);
        let progress = result.unwrap();
        assert_eq!(progress.accepted_bytes, limit);
        assert_eq!(progress.rejected_bytes, 0);
        assert_eq!(progress.progress.transferred_bytes, limit);
    }
    assert_eq!(share.remaining_bytes(), 0);
    let map = dest.open_blocking(BAG, REGION).unwrap();
    let mut bytes = vec![0; LENGTH as usize];
    map.read_range_blocking(Pmtiles, 0, &mut bytes).unwrap();
    assert_eq!(digest(&bytes), sha);
}

#[test]
fn wrong_client_or_server_and_unapproved_requests_receive_nothing() {
    let f = authorized(false);
    let (id, sha) = install(&f);
    let mut share = f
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
    for (requester, digest, length) in [
        (paired(&other, &a), &sha, size),
        (paired(&b, &other), &sha, size),
        (paired(&b, &a), &id, size),
        (paired(&b, &a), &sha, size - 1),
    ] {
        let (received, sent) = exchange_blocking(&server, &requester, &mut share, |mirror| {
            mirror.read_blocking(digest, 0, &mut vec![0; length])
        });
        assert_eq!(received, 0);
        assert!(sent.is_err());
    }
    assert_eq!(share.remaining_bytes(), BYTES);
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
