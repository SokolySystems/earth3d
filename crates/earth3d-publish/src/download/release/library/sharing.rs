//! Transport-independent read permission for one explicitly approved local archive.
//! Only signed chunks leave the reader, even if a pinned file changes in place.

use earth3d_core::ArtifactKind;
use std::sync::Arc;
use time::OffsetDateTime;

use super::super::{Usage, VerifiedMap, chunks::BYTES, digest};
use super::{Library, OpenMap, PublishError, installation, reject};

/// In-memory consent for a single local session. Never serialized or created by
/// installation. The host owns peer authentication, scheduling and cancellation.
pub struct LocalShare<'a> {
    library: &'a Library,
    app: String,
    active: Option<Arc<OpenMap>>,
    kind: ArtifactKind,
    pub(super) sha256: String,
    pub(super) size: u64,
    remaining: u64,
}

fn authorize(map: &VerifiedMap, kind: ArtifactKind) -> Result<(), PublishError> {
    map.policy.check_time(OffsetDateTime::now_utc(), false)?;
    if kind == ArtifactKind::Landmark || !map.allows(kind, Usage::PeerShare) {
        return Err(reject("archive not approved for redistribution to peers"));
    }
    Ok(())
}

/// One installed archive eligible for a separate local sharing decision.
#[derive(Clone, Debug)]
pub struct ShareLayer {
    /// Signed archive type. Sharing this layer cannot expose other layers.
    pub kind: ArtifactKind,
    /// Maximum unique archive payload.
    pub bytes: u64,
}

/// Current signed selection for a sharing prompt. Grants no permission to serve.
#[derive(Debug)]
pub struct ShareOptions {
    /// Bind any subsequent consent to this exact payload.
    pub release_id: String,
    /// Human-readable regional revision.
    pub revision: u64,
    /// Eligible PMTiles archives only. Empty when all selected layers are local only.
    pub layers: Vec<ShareLayer>,
}

fn eligible(
    map: &VerifiedMap,
    kind: ArtifactKind,
) -> Result<&earth3d_core::ArtifactRecord, PublishError> {
    authorize(map, kind)?;
    let art = map
        .original
        .iter()
        .find(|a| a.kind == kind)
        .ok_or_else(|| reject("missing archive"))?;
    if art.size_bytes > BYTES && !map.chunks.contains_key(&art.sha256_hex) {
        return Err(reject("large shared archives require signed chunk hashes"));
    }
    Ok(art)
}

impl Library {
    /// Inspect just the saved receipt for a single region. Neither pins files
    /// nor enables sharing. A subsequent approval must reverify the active map.
    ///
    /// # Errors
    ///
    /// Rejects invalid, missing, untrusted or expired selections.
    pub fn share_options_blocking(
        &self,
        app: &str,
        region: &str,
    ) -> Result<ShareOptions, PublishError> {
        let dir = self.slot_blocking(app, region)?;
        let map = installation::read_selection_blocking(&dir, &self.keys(region), region)?;
        map.policy.check_time(OffsetDateTime::now_utc(), false)?;
        let layers = map
            .original
            .iter()
            .filter(|art| art.kind != ArtifactKind::Landmark && eligible(&map, art.kind).is_ok())
            .map(|art| ShareLayer {
                kind: art.kind,
                bytes: art.size_bytes,
            })
            .collect();
        Ok(ShareOptions {
            release_id: map.id().to_owned(),
            revision: map.revision(),
            layers,
        })
    }

