use super::*;

#[test]
fn consent_is_bound_to_a_single_eligible_selection() {
    let mut f = Shared::new();
    for (i, uses) in [
        json!(["offline", "peer_share"]),
        json!(["offline", "redistribute"]),
        json!(["offline"]),
    ]
    .into_iter()
    .enumerate()
    {
        f.site.policy["revision"] = json!(i + 1);
        f.site.policy["layers"]["buildings.pmtiles"]["uses"] = uses;
        f.site.sign().unwrap();
        let (id, _) = install(&f);
        assert!(
            f.library
                .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
                .is_err()
        );
    }
    let f = authorized(false);
    let (id, sha) = install(&f);
    let allow = |app, id, kind, cap| {
        f.library
            .allow_local_share_blocking(app, REGION, id, kind, cap)
    };
    assert!(allow(BAG, &id, Pmtiles, BYTES).is_err());
    assert!(allow(SIM, &sha, Pmtiles, BYTES).is_err());
    assert!(allow(SIM, &id, ArtifactKind::MeshPmtiles, BYTES).is_err());
    assert!(allow(SIM, &id, Pmtiles, 0).is_err());
    let mut share = allow(SIM, &id, Pmtiles, BYTES).unwrap();
    assert!(share.read_chunk_blocking("../keys", 0).is_err());
    assert!(share.read_chunk_blocking(&id, 0).is_err());
    assert!(share.read_chunk_blocking(&sha, u64::MAX).is_err());
    assert_eq!(share.remaining_bytes(), BYTES);
    let bytes = fs::read(f.stored()).unwrap();
    assert_eq!(share.read_chunk_blocking(&sha, 0).unwrap(), bytes);
    assert_eq!(share.remaining_bytes(), BYTES - bytes.len() as u64);
    share.revoke();
    assert!(share.read_chunk_blocking(&sha, 0).is_err());
    assert!(f.library.open_blocking(SIM, REGION).is_ok());
}

#[test]
fn indexed_chunks_charge_only_verified_bytes_and_reject_changed_content() {
    let f = authorized(true);
    let (id, sha) = install(&f);
    let mut share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES + 71)
        .unwrap();
    let mut bytes = fs::read(f.stored()).unwrap();
    assert_eq!(
        share.read_chunk_blocking(&sha, 1).unwrap(),
        bytes[BYTES as usize..2 * BYTES as usize]
    );
    assert!(share.read_chunk_blocking(&sha, 0).is_err());
    assert_eq!(
        share.read_chunk_blocking(&sha, 2).unwrap(),
        bytes[2 * BYTES as usize..]
    );
    assert_eq!(share.remaining_bytes(), 0);
    assert!(share.read_chunk_blocking(&sha, 2).is_err());
    let mut next = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, LENGTH)
        .unwrap();
    bytes[BYTES as usize] ^= 1;
    fs::write(f.stored(), bytes).unwrap();
    assert!(next.read_chunk_blocking(&sha, 1).is_err());
    assert!(next.read_chunk_blocking(&sha, 0).is_err());
    assert_eq!(next.remaining_bytes(), LENGTH);
}

#[test]
fn large_unindexed_object_remains_local() {
    let f = authorized(true);
    f.site.sign().unwrap();
    let (id, _) = install(&f);
    assert!(f.library.open_blocking(SIM, REGION).is_ok());
    assert!(
        f.library
            .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, LENGTH)
            .is_err()
    );
}

#[test]
fn trust_removal_unsubscribe_and_replacement_end_live_permissions() {
    for action in 0..4 {
        let mut f = authorized(false);
        let (id, sha) = install(&f);
        let mut share = f
            .library
            .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
            .unwrap();
        assert!(share.read_chunk_blocking(&sha, 0).is_ok());
        match action {
            0 => f.site.trust(&[], 1),
            1 => assert!(f.library.remove_blocking(SIM, REGION).unwrap()),
            2 => {
                f.site.policy["revision"] = json!(2);
                f.site.sign().unwrap();
                install(&f);
            }
            _ => {
                f.library
                    .sync_blocking(SIM, REGION, MapScope::Compact, f.source())
                    .unwrap();
            }
        }
        assert!(share.read_chunk_blocking(&sha, 0).is_err());
    }
}

