use super::*;
use MapScope::Vector;
use chunks::BYTES;

mod automatic;
mod sharing;
mod tests;

const LENGTH: u64 = BYTES * 2 + 71;

impl Shared {
    fn indexed() -> Self {
        let mut f = Self::new();
        let mut bytes = fs::read(f.site.dist.join("buildings.pmtiles")).unwrap();
        bytes.resize(LENGTH as usize, 42);
        f.publish_indexed(&bytes, 2);
        f
    }

    fn publish_indexed(&mut self, bytes: &[u8], revision: u64) {
        let path = self.site.dist.join("manifest.json");
        let mut manifest: RegionManifest = json(&fs::read(&path).unwrap()).unwrap();
        let vector = manifest
            .artifacts
            .iter_mut()
            .find(|a| a.kind == ArtifactKind::Pmtiles)
            .unwrap();
        fs::write(self.site.dist.join(&vector.path), bytes).unwrap();
        vector.sha256_hex = digest(bytes);
        vector.size_bytes = bytes.len() as u64;
        let raw = serde_json::to_vec(&manifest).unwrap();
        fs::write(path, &raw).unwrap();
        self.site.policy["manifest_sha256"] = json!(digest(&raw));
        self.site.policy["revision"] = json!(revision);
        let policy = self.site._temp.path().join("policy.json");
        fs::write(&policy, self.site.policy.to_string()).unwrap();
        sign_resumable_release_blocking(&self.site.dist, &policy, &self.site.key).unwrap();
    }

    fn stored(&self) -> PathBuf {
        let manifest: RegionManifest =
            json(&fs::read(self.site.dist.join("manifest.json")).unwrap()).unwrap();
        let sha = selection::selected(&manifest, ArtifactKind::Pmtiles)
            .unwrap()
            .sha256_hex;
        self.site
            ._temp
            .path()
            .join("library/earth3d-v1/objects")
            .join(format!("{sha}.pmtiles"))
    }

    fn part(&self) -> PathBuf {
        self.stored().with_extension("pmtiles.part")
    }

    fn step(&self, budget: u64) -> crate::library::Progress {
        self.library
            .sync_limited_blocking(SIM, REGION, Vector, self.source(), budget)
            .unwrap()
    }
}
