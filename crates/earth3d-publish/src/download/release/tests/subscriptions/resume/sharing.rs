use super::*;
use ArtifactKind::Pmtiles;

#[cfg(feature = "lan")]
mod lan;
mod tests;

fn authorized(indexed: bool) -> Shared {
    let mut f = if indexed {
        Shared::indexed()
    } else {
        Shared::new()
    };
    f.site.policy["layers"]["buildings.pmtiles"]["uses"] =
        json!(["offline", "redistribute", "peer_share"]);
    if indexed {
        f.publish_indexed(&fs::read(f.site.dist.join("buildings.pmtiles")).unwrap(), 2);
    } else {
        f.site.sign().unwrap();
    }
    f
}

fn install(f: &Shared) -> (String, String) {
    let plan = f
        .library
        .sync_blocking(SIM, REGION, Vector, f.source())
        .unwrap();
    let sha = hash_file_sha256(&f.stored()).unwrap().1;
    (plan.release_id, sha)
}