#[test]
fn expired_signed_pin_can_be_read_but_never_shared() {
    let mut f = authorized(false);
    install(&f);
    f.site.policy["expires"] = json!("2001-01-01T00:00:00Z");
    let (expired, _) = f.site.sign().unwrap();
    f.site.install(Vector, Some(&expired)).unwrap();
    let slot = f
        .site
        ._temp
        .path()
        .join("library/earth3d-v1/apps")
        .join(SIM)
        .join(REGION);
    fs::copy(f.site.dir.join("manifest.json"), slot.join("manifest.json")).unwrap();
    let open = f.library.open_blocking(SIM, REGION).unwrap();
    assert_eq!(open.verified().id(), expired);
    assert!(
        f.library
            .allow_local_share_blocking(SIM, REGION, &expired, Pmtiles, BYTES)
            .is_err()
    );
}

use crate::library::LocalMirror;

fn receiver(f: &Shared) -> Library {
    let root = f.site._temp.path();
    Library::new(&root.join("receiver"), &root.join("keys"))
}

#[test]
fn independent_clients_transfer_verified_blocks_with_the_publisher_archive_absent() {
    for indexed in [false, true] {
        let f = authorized(indexed);
        let (id, sha) = install(&f);
        let total = fs::metadata(f.stored()).unwrap().len();
        let mut share = f
            .library
            .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, total)
            .unwrap();
        fs::remove_file(f.site.dist.join("buildings.pmtiles")).unwrap();
        let dest = receiver(&f);
        let first = dest
            .sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, BYTES, &mut share)
            .unwrap();
        assert_eq!(first.progress.next_bytes, indexed.then_some(BYTES));
        assert_eq!((first.mirror_requests, first.mirror_hits), (1, 1));
        assert_eq!((first.publisher_requests, first.publisher_bytes), (0, 0));
        assert_eq!(first.accepted_bytes, total.min(BYTES));
        assert_eq!(first.rejected_bytes, 0);
        if indexed {
            assert!(dest.open_blocking(BAG, REGION).is_err());
            let rest = dest
                .sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, total - BYTES, &mut share)
                .unwrap();
            assert_eq!(rest.progress.plan.reused_bytes, BYTES);
            assert_eq!(rest.progress.transferred_bytes, total - BYTES);
            assert_eq!((rest.mirror_requests, rest.mirror_hits), (2, 2));
            assert_eq!((rest.publisher_requests, rest.publisher_bytes), (0, 0));
            assert_eq!(rest.accepted_bytes, total - BYTES);
            assert_eq!(rest.progress.next_bytes, None);
        }
        assert_eq!(share.remaining_bytes(), 0);
        let map = dest.open_blocking(BAG, REGION).unwrap();
        assert_eq!(map.verified().id(), id);
        let mut bytes = vec![0; total as usize];
        map.read_range_blocking(Pmtiles, 0, &mut bytes).unwrap();
        assert_eq!(digest(&bytes), sha);
        assert_eq!(
            dest.sync_blocking(SIM, REGION, Vector, Source::Installed(BAG))
                .unwrap()
                .transfer_bytes,
            0
        );
    }
}

struct Damaged {
    requests: Vec<u64>,
    received: usize,
}

impl LocalMirror for Damaged {
    fn read_blocking(&mut self, _: &str, index: u64, dst: &mut [u8]) -> usize {
        self.requests.push(index);
        dst.fill(99);
        self.received.min(dst.len())
    }
}

#[test]
fn corrupt_mirror_charges_a_single_attempt_and_origin_resumes_without_exceeding_cap() {
    let f = authorized(true);
    let (id, _) = install(&f);
    let dest = receiver(&f);
    let mut damaged = Damaged {
        requests: vec![],
        received: BYTES as usize,
    };
    let first = dest
        .sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, BYTES * 2, &mut damaged)
        .unwrap();
    assert_eq!(damaged.requests, [0]);
    assert_eq!(first.progress.transferred_bytes, BYTES * 2);
    assert_eq!(first.accepted_bytes, 0);
    assert_eq!(first.rejected_bytes, BYTES);
    assert_eq!(first.progress.next_bytes, Some(BYTES));
    assert!(dest.open_blocking(BAG, REGION).is_err());
    damaged.received = 13;
    let rest = dest
        .sync_with_mirror_blocking(
            BAG,
            REGION,
            Vector,
            &f.base,
            LENGTH - BYTES + 13,
            &mut damaged,
        )
        .unwrap();
    assert_eq!(damaged.requests, [0, 1]);
    assert_eq!(rest.progress.plan.reused_bytes, BYTES);
    assert_eq!(rest.progress.transferred_bytes, LENGTH - BYTES + 13);
    assert_eq!(rest.rejected_bytes, 13);
    assert_eq!((rest.mirror_requests, rest.mirror_hits), (1, 0));
    assert_eq!(
        (rest.publisher_requests, rest.publisher_bytes),
        (1, LENGTH - BYTES)
    );
    assert_eq!(dest.open_blocking(BAG, REGION).unwrap().verified().id(), id);
}

