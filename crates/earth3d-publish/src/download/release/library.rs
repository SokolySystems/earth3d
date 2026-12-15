//! Cross-application subscriptions to verified regional archives.
//!
//! A user-owned library holds immutable objects and separate signed selections per
//! application. Readers pin file handles and never acquire the update lock. Keep
//! trust files, private data, bundled assets and disposable caches outside this root.

mod automatic;
mod bandwidth;
mod catalog;
mod interest;
#[cfg(feature = "lan")]
pub mod lan;
mod mirror;
mod publisher;
mod ranges;
mod reader;
pub mod route;
mod sharing;
mod storage;
mod traffic;
mod update;

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::installation::{self, Installed, io};
use super::{MapScope, Payload, PublishError, encode, json, read_blocking, reject, staging};

pub use super::archive::ArchiveProfile;
pub use bandwidth::DownloadBandwidth;
pub use catalog::{RegionOffer, TierOffer};
pub use interest::{Interest, Refresh, RefreshSource};
pub use mirror::{LocalMirror, MirrorProgress};
pub use reader::{LandmarkData, OpenMap};
pub use sharing::{LocalShare, ShareLayer, ShareOptions};
pub use storage::{AppStorage, RegionStorage, Storage, Usage};
pub use traffic::{DeliveryCost, DeliveryTraffic, HttpTraffic};
pub use update::{Plan, Progress, Source};

/// A local selection. The publisher's URL is deliberately absent from the library.
#[derive(Debug, Serialize)]
pub struct Subscription {
    /// Application owning this reference.
    pub app: String,
    /// Region identifier in the signed release.
    pub region: String,
    /// Detail selected independently by this application.
    pub scope: MapScope,
    /// Region-specific publisher revision.
    pub revision: u64,
}

/// Versioned store of subscribed content. Creating this value performs no I/O.
pub struct Library {
    root: PathBuf,
    trust: PathBuf,
    publisher: publisher::Client,
}

pub(super) fn identifier(id: &str) -> Result<(), PublishError> {
    if id.len() > 128
        || !id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        || id.ends_with('.')
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
    {
        return Err(reject(format!("invalid library identifier {id:?}")));
    }
    Ok(())
}

fn check_dir_blocking(path: &Path) -> Result<(), PublishError> {
    match path.symlink_metadata() {
        Ok(meta) if !meta.is_dir() => {
            Err(reject(format!("expected directory at {}", path.display())))
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(path, e)),
        _ => Ok(()),
    }
}

fn create_dir_blocking(path: &Path) -> Result<(), PublishError> {
    fs::create_dir_all(path).map_err(|e| io(path, e))
}

impl Library {
    /// Use the same writable root across local games. Each client supplies its own
    /// independently trusted directory of `<region>.json` key policies.
    #[must_use]
    pub fn new(root: &Path, trust_dir: &Path) -> Self {
        Self {
            root: root.join("earth3d-v1"),
            trust: trust_dir.to_owned(),
            publisher: publisher::Client::default(),
        }
    }

    fn objects(&self) -> PathBuf {
        self.root.join("objects")
    }

    fn keys(&self, region: &str) -> PathBuf {
        self.trust.join(format!("{region}.json"))
    }

    fn check_root_blocking(&self) -> Result<(), PublishError> {
        check_dir_blocking(&self.root)?;
        check_dir_blocking(&self.root.join("apps"))?;
        check_dir_blocking(&self.objects())?;
        staging::validate_destination_blocking(&self.root, super::LOCK)?;
        staging::validate_destination_blocking(&self.root, "quota.json")
    }

    fn slot_blocking(&self, app: &str, region: &str) -> Result<PathBuf, PublishError> {
        identifier(app)?;
        identifier(region)?;
        self.check_root_blocking()?;
        let parent = self.root.join("apps").join(app);
        check_dir_blocking(&parent)?;
        let dir = parent.join(region);
        check_dir_blocking(&dir)?;
        if dir.join("manifest.json").is_symlink() {
            return Err(reject("library manifest cannot be a symlink"));
        }
        Ok(dir)
    }

    fn writer_blocking(&self) -> Result<File, PublishError> {
        self.check_root_blocking()?;
        installation::lock_blocking(&self.root)
    }

    /// Return this client's installed regions and scopes without contacting a publisher.
    /// Use [`Self::open_blocking`] to authenticate an actual rendering selection.
    ///
    /// # Errors
    ///
    /// Fails on invalid names, malformed subscriptions or local I/O errors.
    pub fn subscriptions_blocking(&self, app: &str) -> Result<Vec<Subscription>, PublishError> {
        identifier(app)?;
        self.check_root_blocking()?;
        let mut subscriptions = Vec::new();
        for region in storage::directories_blocking(&self.root.join("apps").join(app))? {
            let dir = self.slot_blocking(app, &region)?;
            if let Some(selection) = selection_blocking(&dir, &region)? {
                subscriptions.push(Subscription {
                    app: app.to_owned(),
                    region,
                    scope: selection.receipt.scope,
                    revision: selection.revision,
                });
            }
        }
        Ok(subscriptions)
    }

    /// Remove this application's target and selection. Objects remain until explicit purge.
    ///
    /// # Errors
    ///
    /// Returns an error for a busy writer, invalid identifiers or failed filesystem access.
    pub fn remove_blocking(&self, app: &str, region: &str) -> Result<bool, PublishError> {
        let dir = self.slot_blocking(app, region)?;
        let _writer = self.writer_blocking()?;
        let path = dir.join("manifest.json");
        let active = selection_blocking(&dir, region)?.is_some();
        automatic::clear_blocking(&dir)?;
        let pending = interest::clear_blocking(&dir)?;
        if !active {
            return Ok(pending);
        }
        fs::remove_file(&path).map_err(|e| io(&path, e))?;
        Ok(true)
    }
}

struct LocalSelection {
    receipt: installation::Receipt,
    revision: u64,
    objects: Vec<String>,
}

// Reference accounting must survive key revocation or a caller with a different
// trust store. It can retain bytes, but can never authorize reading those bytes.
fn selection_blocking(dir: &Path, region: &str) -> Result<Option<LocalSelection>, PublishError> {
    let path = dir.join("manifest.json");
    if !path.try_exists().map_err(|e| io(&path, e))? {
        return Ok(None);
    }
    let bytes = read_blocking(&path)?;
    let record: Installed = json(&bytes)?;
    let receipt = record.earth3d_release;
    let payload: Payload = json(receipt.envelope.payload.as_bytes())?;
    let (manifest, _) = payload.project(receipt.scope)?;
    let active = installation::Active {
        manifest: &manifest,
        earth3d_release: &receipt,
    };
    if manifest.region_id != region || bytes != encode(&active)?.as_bytes() {
        return Err(reject("inconsistent library subscription"));
    }
    Ok(Some(LocalSelection {
        receipt,
        revision: payload.policy.revision,
        objects: manifest.artifacts.into_iter().map(|a| a.path).collect(),
    }))
}
