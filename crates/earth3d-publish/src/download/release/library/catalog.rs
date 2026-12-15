//! Discover tier choices from local signed metadata without opening archives.
//! Choices are informational. A refresh rechecks trust, availability and quota.

use super::super::ground_only;
use super::{
    Library, MapScope, Payload, PublishError, check_dir_blocking,
    installation::{self, Admission, Receipt},
    io, json, reject, selection_blocking, staging,
    storage::directories_blocking,
    update::{Objects, add},
};
use earth3d_core::RegionManifest;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// An offline selection supported by the release and its grants.
#[derive(Debug)]
pub struct TierOffer {
    /// Layer combination for a saved interest.
    pub scope: MapScope,
    /// Logical archive bytes, before reuse of locally available content.
    pub archive_bytes: u64,
}

/// Latest trusted local release metadata, independent of installed detail.
#[derive(Debug)]
pub struct RegionOffer {
    /// Identifier bound to the application's region trust policy.
    pub region: String,
    /// Signed publisher revision.
    pub revision: u64,
    /// Closed WGS84 longitude/latitude ring from the signed manifest. A release
    /// without a clipping polygon uses its declared bounds.
    pub footprint: Vec<[f64; 2]>,
    /// Distinct layer combinations. Neither presence nor integrity is implied.
    pub tiers: Vec<TierOffer>,
}

fn tiers(payload: &Payload) -> Result<Vec<TierOffer>, PublishError> {
    use MapScope::*;
    let mut seen = BTreeSet::new();
    let mut tiers = Vec::new();
    for scope in [Ground, Vector, Compact, Scenery, Silhouette, City, Detailed] {
        let Ok((map, _)) = payload.project(scope) else {
            continue;
        };
        let mut objects = Objects::default();
        let mut paths = BTreeSet::new();
        let mut archive_bytes = 0;
        for art in &map.artifacts {
            if objects.insert(art)? {
                paths.insert(art.path.clone());
                archive_bytes = add(archive_bytes, art.size_bytes)?;
            }
        }
        // A release without landmarks can project City and Compact identically.
        if seen.insert(paths) {
            tiers.push(TierOffer {
                scope,
                archive_bytes,
            });
        }
    }
    Ok(tiers)
}

#[derive(Default)]
struct Catalog {
    offers: BTreeMap<String, RegionOffer>,
    ids: BTreeMap<(String, u64), String>,
}

impl Catalog {
    fn consider_blocking(
        &mut self,
        lib: &Library,
        region: &str,
        receipt: Receipt,
    ) -> Result<(), PublishError> {
        let keys = lib.keys(region);
        if !keys.try_exists().map_err(|e| io(&keys, e))? {
            return Ok(());
        }
        let verified = match receipt.verify_blocking(region, &keys, Admission::Update(None)) {
            Ok(map) => map,
            // Another application may trust different keys or retain expired maps.
            Err(PublishError::Release(_) | PublishError::Integrity { .. }) => return Ok(()),
            Err(e) => return Err(e),
        };
        let revision = verified.revision();
        let key = (region.to_owned(), revision);
        if let Some(id) = self.ids.insert(key, verified.id().to_owned()) {
            return if id == verified.id() {
                Ok(())
            } else {
                Err(reject(format!(
                    "conflicting trusted releases for {region} at revision {revision}"
                )))
            };
        }
        if self
            .offers
            .get(region)
            .is_some_and(|s| s.revision > revision)
        {
            return Ok(());
        }
        let payload: Payload = json(receipt.envelope.payload.as_bytes())?;
        self.offers.insert(
            region.to_owned(),
            RegionOffer {
                region: region.to_owned(),
                revision,
                footprint: super::route::checked_ring(verified.manifest())?,
                tiers: tiers(&payload)?,
            },
        );
        Ok(())
    }
}

impl Library {
    /// List trusted offers from installed selections and an optional local index
    /// of `<region>/release.json` files. No URLs, peer identities or archive
    /// contents are needed. Only regions with a local key policy are advertised.
    ///
    /// # Errors
    ///
    /// Refuses unreadable metadata, unsafe paths and conflicting signed revisions.
    pub fn catalog_blocking(&self, index: Option<&Path>) -> Result<Vec<RegionOffer>, PublishError> {
        self.check_root_blocking()?;
        let mut catalog = Catalog::default();
        let apps = self.root.join("apps");
        for app in directories_blocking(&apps)? {
            for region in directories_blocking(&apps.join(&app))? {
                let slot = self.slot_blocking(&app, &region)?;
                if let Some(local) = selection_blocking(&slot, &region)? {
                    catalog.consider_blocking(self, &region, local.receipt)?;
                }
            }
        }
        if let Some(index) = index {
            check_dir_blocking(index)?;
            if !index.is_dir() {
                return Err(reject("expected a local signed release index"));
            }
            for name in directories_blocking(index)? {
                if let Some(receipt) = local_blocking(index, &name)? {
                    catalog.consider_blocking(self, &name, receipt)?;
                }
            }
        }
        Ok(catalog.offers.into_values().collect())
    }
}

pub(super) fn local_blocking(index: &Path, name: &str) -> Result<Option<Receipt>, PublishError> {
    let dir = index.join(name);
    staging::validate_destination_blocking(&dir, "release.json")?;
    let path = dir.join("release.json");
    if !path.try_exists().map_err(|e| io(&path, e))? {
        return Ok(None);
    }
    let local = path
        .to_str()
        .ok_or_else(|| reject("expected UTF-8 release path"))?;
    let envelope = installation::fetch_release_blocking(&format!("file://{local}"))?;
    // The untrusted shape chooses the minimum projection only. No coordinates
    // are consumed before verify_blocking authenticates the complete envelope.
    let payload: Payload = json(envelope.payload.as_bytes())?;
    let manifest: RegionManifest = json(payload.manifest.as_bytes())?;
    Ok(Some(Receipt {
        scope: if ground_only(&manifest) {
            MapScope::Ground
        } else {
            MapScope::Vector
        },
        envelope,
    }))
}
