use super::*;
use crate::library::RefreshSource::{Publisher, Shared as Local};
use MapScope::{Compact, Vector};

#[test]
fn layer_hints_are_scoped_to_installed_archives_and_source_zooms() {
    let f = Shared::new();
    let lib = &f.library;
    lib.sync_blocking(SIM, REGION, Compact, f.source()).unwrap();
    let sim = lib.open_blocking(SIM, REGION).unwrap();
    let mesh = ArtifactKind::MeshPmtiles;
    assert!(sim.has_vector_layer(mesh, "street_lights", 0));
    assert!(!sim.has_vector_layer(mesh, "street_lights", 1));
    assert!(!sim.has_vector_layer(mesh, "outside", 0));
    assert!(!sim.has_vector_layer(mesh, "missing_bounds", 0));
    assert!(!sim.has_vector_layer(ArtifactKind::Pmtiles, "street_lights", 0));
    lib.sync_blocking(BAG, REGION, Vector, Source::Installed(SIM))
        .unwrap();
    let bag = lib.open_blocking(BAG, REGION).unwrap();
    assert!(!bag.has_vector_layer(mesh, "street_lights", 0));
}

#[test]
fn offline_reference_shares_bytes_and_purge_keeps_open_handles_alive() {
    let f = Shared::new();
    let lib = &f.library;
    let initial = lib.sync_blocking(SIM, REGION, Compact, f.source()).unwrap();
    fs::remove_dir_all(&f.site.dist).unwrap();
    let second = lib
        .sync_blocking(BAG, REGION, Vector, Source::Installed(SIM))
        .unwrap();
    assert_eq!(second.transfer_bytes, 0);
    assert_eq!(second.reused_bytes, second.selected_bytes);
    let bytes = lib.storage_blocking().unwrap();
    assert_eq!(bytes.stored_bytes, initial.selected_bytes);
    assert_eq!((bytes.objects, bytes.subscriptions), (2, 2));
    let sim = lib.open_blocking(SIM, REGION).unwrap();
    assert!(lib.remove_blocking(SIM, REGION).unwrap());
    assert!(!lib.remove_blocking(SIM, REGION).unwrap());
    assert!(lib.open_blocking(SIM, REGION).is_err());
    let mesh_bytes = initial.selected_bytes - second.selected_bytes;
    assert_eq!(lib.purge_blocking().unwrap(), mesh_bytes);
    let bag = lib.open_blocking(BAG, REGION).unwrap();
    let mut header = [0; 8];
    assert!(
        bag.read_range_blocking(ArtifactKind::MeshPmtiles, 0, &mut header)
            .is_err()
    );
    assert!(
        bag.read_range_blocking(ArtifactKind::Pmtiles, u64::MAX, &mut header)
            .is_err()
    );
    sim.read_range_blocking(ArtifactKind::MeshPmtiles, 0, &mut header)
        .unwrap();
    assert_eq!(&header, b"PMTiles\x03");
    assert!(lib.remove_blocking(BAG, REGION).unwrap());
    assert_eq!(lib.purge_blocking().unwrap(), second.selected_bytes);
    assert_eq!(lib.storage_blocking().unwrap().objects, 0);
    bag.read_range_blocking(ArtifactKind::Pmtiles, 0, &mut header)
        .unwrap();
    assert_eq!(&header, b"PMTiles\x03");
}

#[test]
fn quota_blocks_upgrade_without_evicting_or_fetching_and_survives_reopen() {
    let f = Shared::new();
    let base = f
        .library
        .sync_blocking(BAG, REGION, Vector, f.source())
        .unwrap();
    f.library.set_quota_blocking(base.selected_bytes).unwrap();
    let lib = Library::new(
        &f.site._temp.path().join("library"),
        &f.site._temp.path().join("keys"),
    );
    let plan = lib.plan_blocking(BAG, REGION, Compact, f.source()).unwrap();
    assert!(!plan.fits());
    assert_eq!(plan.reused_bytes, base.selected_bytes);
    fs::remove_file(f.site.dist.join("landmarks.pmtiles")).unwrap();
    let err = lib
        .sync_blocking(BAG, REGION, Compact, f.source())
        .unwrap_err();
    assert!(err.to_string().contains("quota exceeded"));
    assert_eq!(lib.storage_blocking().unwrap().objects, 1);
    assert_eq!(lib.subscriptions_blocking(BAG).unwrap()[0].scope, Vector);
    assert_eq!(
        lib.open_blocking(BAG, REGION).unwrap().verified().id(),
        base.release_id
    );
    let shared = lib
        .sync_blocking(SIM, REGION, Vector, Source::Installed(BAG))
        .unwrap();
    assert!(shared.fits());
    assert!(
        lib.sync_blocking(SIM, REGION, Compact, Source::Installed(BAG))
            .is_err()
    );
}

