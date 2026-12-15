use super::*;
use crate::download::{DownloadScope, download_pack_blocking};
use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use serde_json::{Value, json};
use std::path::PathBuf;

const REGION: &str = "nyc-manhattan";

fn archive(dir: &Path, kind: ArtifactKind, name: &str) -> ArtifactRecord {
    use pmtiles::{Compression, PmTilesWriter, TileCoord, TileType};
    use std::io::Write;
    let (tile_type, format, compression) = match kind {
        ArtifactKind::Pmtiles => (TileType::Mvt, "pbf", Compression::Gzip),
        ArtifactKind::IgbpPmtiles | ArtifactKind::CoverPmtiles | ArtifactKind::TerrainPmtiles => {
            (TileType::Png, "png", Compression::None)
        }
        ArtifactKind::ImageryPmtiles => (TileType::Jpeg, "jpg", Compression::None),
        _ => (TileType::Unknown, "mlt", Compression::Gzip),
    };
    let mut metadata = json!({"format":format});
    if kind == ArtifactKind::TerrainPmtiles {
        metadata["earth3d"] = json!({"encoding":"terrarium"});
    }
    if kind == ArtifactKind::CoverPmtiles {
        metadata["earth3d"] = json!({"encoding":earth3d_core::ground::COVER_ENCODING});
    }
    if kind == ArtifactKind::IgbpPmtiles {
        metadata["earth3d"] = json!({"encoding":earth3d_core::ground::igbp::ENCODING});
    }
    if kind == ArtifactKind::MeshPmtiles {
        metadata["vector_layers"] = json!([
            {"id":"street_lights","minzoom":0,"maxzoom":1},
            {"id":"outside","minzoom":1,"maxzoom":2},
            {"id":"missing_bounds"}
        ]);
    }
    let path = dir.join(name);
    let z = if kind == ArtifactKind::CoverPmtiles {
        earth3d_core::ground::COVER_ZOOM
    } else if kind == ArtifactKind::IgbpPmtiles {
        earth3d_core::ground::igbp::ZOOM
    } else {
        0
    };
    let mut writer = PmTilesWriter::new(tile_type)
        .min_zoom(z)
        .max_zoom(z)
        .internal_compression(Compression::Gzip)
        .tile_compression(compression)
        .metadata(&metadata.to_string())
        .create(fs::File::create(&path).unwrap())
        .unwrap();
    let mut data = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    data.write_all(b"tile").unwrap();
    writer
        .add_raw_tile(TileCoord::new(z, 0, 0).unwrap(), &data.finish().unwrap())
        .unwrap();
    writer.finalize().unwrap();
    let (size_bytes, sha256_hex) = hash_file_sha256(&path).unwrap();
    ArtifactRecord {
        kind,
        path: name.to_owned(),
        size_bytes,
        sha256_hex,
        ipfs_cid: None,
    }
}

struct Site {
    _temp: tempfile::TempDir,
    dist: PathBuf,
    dir: PathBuf,
    trust: PathBuf,
    key: PathBuf,
    policy: Value,
}

impl Site {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let dist = temp.path().join("site");
        let dir = temp.path().join("installed");
        let trust = temp.path().join("trust.json");
        let key = temp.path().join("key.der");
        fs::create_dir(&dist).unwrap();
        let mut manifest = super::super::tests::sample_manifest();
        manifest.artifacts = vec![
            archive(&dist, ArtifactKind::Pmtiles, "buildings.pmtiles"),
            archive(&dist, ArtifactKind::MeshPmtiles, "landmarks.pmtiles"),
        ];
        let raw = serde_json::to_vec_pretty(&manifest).unwrap();
        fs::write(dist.join("manifest.json"), &raw).unwrap();
        let policy = json!({
            "region_id": REGION, "revision": 1, "manifest_sha256": digest(&raw),
            "valid_from":"2000-01-01T00:00:00Z", "expires":"9999-01-01T00:00:00Z",
            "layers":{
                "buildings.pmtiles":{"origin":"generated", "uses":["offline","peer_share"],"share_alike":true},
                "landmarks.pmtiles":{"origin":"generated", "uses":["offline"],"share_alike":false}
            }
        });
        let site = Self {
            _temp: temp,
            dist,
            dir,
            trust,
            key,
            policy,
        };
        site.rotate();
        site
    }

    fn rotate(&self) {
        let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        fs::write(&self.key, key.as_ref()).unwrap();
    }

    fn sign(&self) -> Result<(String, String), PublishError> {
        let path = self._temp.path().join("policy.json");
        fs::write(&path, self.policy.to_string()).unwrap();
        sign_release_blocking(&self.dist, &path, &self.key)
    }

    fn trust(&self, keys: &[&str], min_revision: u64) {
        let policy = json!({ "region_id": REGION, "keys":keys, "min_revision":min_revision });
        fs::write(&self.trust, policy.to_string()).unwrap();
    }

    fn install(&self, scope: MapScope, pin: Option<&str>) -> Result<VerifiedMap, PublishError> {
        install_release_blocking(
            self.dist.join("release.json").to_str().unwrap(),
            &self.trust,
            REGION,
            scope,
            &self.dir,
            pin,
        )
    }

    fn verify(&self) -> Result<VerifiedMap, PublishError> {
        verify_installation_blocking(&self.dir, &self.trust, REGION)
    }
}

