use super::*;
use crate::r2::{
    R2Config,
    tests::stub_store::{SECRET, StubStore},
};

mod tests;

fn approved() -> Site {
    let mut site = Site::new();
    for name in ["buildings.pmtiles", "landmarks.pmtiles"] {
        site.policy["layers"][name]["uses"] = json!(["cache", "redistribute", "offline"]);
    }
    site
}

fn build(site: &Site, dir: &Path) -> Result<(String, String), PublishError> {
    let policy = site._temp.path().join("policy.json");
    fs::write(&policy, site.policy.to_string()).unwrap();
    stage_delivery_blocking(&site.dist, &policy, &site.key, dir)
}

fn plan(site: &Site, dir: &Path) -> Result<DeliveryPlan, PublishError> {
    let cfg = R2Config {
        endpoint: "https://example.invalid".into(),
        bucket: "private".into(),
        region: "auto".into(),
        prefix: "maps".into(),
    };
    DeliveryPlan::open_blocking(dir, &site.trust, REGION, &cfg)
}

fn revised(site: &mut Site, revision: u64) {
    let path = site.dist.join("manifest.json");
    let mut manifest: RegionManifest = json(&fs::read(&path).unwrap()).unwrap();
    let art = &mut manifest.artifacts[0];
    let mut bytes = fs::read(site.dist.join(&art.path)).unwrap();
    bytes.extend_from_slice(&revision.to_le_bytes());
    fs::write(site.dist.join(&art.path), &bytes).unwrap();
    art.sha256_hex = digest(&bytes);
    art.size_bytes = bytes.len() as u64;
    let raw = serde_json::to_vec(&manifest).unwrap();
    site.policy["manifest_sha256"] = json!(digest(&raw));
    site.policy["revision"] = json!(revision);
    fs::write(path, raw).unwrap();
}

fn install_from_store(site: &Site, store: &StubStore, expected: &str) {
    let client = store.client(SECRET);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(REGION);
    fs::create_dir(&dir).unwrap();
    for key in store.keys() {
        let path = dir.join(key.rsplit('/').next().unwrap());
        fs::write(path, client.get_object(&key).unwrap()).unwrap();
    }
    let map = install_release_blocking(
        dir.join("release.json").to_str().unwrap(),
        &site.trust,
        REGION,
        MapScope::Compact,
        &site.dir,
        None,
    )
    .unwrap();
    assert_eq!(map.id(), expected);
    let lib = library::Library::new(&root.path().join("library"), root.path());
    fs::copy(&site.trust, root.path().join(format!("{REGION}.json"))).unwrap();
    let report = lib
        .sync_blocking(
            "simulate",
            REGION,
            MapScope::Compact,
            library::Source::Publisher(root.path().to_str().unwrap()),
        )
        .unwrap();
    assert_eq!(report.release_id, expected);
    assert_eq!(
        lib.open_blocking("simulate", REGION)
            .unwrap()
            .verified()
            .id(),
        expected
    );
}
