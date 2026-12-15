use super::*;

#[test]
fn delivery_requires_independent_grants_and_a_fresh_snapshot_location() {
    let mut site = approved();
    let dir = site._temp.path().join(REGION);
    for uses in [
        json!(["offline", "cache"]),
        json!(["offline", "redistribute"]),
    ] {
        site.policy["layers"]["buildings.pmtiles"]["uses"] = uses;
        assert!(build(&site, &dir).is_err());
        assert!(!dir.exists());
    }
    site.policy["layers"]["buildings.pmtiles"]["uses"] =
        json!(["offline", "cache", "redistribute"]);
    fs::write(site.dist.join("private.jsonl"), b"private").unwrap();
    let (_, key) = build(&site, &dir).unwrap();
    let saved = fs::read(dir.join("release.json")).unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    assert!(!site.dist.join("release.json").exists());
    assert!(!dir.join("private.jsonl").exists());
    assert!(build(&site, &dir).is_err());
    assert_eq!(fs::read(dir.join("release.json")).unwrap(), saved);
    site.trust(&[&key], 1);
    let prepared = plan(&site, &dir).unwrap();
    site.trust(&[], 1);
    assert!(plan(&site, &dir).is_err());
    let store = StubStore::start();
    assert!(prepared.publish_blocking(&store.client(SECRET)).is_err());
    assert!(store.log().is_empty());
}

#[test]
fn only_signed_objects_are_uploaded_before_the_pointer_and_retry_reuses_them() {
    let site = approved();
    let dir = site._temp.path().join(REGION);
    let (id, key) = build(&site, &dir).unwrap();
    site.trust(&[&key], 1);
    fs::write(dir.join("notes.txt"), b"never published").unwrap();
    let publish = plan(&site, &dir).unwrap();
    let store = StubStore::start();
    let client = store.client(SECRET);
    let pointer = format!("maps/{REGION}/release.json");
    assert!(store.log().is_empty());
    let report = publish.publish_blocking(&client).unwrap();
    assert_eq!(report.uploaded, 3);
    assert_eq!(store.log().last().unwrap(), &format!("PUT {pointer}"));
    assert_eq!(store.keys().len(), 3);
    assert_eq!(store.stored_headers(&pointer).unwrap().1, "no-cache");
    for item in publish.items().take(2) {
        assert!(item.key.ends_with(&format!("{}.pmtiles", item.sha256_hex)));
        assert!(
            store
                .stored_headers(&item.key)
                .unwrap()
                .1
                .contains("immutable")
        );
    }
    let repeat = publish.publish_blocking(&client).unwrap();
    assert_eq!((repeat.unchanged, repeat.uploaded), (2, 1));
    install_from_store(&site, &store, &id);
}

#[test]
fn failed_upgrade_keeps_the_installed_release_available_and_rejects_rollbacks() {
    let mut site = approved();
    let first = site._temp.path().join("a");
    let (id, key) = build(&site, &first).unwrap();
    site.trust(&[&key], 1);
    let store = StubStore::start();
    let client = store.client(SECRET);
    let old = plan(&site, &first).unwrap();
    old.publish_blocking(&client).unwrap();
    revised(&mut site, 2);
    let next = site._temp.path().join("b");
    let (new_id, _) = build(&site, &next).unwrap();
    let update = plan(&site, &next).unwrap();
    let changed = update
        .items()
        .find(|i| !store.keys().contains(&i.key))
        .unwrap();
    let saved = fs::read(&changed.local_path).unwrap();
    fs::write(&changed.local_path, b"interrupted").unwrap();
    assert!(plan(&site, &next).is_err());
    assert!(update.publish_blocking(&client).is_err());
    install_from_store(&site, &store, &id);
    fs::write(&changed.local_path, saved).unwrap();
    let report = update.publish_blocking(&client).unwrap();
    assert_eq!((report.uploaded, report.unchanged), (2, 1));
    assert!(report.deleted.is_empty());
    assert_eq!(store.keys().len(), 4);
    assert!(old.publish_blocking(&client).is_err());
    revised(&mut site, 2);
    let conflict = site._temp.path().join("c");
    build(&site, &conflict).unwrap();
    assert!(
        plan(&site, &conflict)
            .unwrap()
            .publish_blocking(&client)
            .is_err()
    );
    install_from_store(&site, &store, &new_id);
}
