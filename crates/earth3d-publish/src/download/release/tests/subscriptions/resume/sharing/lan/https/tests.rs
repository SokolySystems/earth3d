use super::*;

#[test]
fn nas_limit_resumes_one_https_range_and_reuses_tls_across_update_steps() {
    let f = authorized(true);
    let (id, sha) = install(&f);
    let data = fs::read(f.stored()).unwrap();
    let share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
        .unwrap();
    let root = f.site._temp.path();
    let mut dest = Library::new(&root.join("second"), &root.join("keys"));
    let (a, b) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (host, client) = (paired(&a, &b), paired(&b, &a));
    let (mut session, control) = host
        .session(share, Duration::from_secs(60), 16 * BYTES)
        .unwrap();
    control.update(IDLE);
    let replies = vec![
        Reply::release(&f),
        Reply::release(&f),
        Reply::partial(&data, BYTES, LENGTH),
        Reply::release(&f),
    ];
    let ((), requests) = replay(replies, |base, config| {
        dest.trust_test_publisher(config);
        dest.follow_blocking(BAG, REGION, Vector, base).unwrap();
        let stop = AtomicBool::new(false);
        let update = |mirror: &mut dyn LocalMirror, budget| {
            dest.update_followed_with_mirror_blocking(
                BAG,
                REGION,
                base,
                budget,
                &stop,
                Some(mirror),
            )
            .unwrap()
            .unwrap()
        };
        let (first, sent) =
            exchange_blocking(&mut session, &client, |mirror| update(mirror, BYTES));
        assert_eq!(sent.unwrap(), BYTES);
        assert_eq!((first.accepted_bytes, first.publisher_requests), (BYTES, 0));
        assert!(dest.open_blocking(BAG, REGION).is_err());
        let (rest, denied) = exchange_blocking(&mut session, &client, |mirror| {
            update(mirror, LENGTH - BYTES)
        });
        assert!(denied.is_err());
        assert_eq!((rest.mirror_requests, rest.mirror_hits), (1, 0));
        assert_eq!(
            (rest.publisher_requests, rest.publisher_bytes),
            (1, LENGTH - BYTES)
        );
        let done = dest
            .update_followed_blocking(BAG, REGION, base, LENGTH, &stop)
            .unwrap()
            .unwrap();
        assert_eq!(done.transferred_bytes, 0);
        let map = dest.open_blocking(BAG, REGION).unwrap();
        let mut bytes = vec![0; LENGTH as usize];
        map.read_range_blocking(Pmtiles, 0, &mut bytes).unwrap();
        assert_eq!(digest(&bytes), sha);
    });
    let requests = requests.unwrap();
    assert_eq!(requests.len(), 4);
    for i in [0, 1, 3] {
        assert_eq!(
            requests[i].line,
            format!("GET /maps/{REGION}/release.json HTTP/1.1")
        );
        assert!(requests[i].range.is_none());
    }
    assert_eq!(
        requests[2],
        Request {
            line: format!("GET /maps/{REGION}/buildings.pmtiles HTTP/1.1"),
            range: Some(format!("bytes={BYTES}-{}", LENGTH - 1)),
            identity: true
        }
    );
}

#[test]
fn untrusted_tls_ends_before_any_signed_content_is_requested() {
    let f = Shared::indexed();
    let (result, connection) = replay(vec![Reply::release(&f)], |base, _| {
        f.library
            .plan_blocking(SIM, REGION, Vector, Source::Publisher(base))
    });
    assert!(matches!(result, Err(PublishError::R2 { .. })));
    assert!(connection.is_err());
}

#[test]
fn neither_metadata_nor_full_and_partial_archives_can_redirect() {
    let trap = TcpListener::bind("127.0.0.1:0").unwrap();
    trap.set_nonblocking(true).unwrap();
    for stage in 0..3 {
        let mut f = if stage == 2 {
            Shared::indexed()
        } else {
            Shared::new()
        };
        let mut replies = Vec::new();
        if stage > 0 {
            replies.push(Reply::release(&f));
        }
        replies.push(Reply::redirect(&trap));
        let (result, seen) = replay(replies, |base, config| {
            f.library.trust_test_publisher(config);
            f.library
                .follow_blocking(SIM, REGION, Vector, base)
                .unwrap();
            f.library
                .update_followed_blocking(SIM, REGION, base, BYTES, &AtomicBool::new(false))
        });
        assert!(matches!(result, Err(PublishError::Release(_))));
        let seen = seen.unwrap();
        assert_eq!(seen.len(), if stage == 0 { 1 } else { 2 });
        assert_eq!(seen.last().unwrap().range.is_some(), stage == 2);
        assert!(f.library.open_blocking(SIM, REGION).is_err());
        assert_eq!(trap.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}
