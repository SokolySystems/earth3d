//! Count bytes once per digest. Rebuild references from active selections so a
//! crash between object creation and activation cannot corrupt a reference counter.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{
    Library, PublishError, check_dir_blocking, identifier, io, json, read_blocking, reject,
    selection_blocking, staging,
};

/// Archive bytes only. Small control files and filesystem overhead are excluded.
#[derive(Debug, Default, Serialize)]
pub struct Storage {
    /// Persisted library-wide archive limit, if configured.
    pub quota_bytes: Option<u64>,
    /// Size of all stored objects, including inactive revisions.
    pub stored_bytes: u64,
    /// Staging included in stored and reclaimable bytes. Purging it loses resume progress.
    pub partial_bytes: u64,
    /// Bytes with no installed application reference.
    pub reclaimable_bytes: u64,
    /// Number of physical archive objects, excluding partial downloads.
    pub objects: usize,
    /// Number of active app/region selections.
    pub subscriptions: usize,
}

/// Logical bytes in existing archives. Missing objects contribute no bytes.
/// These counts do not authenticate content or measure filesystem allocation.
#[derive(Debug, Default, Serialize)]
pub struct Usage {
    /// Unique bytes referenced by this selection or application.
    pub selected_bytes: u64,
    /// Subset retained by references outside this selection or application.
    pub shared_bytes: u64,
    /// Additional bytes eligible for purge if all references in this group go away.
    pub exclusive_bytes: u64,
    /// Distinct referenced archives absent from the object directory.
    pub missing_objects: usize,
}

/// One saved target. Even another region of the same app can retain its objects.
#[derive(Debug, Serialize)]
pub struct RegionStorage {
    /// Requested and installed detail.
    pub interest: super::Interest,
    /// Usage of the installed tier only. Rows can overlap and must not be summed.
    pub usage: Usage,
}

/// Application resource view without other clients' identifiers or region names.
#[derive(Debug, Serialize)]
pub struct AppStorage {
    /// Library-wide quota, staging and already reclaimable space.
    pub storage: Storage,
    /// Union across this application's regions. Shared bytes require another app.
    pub usage: Usage,
    /// Installed and queued regions in identifier order.
    pub regions: Vec<RegionStorage>,
}

#[derive(Default)]
struct References {
    external: bool,
    rows: Vec<usize>,
}

impl References {
    fn insert(&mut self, row: Option<usize>) {
        // References for a given row arrive together, including repeated assets.
        match row {
            Some(index) if self.rows.last() != Some(&index) => self.rows.push(index),
            Some(_) => {}
            None => self.external = true,
        }
    }
}

impl Usage {
    fn count(&mut self, bytes: Option<u64>, shared: bool) {
        let Some(n) = bytes else {
            self.missing_objects = self.missing_objects.saturating_add(1);
            return;
        };
        self.selected_bytes = self.selected_bytes.saturating_add(n);
        if shared {
            self.shared_bytes = self.shared_bytes.saturating_add(n);
        } else {
            self.exclusive_bytes = self.exclusive_bytes.saturating_add(n);
        }
    }
}

impl AppStorage {
    fn account(&mut self, refs: References, bytes: Option<u64>) {
        if refs.rows.is_empty() {
            return;
        }
        self.usage.count(bytes, refs.external);
        let shared = refs.external || refs.rows.len() > 1;
        for index in refs.rows {
            if let Some(row) = self.regions.get_mut(index) {
                row.usage.count(bytes, shared);
            }
        }
    }
}

