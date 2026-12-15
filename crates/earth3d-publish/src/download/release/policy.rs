//! Explicit grants apply to the exact reviewed build, including all upstream inputs.

use std::collections::{BTreeMap, BTreeSet};

use earth3d_core::{ArtifactKind, ArtifactRecord, RegionManifest};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use super::{PublishError, digest, reject};

/// A grant for one use does not imply any of the others.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Usage {
    /// Draw directly from a remote service.
    Stream,
    /// Maintain a disposable cache.
    Cache,
    /// Keep a local copy for offline rendering.
    Offline,
    /// Distribute the original bytes to another user.
    Redistribute,
    /// Serve original bytes to peers, also requiring redistribution.
    PeerShare,
    /// Build derived resources.
    Derive,
    /// Use in a machine learning pipeline.
    MlUse,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    origin: Origin,
    #[serde(default)]
    uses: BTreeSet<Usage>,
    share_alike: bool,
}

// External references and whole-scene photomesh are outside the signed map format.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Origin {
    Generated,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    pub region_id: String,
    pub revision: u64,
    manifest_sha256: String,
    valid_from: String,
    expires: String,
    layers: BTreeMap<String, Grant>,
}

fn timestamp(s: &str) -> Result<OffsetDateTime, PublishError> {
    OffsetDateTime::parse(s, &Rfc3339)
        .map_err(|e| reject(format!("invalid release timestamp {s}: {e}")))
}

impl Policy {
    pub(super) fn check(&self, manifest: &RegionManifest, raw: &str) -> Result<(), PublishError> {
        if self.manifest_sha256 != digest(raw.as_bytes()) || self.region_id != manifest.region_id {
            return Err(reject("policy does not match the reviewed region manifest"));
        }
        if self.revision == 0 || self.region_id.trim().is_empty() || manifest.schema_version != 2 {
            return Err(reject(
                "invalid region, revision or unsupported manifest schema",
            ));
        }
        if timestamp(&self.valid_from)? >= timestamp(&self.expires)? {
            return Err(reject("empty release validity window"));
        }
        if manifest.license.trim().is_empty()
            || manifest.attribution.trim().is_empty()
            || manifest.sources.is_empty()
            || manifest
                .sources
                .iter()
                .any(|s| s.source.trim().is_empty() || s.license.trim().is_empty())
        {
            return Err(reject("source licenses and attribution are required"));
        }
        let mut granted = BTreeMap::new();
        for art in &manifest.artifacts {
            if self.layers.contains_key(&art.path) && granted.insert(&art.path, art).is_some() {
                return Err(reject(format!("ambiguous map layer {}", art.path)));
            }
        }
        for name in self.layers.keys() {
            let Some(art) = granted.get(name) else {
                return Err(reject(format!("no artifact for grant {name}")));
            };
            if art.kind == ArtifactKind::Landmark {
                super::landmarks::validate_record(art)?;
                continue;
            }
            if art.kind == ArtifactKind::IgbpPmtiles
                && (self.region_id != "base-earth" || !self.share_alike(art))
            {
                return Err(reject("bundled IGBP requires a share-alike grant"));
            }
            if !matches!(
                art.kind,
                ArtifactKind::Pmtiles
                    | ArtifactKind::MeshPmtiles
                    | ArtifactKind::TerrainPmtiles
                    | ArtifactKind::ImageryPmtiles
                    | ArtifactKind::CoverPmtiles
                    | ArtifactKind::IgbpPmtiles
            ) || !name.ends_with(".pmtiles")
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                return Err(reject(format!("unsupported or ambiguous map layer {name}")));
            }
        }
        Ok(())
    }

    pub(super) fn check_time(&self, now: OffsetDateTime, pinned: bool) -> Result<(), PublishError> {
        if now < timestamp(&self.valid_from)? || (!pinned && now >= timestamp(&self.expires)?) {
            return Err(reject("release is not yet valid or has expired"));
        }
        Ok(())
    }

    pub(super) fn allows(&self, art: &ArtifactRecord, usage: Usage) -> bool {
        self.layers.get(&art.path).is_some_and(|g| {
            g.uses.contains(&usage)
                && (usage != Usage::PeerShare || g.uses.contains(&Usage::Redistribute))
        })
    }

    pub(super) fn share_alike(&self, art: &ArtifactRecord) -> bool {
        self.layers.get(&art.path).is_some_and(|g| g.share_alike)
    }
}