#[test]
fn revoked_mirror_falls_back_only_for_missing_chunks() {
    let f = authorized(true);
    let (id, _) = install(&f);
    let mut share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, LENGTH)
        .unwrap();
    let dest = receiver(&f);
    let start = dest
        .sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, BYTES, &mut share)
        .unwrap();
    assert_eq!(start.accepted_bytes, BYTES);
    share.revoke();
    let end = dest
        .sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, LENGTH, &mut share)
        .unwrap();
    assert_eq!(end.accepted_bytes, 0);
    assert_eq!(end.rejected_bytes, 0);
    assert_eq!(end.progress.transferred_bytes, LENGTH - BYTES);
    assert_eq!(share.remaining_bytes(), LENGTH - BYTES);
    assert_eq!(dest.open_blocking(BAG, REGION).unwrap().verified().id(), id);
}

#[test]
fn missing_grants_and_untrusted_metadata_never_disclose_requests_to_the_mirror() {
    let f = Shared::new();
    let dest = receiver(&f);
    let mut damaged = Damaged {
        requests: vec![],
        received: 0,
    };
    let plain = dest
        .sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, BYTES, &mut damaged)
        .unwrap();
    assert_eq!(plain.accepted_bytes, 0);
    assert_eq!((plain.mirror_requests, plain.mirror_hits), (0, 0));
    assert_eq!(plain.publisher_requests, 1);
    assert_eq!(plain.publisher_bytes, plain.progress.transferred_bytes);
    assert_eq!(plain.progress.next_bytes, None);
    let f = authorized(false);
    let dest = receiver(&f);
    f.site.trust(&[], 1);
    assert!(
        dest.sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, BYTES, &mut damaged)
            .is_err()
    );
    assert!(damaged.requests.is_empty());
}

#[test]
fn mirror_exhaustion_opens_one_matching_publisher_range_then_warm_install_needs_neither() {
    use std::net::{TcpListener, TcpStream};
    let f = authorized(true);
    let (id, _) = install(&f);
    let mut share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, BYTES)
        .unwrap();
    let dest = receiver(&f);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let release = fs::read(f.site.dist.join("release.json")).unwrap();
    let bytes = fs::read(f.stored()).unwrap();
    let worker = std::thread::Builder::new()
        .name("mirror-fallback-publisher".into())
        .spawn(move || super::super::tests::serve_blocking(listener, release, bytes, false))
        .unwrap();
    let mut sync = || {
        dest.sync_with_mirror_blocking(
            BAG,
            REGION,
            Vector,
            &format!("http://{addr}"),
            LENGTH,
            &mut share,
        )
    };
    let cold = sync().unwrap();
    let warm = sync().unwrap();
    drop(TcpStream::connect(addr).unwrap());
    let reads = worker.join().unwrap();
    assert_eq!(
        reads,
        [Some(format!("range: bytes={BYTES}-{}", LENGTH - 1))]
    );
    assert_eq!((cold.mirror_requests, cold.mirror_hits), (2, 1));
    assert_eq!(cold.accepted_bytes, BYTES);
    assert_eq!(cold.rejected_bytes, 0);
    assert_eq!(cold.publisher_requests, reads.len() as u64);
    assert_eq!(cold.publisher_bytes, LENGTH - BYTES);
    assert_eq!(cold.progress.transferred_bytes, LENGTH);
    assert_eq!(warm.progress.plan.reused_bytes, LENGTH);
    assert_eq!((warm.mirror_requests, warm.publisher_requests), (0, 0));
    assert_eq!(warm.progress.transferred_bytes, 0);
}