fn entries_blocking(path: &Path) -> Result<Vec<fs::DirEntry>, PublishError> {
    check_dir_blocking(path)?;
    match fs::read_dir(path) {
        Ok(entries) => entries.collect::<Result<_, _>>().map_err(|e| io(path, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(io(path, e)),
    }
}

pub(super) fn directories_blocking(path: &Path) -> Result<Vec<String>, PublishError> {
    let mut names = Vec::new();
    for entry in entries_blocking(path)? {
        let ty = entry.file_type().map_err(|e| io(&entry.path(), e))?;
        if ty.is_symlink() {
            return Err(reject("refusing linked subscription directory"));
        }
        if ty.is_dir() {
            let name = entry.file_name().to_string_lossy().into_owned();
            identifier(&name)?;
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

fn digest_name(name: &str) -> bool {
    [".pmtiles", ".glb", ".tileset.json", ".pmtiles.part"]
        .iter()
        .any(|suffix| {
            name.strip_suffix(suffix).is_some_and(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
        })
}

impl Library {
    fn quota_blocking(&self) -> Result<Option<u64>, PublishError> {
        let path = self.root.join("quota.json");
        if !path.try_exists().map_err(|e| io(&path, e))? {
            return Ok(None);
        }
        json(&read_blocking(&path)?).map(Some)
    }

    /// Set a persistent archive byte limit shared by all applications. Lowering
    /// it never evicts a subscribed map. Reusing existing bytes remains possible.
    ///
    /// # Errors
    ///
    /// Returns an error if another writer is active or the quota cannot be persisted.
    pub fn set_quota_blocking(&self, bytes: u64) -> Result<(), PublishError> {
        let _writer = self.writer_blocking()?;
        staging::write_record_blocking(&self.root, "quota.json", bytes.to_string().as_bytes())
    }

    fn inventory_blocking(
        &self,
        target: Option<&str>,
    ) -> Result<(AppStorage, Vec<PathBuf>), PublishError> {
        self.check_root_blocking()?;
        let mut report = AppStorage {
            storage: Storage {
                quota_bytes: self.quota_blocking()?,
                ..Storage::default()
            },
            usage: Usage::default(),
            regions: Vec::new(),
        };
        let mut live = BTreeMap::<String, References>::new();
        let apps = self.root.join("apps");
        for app in directories_blocking(&apps)? {
            for region in directories_blocking(&apps.join(&app))? {
                let slot = self.slot_blocking(&app, &region)?;
                let selection = selection_blocking(&slot, &region)?;
                let mut row = None;
                if target == Some(app.as_str())
                    && let Some(interest) = super::interest::from_selection_blocking(
                        &slot,
                        &app,
                        &region,
                        selection.as_ref(),
                    )?
                {
                    row = Some(report.regions.len());
                    report.regions.push(RegionStorage {
                        interest,
                        usage: Usage::default(),
                    });
                }
                if let Some(selection) = selection {
                    report.storage.subscriptions = report.storage.subscriptions.saturating_add(1);
                    for name in selection.objects {
                        live.entry(name).or_default().insert(row);
                    }
                }
            }
        }
        let mut obsolete = Vec::new();
        report.storage.stored_bytes = self.objects_blocking(|path, name, bytes| {
            if name.ends_with(".part") {
                report.storage.partial_bytes = report.storage.partial_bytes.saturating_add(bytes);
            } else {
                report.storage.objects = report.storage.objects.saturating_add(1);
            }
            if let Some(refs) = live.remove(&name) {
                report.account(refs, Some(bytes));
            } else {
                obsolete.push(path);
                report.storage.reclaimable_bytes =
                    report.storage.reclaimable_bytes.saturating_add(bytes);
            }
        })?;
        for refs in live.into_values() {
            report.account(refs, None);
        }
        Ok((report, obsolete))
    }

    /// Estimate the effect of dropping one region or all of an app's references.
    /// Call on a worker. Concurrent updates may change the result before removal.
    /// Purge independently checks all references under its writer lock.
    ///
    /// # Errors
    ///
    /// Rejects invalid identifiers, malformed references or target preferences and I/O errors.
    pub fn app_storage_blocking(&self, app: &str) -> Result<AppStorage, PublishError> {
        identifier(app)?;
        self.inventory_blocking(Some(app)).map(|(report, _)| report)
    }

    // Budget admission only needs file sizes. Only explicit status and purge
    // operations need to parse the selections of other applications.
    pub(super) fn budget_blocking(&self) -> Result<(u64, Option<u64>), PublishError> {
        Ok((self.objects_blocking(|_, _, _| {})?, self.quota_blocking()?))
    }

    fn objects_blocking(
        &self,
        mut visit: impl FnMut(PathBuf, String, u64),
    ) -> Result<u64, PublishError> {
        let mut total = 0_u64;
        for entry in entries_blocking(&self.objects())? {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !digest_name(&name) {
                continue;
            }
            let path = entry.path();
            let meta = entry.metadata().map_err(|e| io(&path, e))?;
            if !meta.is_file() {
                return Err(reject(format!("unexpected archive object {name}")));
            }
            total = total
                .checked_add(meta.len())
                .ok_or_else(|| reject("library byte count overflow"))?;
            visit(path, name, meta.len());
        }
        Ok(total)
    }

    /// Inspect deduplicated archive usage without accessing the network.
    ///
    /// # Errors
    ///
    /// Fails on unreadable files or inconsistent local reference metadata.
    pub fn storage_blocking(&self) -> Result<Storage, PublishError> {
        self.inventory_blocking(None)
            .map(|(report, _)| report.storage)
    }

    /// Unlink paused downloads and objects unreferenced by **all** applications. Return their
    /// logical bytes. An open reader can keep the storage live until it closes.
    ///
    /// # Errors
    ///
    /// Refuses to purge when references cannot be enumerated or a writer is busy.
    pub fn purge_blocking(&self) -> Result<u64, PublishError> {
        let _writer = self.writer_blocking()?;
        let (report, obsolete) = self.inventory_blocking(None)?;
        for path in obsolete {
            fs::remove_file(&path).map_err(|e| io(&path, e))?;
        }
        Ok(report.storage.reclaimable_bytes)
    }
}
