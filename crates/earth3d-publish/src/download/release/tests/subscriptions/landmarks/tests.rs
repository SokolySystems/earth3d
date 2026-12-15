use super::*;
use MapScope::{City, Silhouette, Vector};

#[test]
fn signed_landmarks_reuse_geometry_and_respect_scope_budget_and_references() {
    let mut f = Shared::new();
    write_site(&mut f, "west", 21.);
    write_site(&mut f, "east", 31.);
    f.site.sign().unwrap();
    let lib = &f.library;
    lib.sync_blocking(BAG, REGION, Vector, f.source()).unwrap();
    let plain = lib.open_blocking(BAG, REGION).unwrap();
    assert!(plain.landmark_ids().next().is_none());
    assert!(plain.landmark_blocking("west", u64::MAX).unwrap().is_none());
    let low = lib
        .sync_blocking(SIM, REGION, Silhouette, f.source())
        .unwrap();
    let store = lib.storage_blocking().unwrap();
    assert_eq!(store.objects, 4);
    assert_eq!(store.stored_bytes, low.selected_bytes);
    let snap = lib.open_blocking(SIM, REGION).unwrap();
    assert_eq!(snap.landmark_ids().collect::<Vec<_>>(), ["east", "west"]);
    let west = snap.landmark_blocking("west", u64::MAX).unwrap().unwrap();
    assert_eq!(west.coarse, glb(1));
    assert!(west.fine.is_none());
    let min = (west.coarse.len() + west.tileset.len()) as u64;
    assert!(snap.landmark_blocking("west", min - 1).unwrap().is_none());
    let plan = lib.plan_blocking(SIM, REGION, City, f.source()).unwrap();
    lib.set_quota_blocking(plan.peak_bytes - 1).unwrap();
    assert!(lib.sync_blocking(SIM, REGION, City, f.source()).is_err());
    lib.set_quota_blocking(plan.peak_bytes).unwrap();
    lib.sync_blocking(SIM, REGION, City, f.source()).unwrap();
    let other = lib
        .sync_blocking(BAG, REGION, City, Source::Installed(SIM))
        .unwrap();
    assert_eq!(other.transfer_bytes, 0);
    assert_eq!(other.reused_bytes, plan.peak_bytes);
    assert_eq!(lib.storage_blocking().unwrap().objects, 6);
    let full = lib.open_blocking(BAG, REGION).unwrap();
    assert!(
        full.landmark_blocking("west", min)
            .unwrap()
            .unwrap()
            .fine
            .is_none()
    );
    let east = full.landmark_blocking("east", u64::MAX).unwrap().unwrap();
    assert_ne!(west.tileset, east.tileset);
    assert_eq!(east.fine.unwrap(), glb(2));
    assert!(full.profile(ArtifactKind::Landmark).is_none());
    assert!(
        full.read_range_blocking(ArtifactKind::Landmark, 0, &mut [0; 1])
            .is_err()
    );
    assert!(
        snap.landmark_blocking("east", u64::MAX)
            .unwrap()
            .unwrap()
            .fine
            .is_none()
    );
    lib.remove_blocking(SIM, REGION).unwrap();
    assert_eq!(lib.purge_blocking().unwrap(), 0);
    lib.remove_blocking(BAG, REGION).unwrap();
    assert_eq!(lib.purge_blocking().unwrap(), plan.peak_bytes);
    assert_eq!(
        full.landmark_blocking("west", u64::MAX)
            .unwrap()
            .unwrap()
            .coarse,
        glb(1)
    );
}