#[test]
fn saved_mirror_refresh_rechecks_the_target_and_resumes_after_restart() {
    let f = authorized(true);
    let (id, _) = install(&f);
    let dest = receiver(&f);
    let mut share = f
        .library
        .allow_local_share_blocking(SIM, REGION, &id, Pmtiles, LENGTH)
        .unwrap();
    dest.set_interest_blocking(BAG, REGION, MapScope::Compact)
        .unwrap();
    dest.set_interest_blocking(BAG, REGION, Vector).unwrap();
    fs::remove_file(f.site.dist.join("buildings.pmtiles")).unwrap();
    let first = dest
        .refresh_with_mirror_blocking(BAG, REGION, &f.base, BYTES, &mut share)
        .unwrap()
        .unwrap();
    assert_eq!(first.scope, Vector);
    assert_eq!(first.accepted_bytes, BYTES);
    assert_eq!(first.progress.next_bytes, Some(BYTES));
    assert!(dest.interests_blocking(BAG).unwrap()[0].pending);
    let reopened = receiver(&f);
    let rest = reopened
        .refresh_with_mirror_blocking(BAG, REGION, &f.base, LENGTH, &mut share)
        .unwrap()
        .unwrap();
    assert_eq!(rest.accepted_bytes, LENGTH - BYTES);
    assert_eq!(rest.progress.plan.reused_bytes, BYTES);
    assert_eq!(rest.progress.next_bytes, None);
    assert_eq!(rest.publisher_requests, 0);
    assert_eq!(
        reopened.open_blocking(BAG, REGION).unwrap().verified().id(),
        id
    );
    assert!(dest.remove_blocking(BAG, REGION).unwrap());
    fs::remove_file(f.site.dist.join("release.json")).unwrap();
    assert!(
        reopened
            .refresh_with_mirror_blocking(BAG, REGION, &f.base, LENGTH, &mut share)
            .unwrap()
            .is_none()
    );
    assert!(reopened.interests_blocking(BAG).unwrap().is_empty());
}

#[test]
fn stopping_during_a_lookup_prevents_fallback_and_activation() {
    struct CancelOnRead(bool);
    impl LocalMirror for CancelOnRead {
        fn cancelled(&self) -> bool {
            self.0
        }

        fn read_blocking(&mut self, _: &str, _: u64, _: &mut [u8]) -> usize {
            self.0 = true;
            0
        }
    }
    for indexed in [false, true] {
        let f = authorized(indexed);
        fs::remove_file(f.site.dist.join("buildings.pmtiles")).unwrap();
        let mut mirror = CancelOnRead(false);
        let result =
            f.library
                .sync_with_mirror_blocking(BAG, REGION, Vector, &f.base, LENGTH, &mut mirror);
        assert!(mirror.cancelled());
        assert!(
            matches!(result, Err(PublishError::DownloadCancelled)),
            "{result:?}"
        );
        assert!(f.library.open_blocking(BAG, REGION).is_err());
    }
}

#[test]
fn regional_grants_require_every_layer_and_revoke_independently() {
    let mut f = authorized(false);
    let layers = [Pmtiles, ArtifactKind::MeshPmtiles];
    for allowed in [false, true] {
        if allowed {
            f.site.policy["revision"] = json!(2);
            f.site.policy["layers"]["landmarks.pmtiles"]["uses"] =
                json!(["offline", "peer_share", "redistribute"]);
            f.site.sign().unwrap();
        }
        let id = f
            .library
            .sync_blocking(SIM, REGION, MapScope::Compact, f.source())
            .unwrap()
            .release_id;
        let approve = |kinds: &[ArtifactKind]| {
            f.library
                .allow_local_layers_blocking(SIM, REGION, &id, kinds, BYTES)
        };
        assert!(approve(&[]).is_err());
        assert!(approve(&[Pmtiles, Pmtiles]).is_err());
        if !allowed {
            assert!(approve(&layers).is_err());
            continue;
        }
        let mut shares = approve(&layers).unwrap();
        let buildings = hash_file_sha256(&f.stored()).unwrap().1;
        let mesh = f.site.dist.join("landmarks.pmtiles");
        let sha = hash_file_sha256(&mesh).unwrap().1;
        shares[0].revoke();
        assert!(shares[0].read_chunk_blocking(&buildings, 0).is_err());
        assert!(shares[1].read_chunk_blocking(&buildings, 0).is_err());
        assert_eq!(
            shares[1].read_chunk_blocking(&sha, 0).unwrap(),
            fs::read(mesh).unwrap()
        );
    }
}
