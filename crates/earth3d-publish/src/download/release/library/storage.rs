//! Count bytes once per digest. Rebuild references from active selections so a
//! crash between object creation and activation cannot corrupt a reference counter.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{
    Library, PublishError, check_dir_blocking, identifier, io, json, read_blocking, reject,
    selection_blocking, staging,
};

/// Archive bytes only. Small control files and filesystem overhead are excluded.
#[derive(Debug, Serialize)]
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

    fn inventory_blocking(&self) -> Result<(Storage, Vec<PathBuf>), PublishError> {
        self.check_root_blocking()?;
        let mut status = Storage {
            quota_bytes: self.quota_blocking()?,
            stored_bytes: 0,
            partial_bytes: 0,
            reclaimable_bytes: 0,
            objects: 0,
            subscriptions: 0,
        };
        let mut live = BTreeSet::new();
        let apps = self.root.join("apps");
        for app in directories_blocking(&apps)? {
            for region in directories_blocking(&apps.join(&app))? {
                let slot = self.slot_blocking(&app, &region)?;
                if let Some(selection) = selection_blocking(&slot, &region)? {
                    live.extend(selection.objects);
                    status.subscriptions = status.subscriptions.saturating_add(1);
                }
            }
        }
        let mut obsolete = Vec::new();
        status.stored_bytes = self.objects_blocking(|path, name, bytes| {
            if name.ends_with(".part") {
                status.partial_bytes = status.partial_bytes.saturating_add(bytes);
            } else {
                status.objects = status.objects.saturating_add(1);
            }
            if !live.contains(&name) {
                obsolete.push(path);
                status.reclaimable_bytes = status.reclaimable_bytes.saturating_add(bytes);
            }
        })?;
        Ok((status, obsolete))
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
        self.inventory_blocking().map(|(status, _)| status)
    }

    /// Unlink paused downloads and objects unreferenced by **all** applications. Return their
    /// logical bytes. An open reader can keep the storage live until it closes.
    ///
    /// # Errors
    ///
    /// Refuses to purge when references cannot be enumerated or a writer is busy.
    pub fn purge_blocking(&self) -> Result<u64, PublishError> {
        let _writer = self.writer_blocking()?;
        let (status, obsolete) = self.inventory_blocking()?;
        for path in obsolete {
            fs::remove_file(&path).map_err(|e| io(&path, e))?;
        }
        Ok(status.reclaimable_bytes)
    }
}
