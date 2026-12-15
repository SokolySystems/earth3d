use super::*;
use MapScope::{Compact, Ground, Vector};

#[test]
fn latest_tier_wins_and_a_stale_queue_cannot_restore_a_removed_region() {
    let root = tempfile::tempdir().unwrap();
    let lib = Library::new(root.path(), &root.path().join("keys"));
    let mut manager = WorldResources::load_blocking(&lib).unwrap();
    manager.request_blocking("nyc", Vector).unwrap();
    manager.request_blocking("boston", Ground).unwrap();
    manager.request_blocking("nyc", Compact).unwrap();
    let mut other = WorldResources::load_blocking(&lib).unwrap();
    other.request_blocking("nyc", Vector).unwrap();
    let step = manager.step_blocking(ResourceAccess::default()).unwrap();
    assert_eq!(step.region, "nyc");
    let refresh = step.result.unwrap().unwrap();
    assert_eq!(refresh.scope, Vector);
    assert!(refresh.progress.is_none());
    assert!(other.remove_blocking("boston").unwrap());
    assert!(
        manager
            .step_blocking(ResourceAccess::Offline)
            .unwrap()
            .result
            .unwrap()
            .is_none()
    );
    assert!(manager.step_blocking(ResourceAccess::Offline).is_none());
    let view = manager.status_blocking().unwrap();
    assert_eq!(view.regions.len(), 1);
    assert!(view.regions[0].interest.pending);
    assert_eq!(view.storage.stored_bytes, 0);
    assert!(other.remove_blocking("nyc").unwrap());
    assert!(other.step_blocking(ResourceAccess::Offline).is_none());
}

#[test]
fn one_failed_publisher_check_cannot_block_other_targets_or_authorize_another_fetch() {
    let root = tempfile::tempdir().unwrap();
    let lib = Library::new(root.path(), &root.path().join("keys"));
    let mut manager = WorldResources::load_blocking(&lib).unwrap();
    manager.request_blocking("nyc", Compact).unwrap();
    manager.request_blocking("boston", Ground).unwrap();
    let access = ResourceAccess::Publisher {
        base: root.path().to_str().unwrap(),
        transfer_bytes: 1024,
    };
    let first = manager.step_blocking(access).unwrap();
    assert_eq!(first.region, "boston");
    assert!(first.result.is_err());
    let second = manager.step_blocking(ResourceAccess::default()).unwrap();
    assert_eq!(second.region, "nyc");
    assert!(second.result.unwrap().unwrap().progress.is_none());
    assert!(manager.step_blocking(ResourceAccess::Offline).is_none());
    let mut restarted = WorldResources::load_blocking(&lib).unwrap();
    assert_eq!(
        restarted
            .step_blocking(ResourceAccess::Offline)
            .unwrap()
            .region,
        "boston"
    );
}

#[test]
#[ignore = "requires a signed NYC Midtown simulate library and independent trust directory"]
fn signed_midtown_from_another_app_opens_in_the_renderer_without_transfer() {
    use std::{fs, path::PathBuf};

    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let region = "nyc-midtown";
    let temp = tempfile::tempdir().unwrap();
    let source = root.join("earth3d-v1");
    let copy = temp.path().join("earth3d-v1");
    let manifest = copy.join("apps/viewer").join(region);
    fs::create_dir_all(&manifest).unwrap();
    fs::copy(
        source
            .join("apps")
            .join(APP)
            .join(region)
            .join("manifest.json"),
        manifest.join("manifest.json"),
    )
    .unwrap();
    let objects = copy.join("objects");
    fs::create_dir_all(&objects).unwrap();
    let original = Library::new(&root, &trust)
        .open_blocking(APP, region)
        .unwrap();
    for art in &original.verified().manifest().artifacts {
        fs::copy(
            source.join("objects").join(&art.path),
            objects.join(&art.path),
        )
        .unwrap();
    }
    let lib = Library::new(temp.path(), &trust);
    let initial = lib.storage_blocking().unwrap();
    lib.set_quota_blocking(initial.stored_bytes).unwrap();
    let mut manager = WorldResources::load_blocking(&lib).unwrap();
    for tier in [Vector, Compact] {
        manager.request_blocking(region, tier).unwrap();
        let mut restarted = WorldResources::load_blocking(&lib).unwrap();
        let step = restarted.step_blocking(ResourceAccess::default()).unwrap();
        let update = step.result.unwrap().unwrap();
        assert_eq!(update.scope, tier);
        let progress = update.progress.unwrap();
        assert_eq!(progress.transferred_bytes, 0);
        assert_eq!(progress.next_bytes, None);
        let view = restarted.status_blocking().unwrap();
        assert_eq!(view.usage.shared_bytes, progress.plan.selected_bytes);
        assert_eq!(view.usage.exclusive_bytes, 0);
        assert_eq!(view.storage.stored_bytes, initial.stored_bytes);
        assert!(!view.regions[0].interest.pending);
        let map = crate::Region::open_blocking(temp.path(), &trust, region).unwrap();
        assert!(!map.attribution().is_empty());
    }
    assert!(manager.remove_blocking(region).unwrap());
    assert_eq!(
        lib.storage_blocking().unwrap().reclaimable_bytes,
        initial.reclaimable_bytes
    );
    lib.open_blocking("viewer", region).unwrap();
}