#[test]
fn signed_midtown_camera_height_survives_cross_application_installation() {
    use earth3d_core::viewer::{CameraPreset, ViewerHints};

    let mut site = Site::new();
    let path = site.dist.join("manifest.json");
    let mut manifest: RegionManifest = json(&fs::read(&path).unwrap()).unwrap();
    // The active manifest must be reproducible by consumers with correctly
    // rounded JSON parsing, even for heights between adjacent decimal values.
    let height = 31.255_799_293_518_066_f64;
    manifest.viewer = Some(ViewerHints {
        origin: [-73.9875, 40.755],
        terrain_bounds: manifest.bounds,
        imagery: vec![],
        presets: vec![CameraPreset {
            id: "overview".into(),
            label: "Overview".into(),
            target: [-73.9875, 40.755, height],
            camera: [-73.99, 40.75, 300.0],
        }],
        city_model: vec![],
    });
    let raw = serde_json::to_vec(&manifest).unwrap();
    fs::write(&path, &raw).unwrap();
    site.policy["manifest_sha256"] = json!(digest(&raw));
    let (_, key) = site.sign().unwrap();
    site.trust(&[&key], 1);
    site.install(MapScope::Compact, None).unwrap();
    let verified = site.verify().unwrap();
    let viewer = verified.manifest().viewer.as_ref().unwrap();
    assert_eq!(viewer.presets[0].target[2].to_bits(), height.to_bits());
}

#[test]
fn signed_map_is_self_contained_and_retains_grants_after_offline_export() {
    let f = Site::new();
    let (id, key) = f.sign().unwrap();
    f.trust(&[&key], 1);
    let map = f.install(MapScope::Vector, None).unwrap();
    assert!(!map.allows(ArtifactKind::MeshPmtiles, Usage::Offline));
    fs::remove_file(f.dist.join("buildings.pmtiles")).unwrap();
    f.install(MapScope::Compact, None).unwrap();
    fs::remove_dir_all(&f.dist).unwrap();
    let verified = f.verify().unwrap();
    assert_eq!(verified.id(), id);
    assert!(verified.allows(ArtifactKind::MeshPmtiles, Usage::Offline));
    assert!(!verified.allows(ArtifactKind::Pmtiles, Usage::PeerShare));
    assert!(!verified.allows(ArtifactKind::Pmtiles, Usage::MlUse));
    assert_eq!(verified.share_alike(ArtifactKind::Pmtiles), Some(true));
    assert_eq!(verified.share_alike(ArtifactKind::MeshPmtiles), Some(false));
    assert_eq!(
        crate::verify_dist_manifest(&f.dir).unwrap(),
        *verified.manifest()
    );
    let out = f._temp.path().join("export");
    let catalog = crate::write_offline_catalog_bundle_blocking(&f.dir, &out, "").unwrap();
    assert!(
        catalog
            .built()
            .next()
            .unwrap()
            .0
            .urls
            .as_ref()
            .unwrap()
            .mesh_pmtiles
            .is_some()
    );
    assert!(matches!(
        download_pack_blocking("absent", REGION, &f.dir, DownloadScope::Full),
        Err(PublishError::Release(_))
    ));
}

