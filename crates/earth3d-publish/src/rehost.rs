//! Copies a publisher's files into the store unchanged: each file is read from the publisher
//! into memory and written straight to the store, a few at a time, and a file the store
//! already holds is never asked for again. Nothing is staged on disk, so a copy of tens of
//! gigabytes runs where the disk holds a fraction of that, and a copy that stops, for any
//! reason, goes on from what the store's listing shows.

mod sink;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::error::PublishError;
use crate::r2::object_headers;

pub use self::sink::{DirectorySink, ObjectSink};

/// Directory of the published prefix holding the rehosted city models, one sub-directory per
/// registry id and role.
pub const REHOST_DIR: &str = "mirrors";

/// A rehosted file is stored once under a key that names its model's edition and is never
/// written again, so caches may keep it.
pub const CACHE_REHOSTED: &str = "public, max-age=31536000, immutable";

/// `Content-Type` and `Cache-Control` a rehosted file is stored with, by its key.
#[must_use]
pub fn rehost_headers(key: &str) -> (&'static str, &'static str) {
    (object_headers(key).0, CACHE_REHOSTED)
}

/// Key prefix (ending in `/`) of the copy of one layer of a city model below the published
/// prefix `root`.
#[must_use]
pub fn rehost_prefix(root: &str, source_id: &str, role: &str) -> String {
    let root = root.trim_matches('/');
    if root.is_empty() {
        format!("{REHOST_DIR}/{source_id}/{role}/")
    } else {
        format!("{root}/{REHOST_DIR}/{source_id}/{role}/")
    }
}

/// One file to copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyItem {
    /// Where the publisher serves it.
    pub url: String,
    /// Key it is stored under.
    pub key: String,
}

/// How a copy treats the publisher and the store.
#[derive(Clone, Copy, Debug)]
pub struct CopyOptions {
    /// Files in flight at once: the bound on both the requests a publisher sees at a time and
    /// the bodies held in memory.
    pub workers: usize,
    /// Times one file is tried before the copy fails.
    pub attempts: u32,
    /// Pause before the second try; doubled before each later one.
    pub backoff: Duration,
    /// When to stop starting files, leaving the rest to a later run.
    pub deadline: Option<Instant>,
}

impl Default for CopyOptions {
    fn default() -> Self {
        Self {
            workers: 6,
            attempts: 4,
            backoff: Duration::from_secs(2),
            deadline: None,
        }
    }
}

/// What one run of a copy did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyReport {
    /// Files the copy consists of.
    pub planned: usize,
    /// Files the store already held, which were not asked of the publisher.
    pub present: usize,
    /// Files copied by this run.
    pub copied: usize,
    /// Bytes copied by this run.
    pub copied_bytes: u64,
    /// Files left for a later run because the deadline passed.
    pub remaining: usize,
    /// Time spent copying.
    pub elapsed: Duration,
}

impl CopyReport {
    /// Whether the store now holds every planned file.
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.remaining == 0
    }
}

/// Reads one of the publisher's files; the error is what went wrong, for the report.
pub type Fetch<'a> = dyn Fn(&str) -> Result<Vec<u8>, String> + Sync + 'a;

/// Called after each copied file with the files and bytes copied so far by this run.
pub type Progress<'a> = dyn Fn(usize, u64) + Sync + 'a;

/// A body that cannot be the file its name says: an error page served with status 200, or a
/// body cut short before its header. Stored once, such a file would stay.
fn check_payload(key: &str, body: &[u8]) -> Result<(), String> {
    let name = key.rsplit('/').next().unwrap_or(key);
    let extension = name
        .rsplit_once('.')
        .map_or("", |(_, ext)| ext)
        .to_ascii_lowercase();
    let magic: &[u8] = match extension.as_str() {
        "b3dm" => b"b3dm",
        "i3dm" => b"i3dm",
        "pnts" => b"pnts",
        "cmpt" => b"cmpt",
        "glb" => b"glTF",
        "json" => b"{",
        _ => b"",
    };
    let start = if extension == "json" {
        body.trim_ascii_start()
    } else {
        body
    };
    if body.is_empty() || !start.starts_with(magic) {
        return Err(format!(
            "the {} bytes received are not a .{extension} file",
            body.len()
        ));
    }
    Ok(())
}