#[test]
fn interrupted_sync_reuses_one_completed_object_and_repairs_only_corruption() {
    let f = Shared::new();
    let lib = &f.library;
    let mesh = f.site.dist.join("landmarks.pmtiles");
    let old = fs::read(&mesh).unwrap();
    fs::write(&mesh, b"bad").unwrap();
    assert!(lib.sync_blocking(SIM, REGION, Compact, f.source()).is_err());
    let storage = lib.storage_blocking().unwrap();
    assert_eq!(storage.subscriptions, 0);
    assert_eq!(storage.objects, 1);
    fs::remove_file(f.site.dist.join("buildings.pmtiles")).unwrap();
    fs::write(&mesh, &old).unwrap();
    let result = lib.sync_blocking(SIM, REGION, Compact, f.source()).unwrap();
    assert_eq!(result.transfer_bytes, old.len() as u64);
    assert_eq!(result.reused_bytes, storage.stored_bytes);
    lib.sync_blocking(BAG, REGION, Compact, Source::Installed(SIM))
        .unwrap();
    let path = f
        .site
        ._temp
        .path()
        .join("library/earth3d-v1/objects")
        .join(format!("{}.pmtiles", digest(&old)));
    fs::write(&path, b"damaged").unwrap();
    assert!(lib.open_blocking(BAG, REGION).is_err());
    let repaired = lib.sync_blocking(SIM, REGION, Compact, f.source()).unwrap();
    assert_eq!(repaired.transfer_bytes, old.len() as u64);
    assert!(lib.open_blocking(BAG, REGION).is_ok());
}

#[test]
fn subscriptions_cannot_downgrade_or_bypass_each_clients_trust() {
    let mut f = Shared::new();
    f.library
        .sync_blocking(BAG, REGION, Vector, f.source())
        .unwrap();
    f.site.policy["revision"] = json!(2);
    f.site.sign().unwrap();
    f.library
        .sync_blocking(SIM, REGION, Compact, f.source())
        .unwrap();
    assert!(
        f.library
            .sync_blocking(SIM, REGION, Vector, Source::Installed(BAG))
            .is_err()
    );
    let other = Library::new(
        &f.site._temp.path().join("library"),
        &f.site._temp.path().join("unknown"),
    );
    assert!(other.open_blocking(SIM, REGION).is_err());
    assert!(
        other
            .sync_blocking("other", REGION, Vector, Source::Installed(SIM))
            .is_err()
    );
    assert_eq!(other.purge_blocking().unwrap(), 0);
    assert_eq!(
        f.library
            .open_blocking(SIM, REGION)
            .unwrap()
            .verified()
            .revision(),
        2
    );
}

#[test]
fn damaged_reference_prevents_collection_and_bad_names_cannot_escape_the_library() {
    let f = Shared::new();
    let lib = &f.library;
    for id in ["", "other/dir", "../other", "a\\b", "."] {
        assert!(lib.sync_blocking(id, REGION, Vector, f.source()).is_err());
        assert!(lib.remove_blocking(BAG, id).is_err());
    }
    lib.sync_blocking(SIM, REGION, Compact, f.source()).unwrap();
    let dir = f.site._temp.path().join("library/earth3d-v1");
    let path = dir
        .join("apps")
        .join(SIM)
        .join(REGION)
        .join("manifest.json");
    fs::write(path, b"{}").unwrap();
    assert!(lib.purge_blocking().is_err());
    assert_eq!(fs::read_dir(dir.join("objects")).unwrap().count(), 2);
}

#[cfg(unix)]
#[test]
fn linked_object_directory_is_never_scanned_or_purged() {
    let f = Shared::new();
    let root = f.site._temp.path().join("library/earth3d-v1");
    fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(&f.site.dist, root.join("objects")).unwrap();
    assert!(f.library.purge_blocking().is_err());
    assert!(
        f.library
            .sync_blocking(SIM, REGION, Vector, f.source())
            .is_err()
    );
    assert!(f.site.dist.join("buildings.pmtiles").is_file());
}

