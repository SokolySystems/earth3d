use super::*;

#[test]
fn revalidation_saves_bodies_without_bypassing_live_trust_or_warm_install_checks() {
    let mut f = Shared::indexed();
    let data = fs::read(f.site.dist.join("buildings.pmtiles")).unwrap();
    let first = tagged(&f, "Cache-Control: no-cache\r\n");
    let size = first.bytes.len() as u64;
    let replies = vec![
        first,
        Reply::partial(&data, 0, BYTES),
        unchanged(TAG, ""),
        Reply::partial(&data, BYTES, LENGTH),
        unchanged(TAG, ""),
        unchanged(TAG, ""),
    ];
    let ((), seen) = replay(replies, |base, config| {
        f.library.trust_test_publisher(config);
        let install = |limit| {
            f.library
                .sync_limited_blocking(SIM, REGION, Vector, Source::Publisher(base), limit)
        };
        assert_eq!(install(BYTES).unwrap().next_bytes, Some(BYTES));
        assert_eq!(install(LENGTH).unwrap().transferred_bytes, LENGTH - BYTES);
        assert_eq!(install(LENGTH).unwrap().transferred_bytes, 0);
        let t = f.library.delivery_traffic();
        assert_eq!(
            (
                t.releases.requests,
                t.releases.body_bytes,
                t.releases.failures
            ),
            (3, size, 0)
        );
        assert_eq!((t.not_modified, t.saved_metadata_bytes), (2, 2 * size));
        assert_eq!((t.archives.body_bytes, t.range_requests), (LENGTH, 2));
        f.site.trust(&[], 1);
        assert!(
            matches!(install(LENGTH),Err(PublishError::Release(msg)) if msg.contains("trusted"))
        );
        assert_eq!(f.library.delivery_traffic().archives.requests, 2);
    });
    let requests = seen.unwrap();
    assert_eq!(requests.len(), 6);
    for (i, r) in requests.into_iter().enumerate() {
        assert_eq!(
            r.validator.as_deref(),
            matches!(i, 2 | 4 | 5).then_some(TAG)
        );
    }
}