#[test]
fn withheld_fine_never_installs_and_corrupt_upgrade_leaves_the_silhouette() {
    let mut f = Shared::new();
    write_site(&mut f, "site", 12.);
    let fine = "landmarks/site/fine.glb";
    f.site.policy["layers"][fine]["uses"] = json!(["stream"]);
    f.site.sign().unwrap();
    let lib = &f.library;
    let low = lib.sync_blocking(SIM, REGION, City, f.source()).unwrap();
    let map = lib.open_blocking(SIM, REGION).unwrap();
    assert!(
        map.landmark_blocking("site", u64::MAX)
            .unwrap()
            .unwrap()
            .fine
            .is_none()
    );
    assert!(
        !map.verified()
            .allows(ArtifactKind::Landmark, Usage::PeerShare)
    );
    f.site.policy["layers"][fine]["uses"] = json!(["offline"]);
    f.site.policy["revision"] = json!(2);
    f.site.sign().unwrap();
    let plan = lib.plan_blocking(SIM, REGION, City, f.source()).unwrap();
    assert_eq!(plan.transfer_bytes, glb(2).len() as u64);
    assert_eq!(plan.reused_bytes, low.selected_bytes);
    fs::write(f.site.dist.join(fine), b"broken").unwrap();
    assert!(lib.sync_blocking(SIM, REGION, City, f.source()).is_err());
    assert_eq!(
        lib.open_blocking(SIM, REGION)
            .unwrap()
            .verified()
            .revision(),
        1
    );
    fs::write(f.site.dist.join(fine), glb(2)).unwrap();
    lib.sync_blocking(SIM, REGION, City, f.source()).unwrap();
    let active = lib.open_blocking(SIM, REGION).unwrap();
    assert_eq!(active.verified().revision(), 2);
    let objects = f.site._temp.path().join("library/earth3d-v1/objects");
    let path = objects.join(format!("{}.glb", digest(&glb(2))));
    fs::write(path, glb(1)).unwrap();
    assert!(active.landmark_blocking("site", u64::MAX).is_err());
    assert!(lib.open_blocking(SIM, REGION).is_err());
}

#[test]
fn only_self_contained_authorized_landmark_components_can_be_signed() {
    let mut f = Shared::new();
    write_site(&mut f, "tower", 12.);
    assert!(
        register_landmark_blocking(&f.site.dist, "../tower", "CC0", "fixture", "credit").is_err()
    );
    assert!(register_landmark_blocking(&f.site.dist, "tower", "CC0", "fixture", "credit").is_err());
    f.site.policy["layers"]["landmarks/tower/coarse.glb"]["uses"] = json!([]);
    assert!(f.site.sign().is_err());
    f.site.policy["layers"]["landmarks/tower/coarse.glb"]["uses"] = json!(["offline"]);
    let index = "landmarks/tower/tileset.json";
    let path = f.site.dist.join(index);
    let bytes = fs::read_to_string(&path)
        .unwrap()
        .replace("fine.glb", "https://example.org/fine.glb");
    fs::write(path, &bytes).unwrap();
    let manifest = f.site.dist.join("manifest.json");
    let mut m: RegionManifest = json(&fs::read(&manifest).unwrap()).unwrap();
    let art = m.artifacts.iter_mut().find(|a| a.path == index).unwrap();
    art.size_bytes = bytes.len() as u64;
    art.sha256_hex = digest(bytes.as_bytes());
    let raw = serde_json::to_vec(&m).unwrap();
    fs::write(manifest, &raw).unwrap();
    f.site.policy["manifest_sha256"] = json!(digest(&raw));
    assert!(
        f.site
            .sign()
            .unwrap_err()
            .to_string()
            .contains("unsupported offline landmark")
    );
}

#[test]
fn authoring_does_not_rewrite_an_installed_receipt() {
    let mut f = Shared::new();
    write_site(&mut f, "spire", 24.);
    f.site.sign().unwrap();
    f.site.install(City, None).unwrap();
    let dest = f.site.dir.join("landmarks/second");
    fs::create_dir_all(&dest).unwrap();
    for name in ["tileset.json", "coarse.glb", "fine.glb"] {
        fs::copy(
            f.site.dist.join("landmarks/spire").join(name),
            dest.join(name),
        )
        .unwrap();
    }
    assert!(register_landmark_blocking(&f.site.dir, "second", "CC0", "fixture", "credit").is_err());
    assert_eq!(f.site.verify().unwrap().revision(), 1);
}