struct Copier<'a> {
    fetch: &'a Fetch<'a>,
    sink: &'a dyn ObjectSink,
    options: CopyOptions,
}

impl Copier<'_> {
    /// Copies one file, trying again after a pause when the publisher or the store fails.
    fn copy_one(&self, item: &CopyItem) -> Result<u64, PublishError> {
        let attempts = self.options.attempts.max(1);
        let mut reason = String::new();
        for attempt in 0..attempts {
            if attempt > 0 {
                let doublings = attempt.saturating_sub(1).min(16);
                std::thread::sleep(self.options.backoff.saturating_mul(1_u32 << doublings));
            }
            let tried = (self.fetch)(&item.url).and_then(|body| {
                check_payload(&item.key, &body)?;
                self.sink
                    .put_blocking(&item.key, &body)
                    .map_err(|err| err.to_string())?;
                Ok(body.len() as u64)
            });
            match tried {
                Ok(bytes) => return Ok(bytes),
                Err(why) => reason = why,
            }
        }
        Err(PublishError::Rehost {
            url: item.url.clone(),
            key: item.key.clone(),
            attempts,
            reason,
        })
    }
}

/// Files and bytes copied so far, and the failure that stopped the copy.
#[derive(Default)]
struct Tally {
    copied: usize,
    bytes: u64,
    failure: Option<PublishError>,
}

/// Copies every item whose key is not among `present` (the keys the store already holds),
/// `options.workers` at a time, and stops starting new files once `options.deadline` passes.
///
/// # Errors
///
/// Returns the first [`PublishError::Rehost`] of a file that still failed after
/// `options.attempts` tries. Files copied before it stay in the store.
pub fn copy_missing_blocking(
    items: &[CopyItem],
    present: &HashSet<String>,
    (fetch, sink): (&Fetch<'_>, &dyn ObjectSink),
    options: CopyOptions,
    progress: &Progress<'_>,
) -> Result<CopyReport, PublishError> {
    let started = Instant::now();
    let missing: Vec<&CopyItem> = items
        .iter()
        .filter(|item| !present.contains(&item.key))
        .collect();
    let copier = Copier {
        fetch,
        sink,
        options,
    };
    let (next, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
    let tally = Mutex::new(Tally::default());
    let work = || {
        while !stop.load(Ordering::SeqCst) {
            if options.deadline.is_some_and(|at| Instant::now() >= at) {
                break;
            }
            let Some(item) = missing.get(next.fetch_add(1, Ordering::SeqCst)) else {
                break;
            };
            let outcome = copier.copy_one(item);
            let Ok(mut tally) = tally.lock() else { break };
            match outcome {
                Ok(bytes) => {
                    tally.copied = tally.copied.wrapping_add(1);
                    tally.bytes = tally.bytes.saturating_add(bytes);
                    progress(tally.copied, tally.bytes);
                }
                Err(err) => {
                    tally.failure.get_or_insert(err);
                    stop.store(true, Ordering::SeqCst);
                }
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..options.workers.clamp(1, missing.len().max(1)) {
            scope.spawn(work);
        }
    });
    let tally = tally.into_inner().unwrap_or_default();
    if let Some(failure) = tally.failure {
        return Err(failure);
    }
    Ok(CopyReport {
        planned: items.len(),
        present: items.len().saturating_sub(missing.len()),
        copied: tally.copied,
        copied_bytes: tally.bytes,
        remaining: missing.len().saturating_sub(tally.copied),
        elapsed: started.elapsed(),
    })
}