#[test]
fn untrusted_or_modified_envelope_cannot_activate() {
    let f = Site::new();
    let (_, public) = f.sign().unwrap();
    f.trust(&[&"00".repeat(32)], 1);
    assert!(f.install(MapScope::Vector, None).is_err());
    f.trust(&[&public], 2);
    assert!(f.install(MapScope::Vector, None).is_err());
    f.trust(&[&public], 1);
    let path = f.dist.join("release.json");
    let altered = fs::read_to_string(&path)
        .unwrap()
        .replace("offline", "redistribute");
    fs::write(&path, altered).unwrap();
    assert!(f.install(MapScope::Vector, None).is_err());
    assert!(!f.dir.exists());
}

#[test]
fn missing_or_incompatible_layer_grants_deny_use_before_fetching_any_archive() {
    let mut f = Site::new();
    f.policy["layers"]["landmarks.pmtiles"]["uses"] = json!(["cache", "stream"]);
    let (_, public) = f.sign().unwrap();
    f.trust(&[&public], 1);
    assert!(f.install(MapScope::Compact, None).is_err());
    assert!(!f.dir.exists());
    f.install(MapScope::Vector, None).unwrap();
    f.policy["layers"]["buildings.pmtiles"]["origin"] = json!("external_photomesh");
    assert!(f.sign().is_err());
    f.policy["layers"] = json!({});
    assert!(f.sign().is_err());
}

#[test]
fn policy_cannot_be_reused_for_another_build_or_corrupt_archives() {
    let f = Site::new();
    fs::write(f.dist.join("landmarks.pmtiles"), b"broken").unwrap();
    assert!(f.sign().is_err());
    archive(&f.dist, ArtifactKind::MeshPmtiles, "landmarks.pmtiles");
    let manifest = f.dist.join("manifest.json");
    let changed = fs::read_to_string(&manifest)
        .unwrap()
        .replace("CC0", "unknown");
    fs::write(manifest, changed).unwrap();
    assert!(f.sign().is_err());
    assert!(!f.dist.join("release.json").exists());
}

#[test]
fn key_rotation_does_not_reset_revision_and_revocation_applies_offline() {
    let mut f = Site::new();
    let (id, first) = f.sign().unwrap();
    let old = fs::read(f.dist.join("release.json")).unwrap();
    f.trust(&[&first], 1);
    f.install(MapScope::Vector, None).unwrap();
    f.rotate();
    f.policy["revision"] = json!(2);
    let (_, second) = f.sign().unwrap();
    f.trust(&[&second], 1);
    assert!(f.verify().is_err());
    f.install(MapScope::Compact, None).unwrap();
    f.trust(&[&first, &second], 1);
    f.policy["expires"] = json!("9998-01-01T00:00:00Z");
    f.sign().unwrap();
    assert!(f.install(MapScope::Vector, None).is_err());
    fs::write(f.dist.join("release.json"), old).unwrap();
    assert!(f.install(MapScope::Vector, Some(&id)).is_err());
    assert_eq!(f.verify().unwrap().revision(), 2);
}

#[test]
fn historical_pin_must_match_and_cannot_bypass_revocation() {
    let mut f = Site::new();
    f.policy["expires"] = json!("2001-01-01T00:00:00Z");
    let (id, key) = f.sign().unwrap();
    f.trust(&[&key], 1);
    assert!(f.install(MapScope::Compact, None).is_err());
    assert!(f.install(MapScope::Compact, Some("wrong")).is_err());
    f.install(MapScope::Compact, Some(&id)).unwrap();
    assert_eq!(f.verify().unwrap().id(), id);
    f.trust(&[], 1);
    assert!(f.install(MapScope::Compact, Some(&id)).is_err());
    assert!(f.verify().is_err());
}

#[test]
fn corrupted_download_or_overlapping_writer_preserves_slot_and_tampering_is_detected() {
    let f = Site::new();
    let (_, key) = f.sign().unwrap();
    f.trust(&[&key], 1);
    let initial = f.install(MapScope::Vector, None).unwrap();
    let lock = fs::File::open(f.dir.join(LOCK)).unwrap();
    lock.try_lock().unwrap();
    assert!(f.install(MapScope::Compact, None).is_err());
    drop(lock);
    fs::write(f.dist.join("landmarks.pmtiles"), b"broken").unwrap();
    assert!(f.install(MapScope::Compact, None).is_err());
    assert_eq!(f.verify().unwrap().manifest(), initial.manifest());
    let manifest = f.dir.join("manifest.json");
    let raw = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, raw.replacen("CC0", "other", 1)).unwrap();
    assert!(f.verify().is_err());
    fs::write(&manifest, raw).unwrap();
    let local = &initial.manifest().artifacts[0].path;
    fs::write(f.dir.join(local), b"damaged").unwrap();
    assert!(f.verify().is_err());
}