    /// Call only after affirmative local sharing consent for the exact displayed
    /// release, application, region, archive and byte cap. Opens no sockets.
    /// Drop or revoke when consent ends. Never reuse for public distribution.
    ///
    /// # Errors
    ///
    /// Rejects stale selections, unverified objects, missing grants and large
    /// archives without independently verifiable blocks.
    pub fn allow_local_share_blocking(
        &self,
        app: &str,
        region: &str,
        release_id: &str,
        kind: ArtifactKind,
        byte_cap: u64,
    ) -> Result<LocalShare<'_>, PublishError> {
        self.allow_local_layers_blocking(app, region, release_id, &[kind], byte_cap)?
            .pop()
            .ok_or_else(|| reject("missing local sharing grant"))
    }

    /// Pin and verify a regional selection once for all explicitly approved layers.
    /// Grants have independent per-layer allowances and revocation. The hosting
    /// session must also enforce its own aggregate limit. Opens no sockets.
    ///
    /// # Errors
    ///
    /// Rejects the entire request if any layer is ineligible or repeated, if
    /// the selection changed, or if the budget or list of layers is empty.
    pub fn allow_local_layers_blocking(
        &self,
        app: &str,
        region: &str,
        release_id: &str,
        kinds: &[ArtifactKind],
        byte_cap: u64,
    ) -> Result<Vec<LocalShare<'_>>, PublishError> {
        if byte_cap == 0 || kinds.is_empty() {
            return Err(reject("empty local sharing allowance"));
        }
        let map = Arc::new(self.open_blocking(app, region)?);
        let verified = map.verified();
        if verified.id() != release_id {
            return Err(reject("release differs from approved selection"));
        }
        let mut grants = Vec::new();
        for (index, &kind) in kinds.iter().enumerate() {
            if kinds.iter().take(index).any(|prior| *prior == kind) {
                return Err(reject("repeated local sharing grant"));
            }
            let art = eligible(verified, kind)?;
            grants.push(LocalShare {
                library: self,
                app: app.to_owned(),
                kind,
                sha256: art.sha256_hex.clone(),
                size: art.size_bytes,
                active: Some(Arc::clone(&map)),
                remaining: byte_cap,
            });
        }
        Ok(grants)
    }
}

impl LocalShare<'_> {
    /// Release the handles and permanently deny further reads for this session.
    pub fn revoke(&mut self) {
        self.active = None;
    }

    /// Unspent payload allowance, excluding transport framing.
    #[must_use]
    pub const fn remaining_bytes(&self) -> u64 {
        self.remaining
    }

    #[cfg(feature = "lan")]
    pub(super) fn require_live_blocking(&self) -> Result<(), PublishError> {
        let map = self
            .active
            .as_ref()
            .ok_or_else(|| reject("sharing disabled"))?;
        self.recheck_blocking(map.verified())
    }

    fn recheck_blocking(&self, approved: &VerifiedMap) -> Result<(), PublishError> {
        let region = &approved.manifest.region_id;
        let dir = self.library.slot_blocking(&self.app, region)?;
        let live = installation::read_selection_blocking(&dir, &self.library.keys(region), region)?;
        if live.id() != approved.id() || live.scope() != approved.scope() {
            return Err(reject("local selection has changed"));
        }
        authorize(&live, self.kind)
    }

    /// Request a zero-based 1 MiB block by archive SHA-256. A final short
    /// block costs its actual length. No path or arbitrary byte range is accepted.
    /// Keep detailed errors local to avoid exposing private filesystem information.
    ///
    /// # Errors
    ///
    /// Denies unknown digests, invalid indices and over-budget reads. Failures
    /// of trust, selection or content verification permanently revoke the session.
    pub fn read_chunk_blocking(
        &mut self,
        sha256: &str,
        index: u64,
    ) -> Result<Vec<u8>, PublishError> {
        if self.sha256 != sha256 || index >= self.size.div_ceil(BYTES) {
            return Err(reject("unknown shared block"));
        }
        let offset = index * BYTES;
        let len = (self.size - offset).min(BYTES);
        if len > self.remaining {
            return Err(reject("shared block exceeds remaining allowance"));
        }
        match self.verified_chunk_blocking(offset, len) {
            Ok(bytes) => {
                self.remaining -= len;
                Ok(bytes)
            }
            Err(error) => {
                self.revoke();
                Err(error)
            }
        }
    }

    fn verified_chunk_blocking(&self, offset: u64, len: u64) -> Result<Vec<u8>, PublishError> {
        let map = self
            .active
            .as_ref()
            .ok_or_else(|| reject("sharing disabled"))?;
        let approved = map.verified();
        self.recheck_blocking(approved)?;
        let expected = if self.size <= BYTES {
            &self.sha256
        } else {
            approved
                .chunks
                .get(&self.sha256)
                .and_then(|blocks| blocks.get((offset / BYTES) as usize))
                .ok_or_else(|| reject("missing signed block digest"))?
        };
        let mut bytes = vec![0; len as usize];
        map.read_range_blocking(self.kind, offset, &mut bytes)?;
        if digest(&bytes) != *expected {
            return Err(reject("shared block failed verification"));
        }
        Ok(bytes)
    }
}
