use super::*;
use crate::{verify_dist_manifest, write_catalog_bundle};
use earth3d_core::{ArtifactKind, ArtifactRecord, NetworkStats, RegionStats, SourceProvenance};

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

const REGION: &str = "nyc-manhattan";

#[test]
fn catalog_references_respect_the_source_boundary() {
    assert!(download_url("https://example.org", "file:///some/archive").is_err());
    assert_eq!(resolve_catalog_root("data/catalog.json"), ".");
    assert_eq!(
        download_url("file:///library", "./r/archive").unwrap(),
        "file:///library/r/archive"
    );
}

fn artifact(kind: ArtifactKind, path: &str, bytes: &[u8]) -> ArtifactRecord {
    ArtifactRecord {
        kind,
        path: path.into(),
        size_bytes: bytes.len() as u64,
        sha256_hex: sha256_hex(bytes),
        ipfs_cid: None,
    }
}

struct Fixture {
    _root: tempfile::TempDir,
    store: PathBuf,
    dst: PathBuf,
    catalog: String,
}

impl Fixture {
    fn publish(mesh: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let bucket = root.path().join("bucket");
        let store = bucket.join(REGION);
        fs::create_dir_all(&store).unwrap();
        fs::write(store.join("buildings.pmtiles"), b"vectors").unwrap();
        fs::write(store.join("trees.json"), b"[1,2]").unwrap();
        let mut manifest = sample_manifest();
        if mesh {
            fs::write(store.join("landmarks.pmtiles"), b"meshes").unwrap();
            manifest.artifacts.push(artifact(
                ArtifactKind::MeshPmtiles,
                "landmarks.pmtiles",
                b"meshes",
            ));
        }
        fs::write(
            store.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        write_catalog_bundle(&bucket, &bucket, ".", "").unwrap();
        Self {
            store,
            dst: root.path().join("installed"),
            catalog: bucket
                .join("data/catalog.json")
                .to_string_lossy()
                .into_owned(),
            _root: root,
        }
    }

    fn install(&self, scope: DownloadScope) -> Result<RegionManifest, PublishError> {
        download_pack_blocking(&self.catalog, REGION, &self.dst, scope)
    }

    fn manifest(&self) -> RegionManifest {
        serde_json::from_slice(&fs::read(self.store.join("manifest.json")).unwrap()).unwrap()
    }

    fn replace_manifest(&self, m: &RegionManifest) {
        fs::write(
            self.store.join("manifest.json"),
            serde_json::to_vec(m).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn download_and_verify_pack_checks_sha256() {
    let f = Fixture::publish(false);
    download_and_verify_pack(&f.catalog, REGION, &f.dst).unwrap();
    assert!(f.dst.join("buildings.pmtiles").is_file());
    assert!(f.dst.join("trees.json").is_file());
    fs::write(f.store.join("buildings.pmtiles"), b"corrupt").unwrap();
    assert!(matches!(
        f.install(DownloadScope::Full),
        Err(PublishError::Integrity { .. })
    ));
}

#[test]
fn map_scopes_only_install_advertised_archives_and_reuse_verified_bytes() {
    let f = Fixture::publish(true);
    let mut m = f.manifest();
    m.artifacts.push(artifact(
        ArtifactKind::MlGroundTruth,
        "ml.jsonl",
        b"unserved",
    ));
    m.artifacts.push(artifact(
        ArtifactKind::Tileset3tz,
        "buildings.3tz",
        b"unserved",
    ));
    f.replace_manifest(&m);
    let vector = f.install(DownloadScope::Vector).unwrap();
    assert_eq!(vector.artifacts.len(), 1);
    assert_eq!(vector.artifacts[0].kind, ArtifactKind::Pmtiles);
    assert_eq!(fs::read_dir(&f.dst).unwrap().count(), 2);
    fs::remove_file(f.store.join("buildings.pmtiles")).unwrap();
    let compact = f.install(DownloadScope::Compact).unwrap();
    assert_eq!(compact.artifacts.len(), 2);
    assert_eq!(compact.artifacts[1].kind, ArtifactKind::MeshPmtiles);
    assert_eq!(compact.sources, m.sources);
    assert_eq!(compact.attribution, m.attribution);
    assert_eq!(compact.license, m.license);
    assert_eq!(fs::read_dir(&f.dst).unwrap().count(), 3);
    assert_eq!(verify_dist_manifest(&f.dst).unwrap(), compact);
    let regenerated = write_catalog_bundle(&f.dst, &f.store.join("catalog"), ".", "").unwrap();
    let urls = regenerated
        .entries
        .iter()
        .find(|e| e.id == REGION)
        .unwrap()
        .urls
        .as_ref()
        .unwrap();
    assert!(urls.mesh_pmtiles.is_some() && urls.pmtiles.is_some());
    assert!(urls.trees.is_none() && urls.archive_3tz.is_none() && urls.tileset_3d.is_none());
}

#[test]
fn compact_falls_back_to_vectors_if_mesh_was_built_but_not_published() {
    let f = Fixture::publish(false);
    let mut m = f.manifest();
    m.artifacts.push(artifact(
        ArtifactKind::MeshPmtiles,
        "landmarks.pmtiles",
        b"unserved",
    ));
    f.replace_manifest(&m);
    let installed = f.install(DownloadScope::Compact).unwrap();
    assert_eq!(installed.artifacts.len(), 1);
    assert_eq!(installed.artifacts[0].kind, ArtifactKind::Pmtiles);
}

#[test]
fn bad_mesh_preserves_active_revision_and_repairs_on_retry() {
    let f = Fixture::publish(true);
    let active = f.install(DownloadScope::Compact).unwrap();
    let mut m = f.manifest();
    m.artifacts[0] = artifact(ArtifactKind::Pmtiles, "buildings.pmtiles", b"new");
    m.artifacts[1] = artifact(ArtifactKind::MeshPmtiles, "landmarks.pmtiles", b"fresh");
    f.replace_manifest(&m);
    fs::write(f.store.join("buildings.pmtiles"), b"new").unwrap();
    for bad in ["short", "tiny", "too long"] {
        fs::write(f.store.join("landmarks.pmtiles"), bad).unwrap();
        assert!(matches!(
            f.install(DownloadScope::Compact),
            Err(PublishError::Integrity { .. })
        ));
        assert_eq!(verify_dist_manifest(&f.dst).unwrap(), active);
    }
    fs::write(f.store.join("landmarks.pmtiles"), b"fresh").unwrap();
    let next = f.install(DownloadScope::Compact).unwrap();
    assert_ne!(next, active);
    fs::write(f.dst.join(&next.artifacts[1].path), b"damage").unwrap();
    f.install(DownloadScope::Compact).unwrap();
    assert_eq!(verify_dist_manifest(&f.dst).unwrap(), next);
}

#[test]
fn ambiguous_missing_or_wrong_region_metadata_cannot_activate() {
    let f = Fixture::publish(true);
    let mut m = f.manifest();
    for replacement in [None, Some(m.artifacts[1].clone())] {
        let mut invalid = m.clone();
        if let Some(extra) = replacement {
            invalid.artifacts.push(extra);
        } else {
            invalid.artifacts.pop();
        }
        f.replace_manifest(&invalid);
        assert!(f.install(DownloadScope::Compact).is_err());
    }
    m.region_id = "another-region".into();
    f.replace_manifest(&m);
    assert!(f.install(DownloadScope::Vector).is_err());
    assert!(!f.dst.join("manifest.json").exists());
}

pub(super) fn sample_manifest() -> RegionManifest {
    let payload = b"vectors";
    RegionManifest {
        schema_version: 2,
        region_id: "nyc-manhattan".to_string(),
        created_utc: "2026-12-04T00:00:00Z".to_string(),
        license: "CC0".to_string(),
        attribution: "test".to_string(),
        bounds: [-74.028, 40.692, -73.908, 40.880],
        footprint: Vec::new(),
        sources: vec![SourceProvenance {
            source: "test".to_string(),
            license: "CC0".to_string(),
            reference: "local".to_string(),
            feature_count: 1,
        }],
        artifacts: vec![ArtifactRecord {
            kind: ArtifactKind::Pmtiles,
            path: "buildings.pmtiles".to_string(),
            size_bytes: payload.len() as u64,
            sha256_hex: sha256_hex(payload),
            ipfs_cid: None,
        }],
        stats: RegionStats {
            building_count: 1,
            building_part_count: 1,
            airport_clipped_count: 0,
            max_height_m: 100.0,
            pmtiles_tile_count: 1,
            tiles3d_glb_count: 10,
            network: NetworkStats::default(),
        },
        vector_layers: Vec::new(),
        build: None,
        viewer: None,
    }
}

#[test]
fn offline_catalog_tracks_the_active_scope_even_with_full_pack_files_on_disk() {
    let f = Fixture::publish(true);
    fs::create_dir_all(f.store.join("3dtiles")).unwrap();
    fs::write(f.store.join("3dtiles/tileset.json"), b"{}").unwrap();
    let mut manifest = f.manifest();
    manifest.artifacts.push(artifact(
        ArtifactKind::TilesetJson,
        "3dtiles/tileset.json",
        b"{}",
    ));
    f.replace_manifest(&manifest);

    for scope in [
        DownloadScope::Full,
        DownloadScope::Compact,
        DownloadScope::Vector,
    ] {
        f.install(scope).unwrap();
        let catalog =
            crate::write_offline_catalog_bundle_blocking(&f.dst, &f.store.join("catalog"), "")
                .unwrap();
        let (entry, facts) = catalog.built().next().unwrap();
        let urls = entry.urls.as_ref().unwrap();
        assert!(urls.pmtiles.is_some());
        assert_eq!(urls.mesh_pmtiles.is_some(), scope != DownloadScope::Vector);
        assert!(urls.tileset_3d.is_none() && urls.trees.is_none());
        assert_eq!(facts.tileset_size_bytes, 0);
        assert!(f.dst.join("trees.json").is_file());
        assert!(f.dst.join("3dtiles/tileset.json").is_file());
    }
}

#[test]
fn full_download_keeps_installed_files_when_a_later_archive_fails() {
    let f = Fixture::publish(true);
    let active = f.install(DownloadScope::Full).unwrap();
    let mut next = f.manifest();
    next.artifacts[0] = artifact(ArtifactKind::Pmtiles, "buildings.pmtiles", b"next");
    f.replace_manifest(&next);
    fs::write(f.store.join("buildings.pmtiles"), b"next").unwrap();
    fs::write(f.store.join("landmarks.pmtiles"), b"bad").unwrap();
    assert!(matches!(
        f.install(DownloadScope::Full),
        Err(PublishError::Integrity { .. })
    ));
    assert_eq!(verify_dist_manifest(&f.dst).unwrap(), active);
    assert_eq!(fs::read_dir(&f.dst).unwrap().count(), 4);
}

#[test]
fn full_download_rejects_ambiguous_and_nonlocal_names_before_activation() {
    let f = Fixture::publish(false);
    let mut next = f.manifest();
    for name in [
        "../other.pmtiles",
        "/outside",
        "a\\b",
        "manifest.json",
        "TREES.JSON",
    ] {
        next.artifacts[0].path = name.to_string();
        f.replace_manifest(&next);
        assert!(matches!(
            f.install(DownloadScope::Full),
            Err(PublishError::Integrity { .. })
        ));
    }
    next.artifacts[0].path = "buildings.pmtiles".to_string();
    next.artifacts.push(next.artifacts[0].clone());
    f.replace_manifest(&next);
    assert!(matches!(
        f.install(DownloadScope::Full),
        Err(PublishError::Integrity { .. })
    ));
    next.artifacts[1].path = "buildings.pmtiles/other".to_string();
    f.replace_manifest(&next);
    assert!(matches!(
        f.install(DownloadScope::Full),
        Err(PublishError::Integrity { .. })
    ));
    assert_eq!(fs::read_dir(&f.dst).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn full_download_rejects_a_link_in_a_nested_output_directory() {
    let f = Fixture::publish(false);
    fs::create_dir_all(&f.dst).unwrap();
    std::os::unix::fs::symlink(&f.store, f.dst.join("nested")).unwrap();
    let mut manifest = f.manifest();
    manifest.artifacts[0].path = "nested/buildings.pmtiles".into();
    f.replace_manifest(&manifest);
    assert!(matches!(
        f.install(DownloadScope::Full),
        Err(PublishError::Integrity { .. })
    ));
    assert!(!f.dst.join("manifest.json").exists());
}
