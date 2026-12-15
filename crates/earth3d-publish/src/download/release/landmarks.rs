//! Only authored, self-contained visual geometry may enter the offline map store.
//! Signed publisher paths group the parts. Local object names are never URI bases.

use super::{
    ArtifactKind, ArtifactRecord, Policy, PublishError, RegionManifest, Usage, archive, digest,
    hash_file_sha256, json, read_blocking, reject, staging,
};
use earth3d_core::SourceProvenance;
use std::{collections::BTreeMap, path::Path};

mod profile;
pub(super) use profile::check_blocking;

const PARTS: [&str; 3] = ["tileset.json", "coarse.glb", "fine.glb"];

pub(super) fn parts(path: &str) -> Option<(&str, &str)> {
    let (id, file) = path.strip_prefix("landmarks/")?.split_once('/')?;
    (id.len() <= 80
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
        && PARTS.contains(&file))
    .then_some((id, file))
}

pub(super) fn validate_record(art: &ArtifactRecord) -> Result<(), PublishError> {
    let max = if art.path.ends_with(".json") {
        65536
    } else {
        32 << 20
    };
    if parts(&art.path).is_none()
        || art.size_bytes == 0
        || art.size_bytes > max
        || art.sha256_hex.len() != 64
        || !art
            .sha256_hex
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(reject(format!("invalid landmark artifact {}", art.path)));
    }
    Ok(())
}

pub(super) fn local(art: &ArtifactRecord) -> ArtifactRecord {
    let ext = if art.path.ends_with(".json") {
        "tileset.json"
    } else {
        "glb"
    };
    ArtifactRecord {
        path: format!("{}.{ext}", art.sha256_hex),
        ..art.clone()
    }
}

pub(super) fn selected(
    manifest: &RegionManifest,
    policy: &Policy,
    fine: bool,
) -> Result<Vec<ArtifactRecord>, PublishError> {
    let mut groups = BTreeMap::new();
    let mut sizes = BTreeMap::new();
    for a in &manifest.artifacts {
        if a.kind != ArtifactKind::Landmark || !policy.allows(a, Usage::Offline) {
            continue;
        }
        validate_record(a)?;
        let (id, name) = parts(&a.path).ok_or_else(|| reject("invalid landmark path"))?;
        if sizes
            .insert(&a.sha256_hex, a.size_bytes)
            .is_some_and(|s| s != a.size_bytes)
        {
            return Err(reject("inconsistent size for shared landmark object"));
        }
        groups
            .entry(id)
            .or_insert_with(BTreeMap::new)
            .insert(name, a);
    }
    let mut out = Vec::new();
    let sources: std::collections::BTreeSet<_> = manifest
        .sources
        .iter()
        .filter(|s| !s.reference.trim().is_empty())
        .map(|s| s.source.as_str())
        .collect();
    for (id, files) in groups {
        let source = format!("landmarks/{id}");
        if !sources.contains(source.as_str()) {
            return Err(reject(format!("missing landmark provenance for {id}")));
        }
        for name in ["tileset.json", "coarse.glb"] {
            let art = files
                .get(name)
                .ok_or_else(|| reject(format!("missing offline grant for {source}/{name}")))?;
            out.push((*art).clone());
        }
        if fine && let Some(art) = files.get("fine.glb") {
            out.push((*art).clone());
        }
    }
    Ok(out)
}

/// Register a generated instanced tileset under `landmarks/<id>` before policy review.
/// Returns the SHA-256 of the updated region manifest. This grants no permissions.
///
/// # Errors
///
/// Rejects invalid paths, missing credits, invalid containers, repeated IDs and I/O failures.
pub fn register_landmark_blocking(
    dist: &Path,
    id: &str,
    license: &str,
    reference: &str,
    credit: &str,
) -> Result<String, PublishError> {
    let source = format!("landmarks/{id}");
    if parts(&format!("{source}/tileset.json")).is_none()
        || [license, reference, credit]
            .iter()
            .any(|s| s.trim().is_empty())
    {
        return Err(reject(
            "expected a lowercase landmark slug, license, reference and credit",
        ));
    }
    let raw = read_blocking(&dist.join("manifest.json"))?;
    if json::<serde_json::Value>(&raw)?
        .get("earth3d_release")
        .is_some()
    {
        return Err(reject(
            "cannot register a landmark in an installed selection",
        ));
    }
    let mut manifest: RegionManifest = json(&raw)?;
    if manifest.schema_version != 2
        || manifest.sources.iter().any(|s| s.source == source)
        || manifest
            .artifacts
            .iter()
            .any(|a| a.path.starts_with(&format!("{source}/")))
    {
        return Err(reject(format!(
            "expected a new landmark in a schema-v2 region: {id}"
        )));
    }
    register_parts_blocking(dist, &source, &mut manifest.artifacts)?;
    manifest.sources.push(SourceProvenance {
        source,
        license: license.into(),
        reference: reference.into(),
        feature_count: 1,
    });
    manifest
        .attribution
        .push_str(&format!(" · {credit} ({license})"));
    let bytes =
        serde_json::to_vec_pretty(&manifest).map_err(|e| PublishError::Json(e.to_string()))?;
    let sha = digest(&bytes);
    staging::write_record_blocking(
        dist,
        "manifest.json.sha256",
        format!("{sha}  manifest.json\n").as_bytes(),
    )?;
    staging::write_record_blocking(dist, "manifest.json", &bytes)?;
    Ok(sha)
}

fn register_parts_blocking(
    dist: &Path,
    source: &str,
    artifacts: &mut Vec<ArtifactRecord>,
) -> Result<(), PublishError> {
    let mut records = Vec::new();
    for file in PARTS {
        let path = format!("{source}/{file}");
        staging::validate_destination_blocking(dist, &path)?;
        let (size_bytes, sha256_hex) = hash_file_sha256(&dist.join(&path))?;
        let art = ArtifactRecord {
            kind: ArtifactKind::Landmark,
            path,
            size_bytes,
            sha256_hex,
            ipfs_cid: None,
        };
        validate_record(&art)?;
        archive::check_blocking(dist, &art)?;
        records.push((file, art));
    }
    for (file, art) in records {
        let sidecar = format!("{}  {file}\n", art.sha256_hex);
        staging::write_record_blocking(
            &dist.join(source),
            &format!("{file}.sha256"),
            sidecar.as_bytes(),
        )?;
        artifacts.push(art);
    }
    Ok(())
}