#[test]
fn virtual_maplibre_paths_bind_a_region_to_only_its_selected_bytes() {
    let f = Shared::new();
    let lib = &f.library;
    lib.sync_blocking(SIM, REGION, Compact, f.source()).unwrap();
    lib.sync_blocking(BAG, REGION, Vector, Source::Installed(SIM))
        .unwrap();
    let sim = lib.open_blocking(SIM, REGION).unwrap();
    let bag = lib.open_blocking(BAG, REGION).unwrap();
    let docs = sim.documents().unwrap();
    assert_eq!(docs.style["sources"].as_object().unwrap().len(), 1);
    assert!(docs.style.get("terrain").is_none());
    let urls = docs.entry.urls.unwrap();
    let vector = urls.pmtiles.unwrap();
    let mesh = urls.mesh_pmtiles.unwrap();
    let path = mesh.strip_prefix('.').unwrap();
    assert_eq!(sim.archive_for_path(path), Some(ArtifactKind::MeshPmtiles));
    assert_eq!(bag.archive_for_path(path), None);
    assert_eq!(bag.tile_payload(ArtifactKind::MeshPmtiles), None);
    assert_eq!(
        bag.archive_for_path(vector.strip_prefix('.').unwrap()),
        Some(ArtifactKind::Pmtiles)
    );
    assert_eq!(
        sim.archive_for_path(&path.replace(REGION, "unrelated")),
        None
    );
    assert_eq!(sim.archive_for_path("/data/../private"), None);
    assert_eq!(docs.tilejson["pmtiles"], format!(".{vector}"));
    assert_eq!(
        docs.style["sources"]["earth3d"]["url"],
        format!("pmtiles://.{vector}")
    );
}

pub(super) fn with_ground() -> Shared {
    let mut f = Shared::new();
    let path = f.site.dist.join("manifest.json");
    let mut manifest: RegionManifest = json(&fs::read(&path).unwrap()).unwrap();
    for (kind, name) in [
        (ArtifactKind::TerrainPmtiles, "terrain.pmtiles"),
        (ArtifactKind::ImageryPmtiles, "imagery.pmtiles"),
    ] {
        manifest.artifacts.push(archive(&f.site.dist, kind, name));
        f.site.policy["layers"][name] =
            json!({"origin":"generated","uses":["offline"],"share_alike":false});
    }
    let raw = serde_json::to_vec(&manifest).unwrap();
    fs::write(path, &raw).unwrap();
    f.site.policy["manifest_sha256"] = json!(digest(&raw));
    f.site.sign().unwrap();
    f
}

#[test]
fn ground_layers_are_shared_by_digest_but_scoped_by_application() {
    let f = with_ground();
    let lib = &f.library;
    let base = lib.sync_blocking(SIM, REGION, Compact, f.source()).unwrap();
    let prior = lib.open_blocking(SIM, REGION).unwrap();
    assert!(
        prior
            .documents()
            .unwrap()
            .entry
            .urls
            .unwrap()
            .imagery_pmtiles
            .is_none()
    );
    let plan = lib
        .sync_blocking(SIM, REGION, MapScope::Detailed, f.source())
        .unwrap();
    assert_eq!(plan.reused_bytes, base.selected_bytes);
    let extra = plan.selected_bytes - base.selected_bytes;
    assert_eq!(plan.transfer_bytes, extra);
    assert!(extra > 0);
    fs::remove_dir_all(&f.site.dist).unwrap();
    let bag = lib
        .sync_blocking(BAG, REGION, MapScope::Scenery, Source::Installed(SIM))
        .unwrap();
    assert_eq!(bag.transfer_bytes, 0);
    let map = lib.open_blocking(BAG, REGION).unwrap();
    let urls = map.documents().unwrap().entry.urls.unwrap();
    assert!(urls.mesh_pmtiles.is_none());
    for (kind, url) in [
        (ArtifactKind::TerrainPmtiles, urls.terrain_pmtiles),
        (ArtifactKind::ImageryPmtiles, urls.imagery_pmtiles),
    ] {
        let url = url.unwrap();
        assert_eq!(
            map.archive_for_path(url.strip_prefix('.').unwrap()),
            Some(kind)
        );
        assert!(prior.profile(kind).is_none());
        assert!(map.verified().allows(kind, Usage::Offline));
        assert!(!map.verified().allows(kind, Usage::PeerShare));
    }
    assert_eq!(lib.storage_blocking().unwrap().objects, 4);
}