#[test]
fn no_store_changed_validator_and_unrelated_urls_do_not_reuse_releases() {
    let mut f = Shared::indexed();
    let replies = vec![
        tagged(&f, "Cache-Control: private, NO-STORE\r\n"),
        tagged(&f, "Vary: *\r\n"),
        tagged(&f, ""),
        unchanged(TAG, ""),
        unchanged(r#""another""#, ""),
        tagged(&f, ""),
        unchanged(TAG, "Cache-Control: no-store\r\n"),
        tagged(&f, ""),
    ];
    let ((), seen) = replay(replies, |base, config| {
        f.library.trust_test_publisher(config);
        let plan = |root| {
            f.library
                .plan_blocking(SIM, REGION, Vector, Source::Publisher(root))
        };
        for _ in 0..3 {
            plan(base).unwrap();
        }
        let other = format!("{base}/elsewhere");
        assert!(plan(&other).is_err());
        assert!(plan(base).is_err());
        for _ in 0..3 {
            plan(base).unwrap();
        }
    });
    let requests = seen.unwrap();
    assert_eq!(requests.len(), 8);
    for (i, r) in requests.into_iter().enumerate() {
        assert_eq!(r.validator.as_deref(), matches!(i, 4 | 6).then_some(TAG));
    }
    let t = f.library.delivery_traffic();
    assert_eq!((t.not_modified, t.releases.failures), (1, 2));
}

#[test]
fn bounded_cache_evicts_old_publishers_and_keeps_recent_validators() {
    let mut f = Shared::indexed();
    let mut replies = (0..33).map(|_| tagged(&f, "")).collect::<Vec<_>>();
    replies.extend([tagged(&f, ""), unchanged(TAG, "")]);
    let ((), seen) = replay(replies, |base, config| {
        f.library.trust_test_publisher(config);
        for n in (0..33).chain([0, 32]) {
            f.library
                .plan_blocking(
                    SIM,
                    REGION,
                    Vector,
                    Source::Publisher(&format!("{base}/{n}")),
                )
                .unwrap();
        }
    });
    let log = seen.unwrap();
    assert!(log[..34].iter().all(|r| r.validator.is_none()));
    assert_eq!(log[34].validator.as_deref(), Some(TAG));
}

#[test]
fn large_manifests_evict_by_size_and_a_new_revision_replaces_the_validator() {
    let mut f = Shared::indexed();
    let mut large = tagged(&f, "");
    large.bytes.resize(3 * 1024 * 1024, b' ');
    let mut second = tagged(&f, "");
    second.bytes.resize(2 * 1024 * 1024, b' ');
    let prior = tagged(&f, "");
    let mut data = fs::read(f.site.dist.join("buildings.pmtiles")).unwrap();
    data[BYTES as usize + 3] ^= 1;
    f.publish_indexed(&data, 3);
    let mut newer = Reply::release(&f);
    newer.fields = "ETag: W/\"BuildB\"\r\n".into();
    let replies = vec![large, second, prior, newer, unchanged(r#"W/"BuildB""#, "")];
    let ((), log) = replay(replies, |base, config| {
        f.library.trust_test_publisher(config);
        let other = format!("{base}/second");
        for (root, revision) in [
            (base, 2),
            (other.as_str(), 2),
            (base, 2),
            (base, 3),
            (base, 3),
        ] {
            let plan = f
                .library
                .plan_blocking(SIM, REGION, Vector, Source::Publisher(root))
                .unwrap();
            assert_eq!(plan.revision, revision);
        }
    });
    let requests = log.unwrap();
    assert!(requests[..3].iter().all(|r| r.validator.is_none()));
    assert_eq!(requests[3].validator.as_deref(), Some(TAG));
    assert_eq!(requests[4].validator.as_deref(), Some(r#"W/"BuildB""#));
    assert_eq!(f.library.delivery_traffic().not_modified, 1);
}

#[test]
fn local_and_rejected_requests_have_no_http_charges() {
    let f = Shared::indexed();
    f.step(LENGTH);
    f.library
        .sync_blocking(BAG, REGION, Vector, Source::Installed(SIM))
        .unwrap();
    assert!(
        f.library
            .plan_blocking(
                SIM,
                REGION,
                Vector,
                Source::Publisher("https://user@example.invalid")
            )
            .is_err()
    );
    let t = f.library.delivery_traffic();
    assert_eq!(t, crate::library::DeliveryTraffic::default());
    assert_eq!(t.estimate(2., 0.05, Some(1.)).unwrap().total_usd, 0.);
}

#[test]
fn a_shared_budget_paces_whole_and_resumed_https_without_charging_local_reads() {
    use std::{num::NonZeroU64, time::Instant};
    let mut f = Shared::indexed();
    let data = fs::read(f.site.dist.join("buildings.pmtiles")).unwrap();
    let rate = BYTES * 4;
    f.library = f
        .library
        .with_download_limit(NonZeroU64::new(rate).unwrap());
    let limit = f.library.download_bandwidth();
    let replies = vec![
        Reply::release(&f),
        Reply::partial(&data, 0, BYTES),
        Reply::release(&f),
        Reply::partial(&data, BYTES, LENGTH),
        Reply::release(&f),
        Reply::ok(data.clone()),
    ];
    let ((), requests) = replay(replies, |base, config| {
        f.library.trust_test_publisher(config);
        let started = Instant::now();
        f.library
            .follow_blocking(SIM, REGION, Vector, base)
            .unwrap();
        let fetch = |bytes| {
            f.library
                .update_followed_blocking(SIM, REGION, base, bytes, &AtomicBool::new(false))
                .unwrap()
                .unwrap()
        };
        assert_eq!(fetch(BYTES).next_bytes, Some(BYTES));
        assert_eq!(fetch(LENGTH).next_bytes, None);
        assert!(
            started.elapsed() >= Duration::from_secs_f64((LENGTH - 16384) as f64 / rate as f64)
        );
        assert_eq!(fs::read(f.stored()).unwrap(), data);
        fs::remove_file(f.stored()).unwrap();
        let before = limit.wait_time();
        let started = Instant::now();
        assert_eq!(fetch(LENGTH).transferred_bytes, LENGTH);
        assert!(
            started.elapsed() >= Duration::from_secs_f64((LENGTH - 16384) as f64 / rate as f64)
        );
        assert!(limit.wait_time() > before);
    });
    assert_eq!(requests.unwrap().len(), 6);
    assert_eq!(f.library.delivery_traffic().archives.body_bytes, 2 * LENGTH);
    assert_eq!(f.library.delivery_traffic().range_requests, 2);
    let total = limit.wait_time();
    limit.close();
    fs::remove_file(f.stored()).unwrap();
    assert_eq!(
        f.library
            .sync_limited_blocking(SIM, REGION, Vector, f.source(), LENGTH)
            .unwrap()
            .transferred_bytes,
        LENGTH
    );
    assert_eq!(limit.wait_time(), total);
}