#[test]
fn mismatched_archive_type_is_refused_even_when_the_hash_matches() {
    let mut f = Site::new();
    let path = f.dist.join("manifest.json");
    let mut manifest: RegionManifest = json(&fs::read(&path).unwrap()).unwrap();
    manifest.artifacts[1] = archive(&f.dist, ArtifactKind::Pmtiles, "landmarks.pmtiles");
    manifest.artifacts[1].kind = ArtifactKind::MeshPmtiles;
    let raw = serde_json::to_vec(&manifest).unwrap();
    fs::write(&path, &raw).unwrap();
    f.policy["manifest_sha256"] = json!(digest(&raw));
    let err = f.sign().unwrap_err();
    assert!(err.to_string().contains("unsupported PMTiles profile"));
}

#[test]
fn trusted_export_refuses_unsigned_neighbours_and_revocation_before_replacing_catalog() {
    let mut f = Site::new();
    let root = f._temp.path().join("site-out");
    let data = root.join("data");
    let keys = f._temp.path().join("keys");
    fs::create_dir(&keys).unwrap();
    f.trust = keys.join(format!("{REGION}.json"));
    f.dir = data.join(REGION);
    let (_, key) = f.sign().unwrap();
    f.trust(&[&key], 1);
    f.install(MapScope::Compact, None).unwrap();
    let export =
        || crate::catalog::write_verified_catalog_bundle_blocking(&data, &root, "data", &keys);
    let catalog = export().unwrap();
    assert_eq!(catalog.built().count(), 1);
    let catalog_path = data.join("catalog.json");
    let before = fs::read(&catalog_path).unwrap();
    let unsigned = data.join("other");
    fs::create_dir(&unsigned).unwrap();
    fs::copy(f.dist.join("manifest.json"), unsigned.join("manifest.json")).unwrap();
    assert!(export().is_err());
    fs::remove_dir_all(unsigned).unwrap();
    f.trust(&[], 1);
    assert!(export().is_err());
    assert_eq!(before, fs::read(&catalog_path).unwrap());
}

mod subscriptions;

#[test]
fn archive_payload_cannot_escape_the_verified_file() {
    let dir = tempfile::tempdir().unwrap();
    let art = archive(dir.path(), ArtifactKind::Pmtiles, "buildings.pmtiles");
    let path = dir.path().join(&art.path);
    let mut raw = fs::read(&path).unwrap();
    for (start, length) in [(0_u64, 1_u64), (art.size_bytes, 1), (127, u64::MAX)] {
        raw[56..64].copy_from_slice(&start.to_le_bytes());
        raw[64..72].copy_from_slice(&length.to_le_bytes());
        fs::write(&path, &raw).unwrap();
        assert!(archive::check_blocking(dir.path(), &art).is_err());
    }
}

#[test]
fn bundled_map_pins_the_verified_installation_and_rechecks_keys_on_reopen() {
    let f = Site::new();
    let (_, key) = f.sign().unwrap();
    f.trust(&[&key], 1);
    let installed = f.install(MapScope::Vector, None).unwrap();
    fs::remove_dir_all(&f.dist).unwrap();
    let open = || library::OpenMap::bundled_blocking(&f.dir, &f.trust, REGION);
    let pinned = open().unwrap();
    let path = f.dir.join(&installed.manifest().artifacts[0].path);
    fs::rename(&path, f.dir.join("previous.pmtiles")).unwrap();
    fs::write(&path, b"broken").unwrap();
    assert!(open().is_err());
    let mut bytes = [0; 8];
    pinned
        .read_range_blocking(ArtifactKind::Pmtiles, 0, &mut bytes)
        .unwrap();
    assert_eq!(&bytes, b"PMTiles\x03");
    let payload = pinned.tile_payload(ArtifactKind::Pmtiles).unwrap();
    assert!(payload.start >= 127 && !payload.is_empty());
    let mut magic = [0; 2];
    pinned
        .read_range_blocking(ArtifactKind::Pmtiles, payload.start, &mut magic)
        .unwrap();
    assert_eq!(magic, [0x1f, 0x8b]);
    fs::remove_file(&path).unwrap();
    fs::rename(f.dir.join("previous.pmtiles"), path).unwrap();
    assert!(open().is_ok());
    f.trust(&[&key], 2);
    assert!(open().is_err());
}