#[test]
fn ground_grants_and_integrity_are_checked_before_activation() {
    let mut f = with_ground();
    let lib = &f.library;
    lib.sync_blocking(SIM, REGION, Vector, f.source()).unwrap();
    f.site.policy["layers"]["terrain.pmtiles"]["uses"] = json!(["stream"]);
    assert!(f.site.sign().is_err());
    fs::write(f.site.dist.join("imagery.pmtiles"), b"corrupt").unwrap();
    assert!(
        lib.sync_blocking(SIM, REGION, MapScope::Scenery, f.source())
            .is_err()
    );
    let map = lib.open_blocking(SIM, REGION).unwrap();
    assert_eq!(map.verified().manifest().artifacts.len(), 1);
    assert!(map.profile(ArtifactKind::TerrainPmtiles).is_none());
}

#[test]
fn paused_first_install_and_tier_upgrade_resume_from_saved_targets() {
    let f = Shared::new();
    let root = f.site._temp.path();
    let lib = &f.library;
    let publisher = Publisher(&f.base);
    let plan = lib.plan_blocking(SIM, REGION, Vector, f.source()).unwrap();
    assert!(lib.interests_blocking(SIM).unwrap().is_empty());
    let paused = lib
        .sync_limited_blocking(SIM, REGION, Vector, f.source(), 0)
        .unwrap();
    assert_eq!(paused.next_bytes, Some(plan.selected_bytes));
    let lib = Library::new(&root.join("library"), &root.join("keys"));
    let target = lib.interests_blocking(SIM).unwrap().pop().unwrap();
    assert_eq!(target.scope, Vector);
    assert!(target.active.is_none());
    assert!(lib.subscriptions_blocking(SIM).unwrap().is_empty());
    let installed = lib
        .refresh_blocking(SIM, REGION, publisher, plan.selected_bytes)
        .unwrap()
        .unwrap();
    assert_eq!(
        installed.progress.unwrap().transferred_bytes,
        plan.selected_bytes
    );
    lib.sync_limited_blocking(SIM, REGION, Compact, f.source(), 0)
        .unwrap();
    let target = lib.interests_blocking(SIM).unwrap().pop().unwrap();
    assert_eq!(target.scope, Compact);
    assert_eq!(target.active.unwrap().scope, Vector);
    assert_eq!(
        lib.open_blocking(SIM, REGION).unwrap().verified().scope(),
        Vector
    );
    let completed = lib
        .refresh_blocking(SIM, REGION, publisher, u64::MAX)
        .unwrap()
        .unwrap();
    assert_eq!(
        completed.progress.unwrap().plan.reused_bytes,
        plan.selected_bytes
    );
    assert_eq!(
        lib.open_blocking(SIM, REGION).unwrap().verified().scope(),
        Compact
    );
    assert!(lib.interests_blocking(BAG).unwrap().is_empty());
}

#[test]
fn offline_refresh_discovers_other_clients_and_preserves_the_active_tier_on_a_miss() {
    let f = Shared::new();
    let lib = &f.library;
    lib.set_interest_blocking(BAG, REGION, Vector).unwrap();
    let offline = || {
        lib.refresh_blocking(BAG, REGION, Local, 0)
            .unwrap()
            .unwrap()
            .progress
    };
    assert!(offline().is_none());
    lib.sync_blocking(SIM, REGION, Vector, f.source()).unwrap();
    let first = offline().unwrap();
    assert_eq!(first.transferred_bytes, 0);
    assert_eq!(first.plan.reused_bytes, first.plan.selected_bytes);
    lib.set_interest_blocking(BAG, REGION, Compact).unwrap();
    assert!(offline().is_none());
    assert_eq!(
        lib.open_blocking(BAG, REGION).unwrap().verified().scope(),
        Vector
    );
    let richer = lib.sync_blocking(SIM, REGION, Compact, f.source()).unwrap();
    fs::remove_dir_all(&f.site.dist).unwrap();
    lib.set_quota_blocking(0).unwrap();
    let adoption = offline().unwrap();
    assert_eq!(adoption.plan.reused_bytes, richer.selected_bytes);
    assert_eq!(adoption.transferred_bytes, 0);
    assert!(lib.remove_blocking(SIM, REGION).unwrap());
    assert_eq!(lib.purge_blocking().unwrap(), 0);
    assert_eq!(
        lib.open_blocking(BAG, REGION).unwrap().verified().scope(),
        Compact
    );
}

