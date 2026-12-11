//! Publishing a planned set of objects so readers never see a half-published prefix: data
//! first, the documents that point at it last, objects no longer planned removed at the end.

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::R2UploadItem;
use super::client::StoreClient;
use super::listing::StoredObject;
use crate::error::PublishError;

/// What one publish changed in the store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Objects uploaded.
    pub uploaded: usize,
    /// Keys deleted because the publish no longer contains them.
    pub deleted: Vec<String>,
}

/// Uploads sent at once. The store answers each in a fraction of a second whatever its size,
/// so a region of tens of thousands of tiles is bounded by round trips, not by bandwidth.
const UPLOAD_WORKERS: usize = 8;

/// How late an object is uploaded. A document that names other objects goes after them, so a
/// reader that fetches it finds everything it lists in place: a `part-N.json` document names
/// tiles, `tileset.json` names the tiles and those documents, `manifest.json` names the tileset
/// and the archives, `catalog.json` names the manifests.
fn upload_tier(key: &str) -> u8 {
    match key.rsplit('/').next() {
        Some("manifest.json" | "catalog.json") => 3,
        Some("tileset.json") => 2,
        Some(name) if name.starts_with("part-") && name.ends_with(".json") => 1,
        _ => 0,
    }
}

/// `items` in upload order: every document after what it refers to, planned order otherwise.
pub(super) fn upload_order(items: &[R2UploadItem]) -> Vec<&R2UploadItem> {
    let mut ordered: Vec<&R2UploadItem> = items.iter().collect();
    ordered.sort_by_key(|item| upload_tier(&item.key));
    ordered
}

/// Uploads `batch` from several threads and returns once every upload has ended. After the
/// first failure no further upload is started; that failure is the one returned.
fn upload_batch(
    client: &StoreClient,
    batch: &[&R2UploadItem],
    done: &AtomicUsize,
    on_upload: &(dyn Fn(usize) + Sync),
) -> Result<(), PublishError> {
    let next = AtomicUsize::new(0);
    let failure: Mutex<Option<PublishError>> = Mutex::new(None);
    let failed = || !failure.lock().is_ok_and(|slot| slot.is_none());
    let work = || {
        while !failed() {
            let Some(item) = batch.get(next.fetch_add(1, Ordering::Relaxed)) else {
                break;
            };
            match client.put_object(item) {
                Ok(()) => on_upload(done.fetch_add(1, Ordering::Relaxed).wrapping_add(1)),
                Err(err) => {
                    if let Ok(mut slot) = failure.lock() {
                        slot.get_or_insert(err);
                    }
                }
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..UPLOAD_WORKERS.min(batch.len()) {
            scope.spawn(work);
        }
        work();
    });
    match failure.into_inner() {
        Ok(None) => Ok(()),
        Ok(Some(err)) => Err(err),
        Err(_) => Err(PublishError::R2 {
            url: String::new(),
            reason: "an upload thread panicked".to_string(),
        }),
    }
}

/// A prune scope is a key prefix ending in `/` that names at least one path segment, so a
/// publish can only ever delete below a directory it owns.
pub(super) fn check_prune_scope(scope: &str) -> Result<(), PublishError> {
    let names_a_directory = scope
        .strip_suffix('/')
        .is_some_and(|dir| !dir.is_empty() && !dir.split('/').any(str::is_empty));
    if names_a_directory {
        return Ok(());
    }
    Err(PublishError::R2 {
        url: scope.to_string(),
        reason: "refusing to prune: scope must be a non-empty key prefix ending in '/'".to_string(),
    })
}

/// Keys among `listed` that lie inside `scope` and are not part of `kept`.
pub(super) fn orphan_keys(
    listed: &[StoredObject],
    kept: &[R2UploadItem],
    scope: &str,
) -> Vec<String> {
    let kept: HashSet<&str> = kept.iter().map(|item| item.key.as_str()).collect();
    let mut orphans: Vec<String> = listed
        .iter()
        .map(|object| object.key.as_str())
        .filter(|key| key.starts_with(scope) && !kept.contains(key))
        .map(str::to_string)
        .collect();
    orphans.sort();
    orphans.dedup();
    orphans
}

/// Uploads `items` (tiles before `tileset.json`, `manifest.json` and `catalog.json` last), then
/// deletes every object under each of `prune_scopes` that is not among them.
///
/// # Errors
///
/// Returns [`PublishError`] on the first failing request; nothing is deleted unless every
/// upload succeeded.
pub fn sync_to_store(
    client: &StoreClient,
    items: &[R2UploadItem],
    prune_scopes: &[String],
) -> Result<SyncReport, PublishError> {
    sync_to_store_reporting(client, items, prune_scopes, &|_| ())
}

/// [`sync_to_store`], calling `on_upload` with the number of objects uploaded so far after
/// each one, from whichever thread uploaded it.
///
/// # Errors
///
/// Returns [`PublishError`] on the first failing request; nothing is deleted unless every
/// upload succeeded.
pub fn sync_to_store_reporting(
    client: &StoreClient,
    items: &[R2UploadItem],
    prune_scopes: &[String],
    on_upload: &(dyn Fn(usize) + Sync),
) -> Result<SyncReport, PublishError> {
    for scope in prune_scopes {
        check_prune_scope(scope)?;
    }
    let done = AtomicUsize::new(0);
    let ordered = upload_order(items);
    for batch in ordered.chunk_by(|a, b| upload_tier(&a.key) == upload_tier(&b.key)) {
        upload_batch(client, batch, &done, on_upload)?;
    }
    let mut report = SyncReport {
        uploaded: done.into_inner(),
        deleted: Vec::new(),
    };
    for scope in prune_scopes {
        let listed = client.list_objects(scope)?;
        for key in orphan_keys(&listed, items, scope) {
            client.delete_object(&key)?;
            report.deleted.push(key);
        }
    }
    Ok(report)
}
