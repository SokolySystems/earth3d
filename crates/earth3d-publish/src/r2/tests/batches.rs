//! Uploads sent from several threads: what lands, in which order, and what a failure holds back.

use std::sync::Mutex;

use super::super::*;
use super::stub_store::{SECRET, StubStore, planned, scratch};

#[test]
fn many_tiles_all_land_before_the_documents_that_name_them() {
    let store = StubStore::start();
    let dir = scratch("stub_many");
    let mut items = vec![
        planned(&dir, "earth3d/big/manifest.json", b"{}"),
        planned(&dir, "earth3d/big/citymodel/mesh/tileset.json", b"{}"),
        planned(&dir, "earth3d/big/citymodel/mesh/part-0.json", b"{}"),
    ];
    for n in 0..40 {
        let key = format!("earth3d/big/citymodel/mesh/tiles/{n}.glb");
        items.push(planned(&dir, &key, key.as_bytes()));
    }
    let seen = Mutex::new(Vec::new());

    let report = sync_to_store_reporting(&store.client(SECRET), &items, &[], &|done| {
        seen.lock().expect("lock").push(done);
    })
    .expect("sync");

    assert_eq!(report.uploaded, 43);
    let mut seen = seen.into_inner().expect("lock");
    seen.sort_unstable();
    assert_eq!(seen, (1..=43).collect::<Vec<usize>>());
    let log = store.log();
    assert!(log[..40].iter().all(|l| l.ends_with(".glb")), "{log:?}");
    assert_eq!(
        log[40..],
        [
            "PUT earth3d/big/citymodel/mesh/part-0.json",
            "PUT earth3d/big/citymodel/mesh/tileset.json",
            "PUT earth3d/big/manifest.json",
        ]
    );
    for n in 0..40 {
        let key = format!("earth3d/big/citymodel/mesh/tiles/{n}.glb");
        assert_eq!(
            store.client(SECRET).get_object(&key).expect("get"),
            key.as_bytes()
        );
    }
    drop(std::fs::remove_dir_all(&dir));
}

#[test]
fn a_failing_tile_keeps_every_document_and_every_deletion_back() {
    let store = StubStore::start();
    let dir = scratch("stub_tile_fails");
    store.seed("earth3d/big/old.glb");
    let mut items = vec![planned(&dir, "earth3d/big/manifest.json", b"{}")];
    for n in 0..20 {
        items.push(planned(&dir, &format!("earth3d/big/tiles/{n}.glb"), b"glb"));
    }
    std::fs::write(&items[7].local_path, b"rewritten since it was planned").expect("rewrite");

    let err = sync_to_store(&store.client(SECRET), &items, &["earth3d/big/".to_string()])
        .expect_err("the rewritten tile is refused");

    assert!(err.to_string().contains("changed after"), "{err}");
    let keys = store.keys();
    assert!(keys.contains(&"earth3d/big/old.glb".to_string()));
    assert!(!keys.contains(&"earth3d/big/manifest.json".to_string()));
    drop(std::fs::remove_dir_all(&dir));
}
