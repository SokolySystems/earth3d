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