#[derive(Default)]
struct Miss(u64);

impl LocalMirror for Miss {
    fn read_blocking(&mut self, _: &str, _: u64, _: &mut [u8]) -> usize {
        self.0 = self.0.wrapping_add(1);
        0
    }
}

#[test]
fn mirror_access_cannot_follow_queue_changes_or_restore_deleted_interests() {
    let root = tempfile::tempdir().unwrap();
    let lib = Library::new(root.path(), &root.path().join("keys"));
    let mut manager = WorldResources::load_blocking(&lib).unwrap();
    manager.request_blocking("nyc", Vector).unwrap();
    manager.request_blocking("boston", Ground).unwrap();
    assert!(lib.remove_blocking(APP, "nyc").unwrap());
    let mut mirror = Miss::default();
    let check = manager
        .step_with_mirror_blocking("nyc", "", 1024, &mut mirror)
        .unwrap();
    assert_eq!(check.region, "nyc");
    assert!(check.result.unwrap().is_none());
    assert!(
        manager
            .step_with_mirror_blocking("nyc", "", 1024, &mut mirror)
            .is_none()
    );
    let other = manager.step_blocking(ResourceAccess::default()).unwrap();
    assert_eq!(other.region, "boston");
    assert!(other.result.unwrap().unwrap().progress.is_none());
    assert_eq!(mirror.0, 0);
}

#[test]
#[ignore = "requires signed offline-only Midtown scenery with a buildings archive"]
fn midtown_offline_only_publisher_never_discloses_the_archive_to_a_mirror() {
    use std::{fs, path::PathBuf};
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    let region = "nyc-midtown";
    let temp = tempfile::tempdir().unwrap();
    let publisher = temp.path().join("publisher");
    let dist = publisher.join(region);
    fs::create_dir_all(&dist).unwrap();
    let source = root.join("earth3d-v1");
    let installed: serde_json::Value = serde_json::from_slice(
        &fs::read(
            source
                .join("apps")
                .join(APP)
                .join(region)
                .join("manifest.json"),
        )
        .unwrap(),
    )
    .unwrap();
    fs::write(
        dist.join("release.json"),
        serde_json::to_vec(&installed["earth3d_release"]["envelope"]).unwrap(),
    )
    .unwrap();
    let original = Library::new(&root, &trust)
        .open_blocking(APP, region)
        .unwrap();
    let vector = original
        .verified()
        .manifest()
        .artifacts
        .iter()
        .find(|a| a.kind == earth3d_core::ArtifactKind::Pmtiles)
        .unwrap();
    fs::copy(
        source.join("objects").join(&vector.path),
        dist.join("buildings.pmtiles"),
    )
    .unwrap();
    let library = Library::new(temp.path(), &trust);
    let mut manager = WorldResources::load_blocking(&library).unwrap();
    manager.request_blocking(region, Vector).unwrap();
    let mut mirror = Miss::default();
    let step = manager
        .step_with_mirror_blocking(
            region,
            publisher.to_str().unwrap(),
            vector.size_bytes,
            &mut mirror,
        )
        .unwrap();
    let result = step.result.unwrap().unwrap();
    assert_eq!(result.scope, Vector);
    assert_eq!(result.publisher_bytes, vector.size_bytes);
    assert_eq!(result.publisher_requests, 1);
    assert_eq!(result.mirror_requests, 0);
    assert_eq!(mirror.0, 0);
    let rendered = crate::Region::open_blocking(temp.path(), &trust, region).unwrap();
    assert!(!rendered.attribution().is_empty());
}