#[test]
fn stale_refresh_cannot_restore_a_removed_interest_or_overwrite_a_tier_change() {
    let f = Shared::new();
    let lib = &f.library;
    lib.set_interest_blocking(BAG, REGION, Compact).unwrap();
    let listed = lib.interests_blocking(BAG).unwrap().pop().unwrap();
    assert!(lib.remove_blocking(BAG, REGION).unwrap());
    assert!(!lib.remove_blocking(BAG, REGION).unwrap());
    let run = || {
        lib.refresh_blocking(BAG, &listed.region, Publisher(&f.base), u64::MAX)
            .unwrap()
    };
    assert!(run().is_none());
    assert_eq!(lib.storage_blocking().unwrap().stored_bytes, 0);
    lib.set_interest_blocking(BAG, REGION, Vector).unwrap();
    assert_eq!(run().unwrap().scope, Vector);
    lib.set_interest_blocking(BAG, REGION, Compact).unwrap();
    assert!(lib.remove_blocking(BAG, REGION).unwrap());
    assert!(run().is_none());
    assert!(lib.interests_blocking(BAG).unwrap().is_empty());
}

#[test]
fn shared_refresh_checks_key_policy_before_preferring_the_highest_revision() {
    let mut f = Shared::new();
    let lib = &f.library;
    let (_, a) = f.site.sign().unwrap();
    lib.sync_blocking("alpha", REGION, Compact, f.source())
        .unwrap();
    f.site.rotate();
    f.site.policy["revision"] = json!(2);
    let (_, b) = f.site.sign().unwrap();
    f.site.trust(&[&b], 1);
    lib.sync_blocking("beta", REGION, Compact, f.source())
        .unwrap();
    lib.set_interest_blocking(BAG, REGION, Vector).unwrap();
    let local = || {
        lib.refresh_blocking(BAG, REGION, Local, 0)
            .unwrap()
            .unwrap()
            .progress
    };
    f.site.trust(&[&a], 1);
    assert_eq!(local().unwrap().plan.revision, 1);
    f.site.trust(&[&a, &b], 1);
    assert_eq!(local().unwrap().plan.revision, 2);
    f.site.trust(&[&a], 1);
    assert!(local().is_none());
    assert_eq!(lib.subscriptions_blocking(BAG).unwrap()[0].revision, 2);
}

#[test]
fn conflicting_trusted_revisions_do_not_depend_on_client_order() {
    let mut f = Shared::new();
    let lib = &f.library;
    lib.sync_blocking("alpha", REGION, Vector, f.source())
        .unwrap();
    f.site.policy["expires"] = json!("9998-01-01T00:00:00Z");
    f.site.sign().unwrap();
    lib.sync_blocking("beta", REGION, Vector, f.source())
        .unwrap();
    lib.set_interest_blocking(BAG, REGION, Vector).unwrap();
    assert!(lib.catalog_blocking(None).is_err());
    let err = lib.refresh_blocking(BAG, REGION, Local, 0).unwrap_err();
    assert!(err.to_string().contains("conflicting trusted releases"));
    assert!(lib.subscriptions_blocking(BAG).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn a_linked_preference_cannot_redirect_a_write_or_activate_a_tier() {
    let f = Shared::new();
    let lib = &f.library;
    lib.set_interest_blocking(SIM, REGION, Compact).unwrap();
    let root = f.site._temp.path();
    let path = root
        .join("library/earth3d-v1/apps")
        .join(SIM)
        .join(REGION)
        .join("interest.json");
    let outside = root.join("private");
    fs::write(&outside, b"private").unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    assert!(lib.set_interest_blocking(SIM, REGION, Vector).is_err());
    assert!(lib.interests_blocking(SIM).is_err());
    assert!(lib.sync_blocking(SIM, REGION, Compact, f.source()).is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"private");
    assert!(lib.subscriptions_blocking(SIM).unwrap().is_empty());
}