#[test]
fn bundled_surface_requires_a_separate_grant_and_an_authentic_mask() {
    let mut site = Site::new();
    let mut manifest = super::super::tests::sample_manifest();
    manifest.region_id = "base-earth".into();
    manifest.artifacts = vec![
        archive(&site.dist, ArtifactKind::TerrainPmtiles, "terrain.pmtiles"),
        archive(&site.dist, ArtifactKind::ImageryPmtiles, "imagery.pmtiles"),
        archive(&site.dist, ArtifactKind::CoverPmtiles, "cover.pmtiles"),
    ];
    let raw = serde_json::to_vec(&manifest).unwrap();
    fs::write(site.dist.join("manifest.json"), &raw).unwrap();
    site.policy["manifest_sha256"] = json!(digest(&raw));
    site.policy["region_id"] = json!("base-earth");
    let grant = json!({"origin":"generated","uses":["offline"],"share_alike":false});
    site.policy["layers"] = json!({"terrain.pmtiles":grant,"imagery.pmtiles":grant});
    assert!(site.sign().is_err());
    site.policy["layers"]["cover.pmtiles"] = grant.clone();
    site.sign().unwrap();
    manifest.artifacts.push(archive(
        &site.dist,
        ArtifactKind::IgbpPmtiles,
        "igbp.pmtiles",
    ));
    let raw = serde_json::to_vec(&manifest).unwrap();
    fs::write(site.dist.join("manifest.json"), &raw).unwrap();
    site.policy["manifest_sha256"] = json!(digest(&raw));
    assert!(site.sign().is_err());
    site.policy["layers"]["igbp.pmtiles"] = grant;
    assert!(site.sign().is_err());
    site.policy["layers"]["igbp.pmtiles"]["share_alike"] = json!(true);
    let (_, key) = site.sign().unwrap();
    fs::write(
        &site.trust,
        json!({"region_id":"base-earth","keys":[key],"min_revision":1}).to_string(),
    )
    .unwrap();
    let installed = install_release_blocking(
        site.dist.join("release.json").to_str().unwrap(),
        &site.trust,
        "base-earth",
        MapScope::Ground,
        &site.dir,
        None,
    )
    .unwrap();
    assert_eq!(installed.manifest().artifacts.len(), 4);
    assert_eq!(installed.share_alike(ArtifactKind::IgbpPmtiles), Some(true));
    assert!(!installed.allows(ArtifactKind::IgbpPmtiles, Usage::PeerShare));
    assert!(!installed.allows(ArtifactKind::CoverPmtiles, Usage::PeerShare));
    let open = || library::OpenMap::bundled_blocking(&site.dir, &site.trust, "base-earth");
    assert!(
        open()
            .unwrap()
            .profile(ArtifactKind::CoverPmtiles)
            .is_some()
    );
    let mask = installed
        .manifest()
        .artifacts
        .iter()
        .find(|a| a.kind == ArtifactKind::CoverPmtiles)
        .unwrap();
    fs::write(site.dir.join(&mask.path), b"invalid").unwrap();
    assert!(open().is_err());
}

#[test]
fn png_archives_cannot_change_surface_roles() {
    let site = Site::new();
    let mut art = archive(&site.dist, ArtifactKind::CoverPmtiles, "mask.pmtiles");
    archive::check_blocking(&site.dist, &art).unwrap();
    art.kind = ArtifactKind::TerrainPmtiles;
    assert!(archive::check_blocking(&site.dist, &art).is_err());
    let mut dem = archive(&site.dist, ArtifactKind::TerrainPmtiles, "dem.pmtiles");
    dem.kind = ArtifactKind::CoverPmtiles;
    assert!(archive::check_blocking(&site.dist, &dem).is_err());
}
mod delivery;
