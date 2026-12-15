//! An offline selection alone never opts a game into recurring publisher traffic.
//! A saved preference can narrow a host's permission, but cannot supply a URL,
//! trusted key, credentials or permission to share assets.

use std::{fs, io::Read, path::Path, sync::atomic::AtomicBool};

use super::super::digest;
use super::{
    Library, LocalMirror, MapScope, MirrorProgress, Progress, PublishError, Source, encode,
    interest, io, json, mirror::Transfer, reject, staging,
};

const FILE: &str = "automatic.json";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Preference {
    scope: MapScope,
    binding: String,
}

fn binding(app: &str, region: &str, scope: MapScope, base: &str) -> Result<String, PublishError> {
    let publisher = base.trim_end_matches('/');
    if publisher.is_empty()
        || publisher.contains(['?', '#'])
        || !(publisher.starts_with("https://") || Path::new(publisher).is_absolute())
    {
        return Err(reject(
            "automatic updates require HTTPS or an absolute publisher directory",
        ));
    }
    Ok(digest(encode(&(app, region, scope, publisher))?.as_bytes()))
}

// Invalid opt-ins must leave the ordinary offline inventory usable.
fn read_blocking(slot: &Path) -> Option<Preference> {
    let path = slot.join(FILE);
    if !fs::symlink_metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .ok()?
        .take(513)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 512 {
        return None;
    }
    json(&bytes).ok()
}

pub(super) fn follows_blocking(slot: &Path, scope: MapScope) -> bool {
    read_blocking(slot).is_some_and(|p| p.scope == scope)
}

pub(super) fn clear_blocking(slot: &Path) -> Result<(), PublishError> {
    let path = slot.join(FILE);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(&path, e)),
    }
}

pub(super) fn check_scope_blocking(slot: &Path, scope: MapScope) -> Result<(), PublishError> {
    if read_blocking(slot).is_some_and(|p| p.scope != scope) {
        clear_blocking(slot)?;
    }
    Ok(())
}

impl Library {
    /// Remember an explicit request to install and maintain this app's tier.
    /// No bytes are fetched. Only the same host-supplied publisher can be used
    /// for automatic updates. A manual tier request cancels this preference.
    ///
    /// # Errors
    ///
    /// Rejects an invalid source, identifiers, unsafe paths or a busy library.
    pub fn follow_blocking(
        &self,
        app: &str,
        region: &str,
        scope: MapScope,
        publisher: &str,
    ) -> Result<(), PublishError> {
        let preference = Preference {
            scope,
            binding: binding(app, region, scope, publisher)?,
        };
        let _writer = self.writer_blocking()?;
        let slot = self.slot_blocking(app, region)?;
        staging::validate_destination_blocking(&slot, FILE)?;
        clear_blocking(&slot)?;
        interest::save_blocking(&slot, scope)?;
        staging::write_record_blocking(&slot, FILE, encode(&preference)?.as_bytes())
    }

    /// Stop updates, retaining the active map, target and verified partial data.
    ///
    /// # Errors
    ///
    /// Fails on inaccessible storage, invalid identifiers or a busy writer.
    pub fn unfollow_blocking(&self, app: &str, region: &str) -> Result<(), PublishError> {
        let _writer = self.writer_blocking()?;
        clear_blocking(&self.slot_blocking(app, region)?)
    }

    /// Perform one bounded automatic step only with fresh host permission.
    /// Recheck the saved opt-in under the writer lock before contacting the
    /// publisher. A removed or paused selection returns None. The host may
    /// cancel at archive block boundaries and before activation.
    ///
    /// # Errors
    ///
    /// Fails for a changed publisher, cancellation or a failed verified update.
    pub fn update_followed_blocking(
        &self,
        app: &str,
        region: &str,
        publisher: &str,
        limit: u64,
        cancel: &AtomicBool,
    ) -> Result<Option<Progress>, PublishError> {
        Ok(self
            .update_followed_with_mirror_blocking(app, region, publisher, limit, cancel, None)?
            .map(|report| report.progress))
    }

    /// Run an opted-in update with optional authenticated local delivery. The
    /// pinned publisher still supplies the signed release. A local miss permits
    /// fallback only within the same allowance. Host cancellation ends both paths.
    ///
    /// # Errors
    ///
    /// Same as [Self::update_followed_blocking]. Invalid mirror bytes consume
    /// allowance but cannot be activated.
    pub fn update_followed_with_mirror_blocking<'a>(
        &self,
        app: &str,
        region: &str,
        publisher: &str,
        limit: u64,
        cancel: &'a AtomicBool,
        mirror: Option<&'a mut dyn LocalMirror>,
    ) -> Result<Option<MirrorProgress>, PublishError> {
        let started = std::time::Instant::now();
        let mut transfer = Transfer::cancellable(
            limit,
            cancel,
            mirror.filter(|device| device.permits_app(app)),
        );
        transfer.check()?;
        let _writer = self.writer_blocking()?;
        let slot = self.slot_blocking(app, region)?;
        let Some(preference) = read_blocking(&slot) else {
            return Ok(None);
        };
        let Some(target) = interest::interest_blocking(&slot, app, region)? else {
            return Ok(None);
        };
        if target.scope != preference.scope || limit == 0 {
            return Ok(None);
        }
        if preference.binding != binding(app, region, target.scope, publisher)? {
            return Err(reject("automatic update publisher changed"));
        }
        transfer.check()?;
        let update =
            self.prepare_blocking(app, region, target.scope, Source::Publisher(publisher))?;
        let progress = self.apply_blocking(&slot, region, update, &mut transfer)?;
        Ok(Some(transfer.finish(target.scope, progress, started)))
    }
}
