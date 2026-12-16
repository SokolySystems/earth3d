//! One flight's compressed city payloads. Only the frame thread edits the LRU.
//! Read workers publish immutable bytes after a successful authorized read.
use super::{Arc, Request};
use std::{
    collections::VecDeque,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

// Bound lookup work and key metadata independently of the byte cap for sparse tiles.
const MAX_ENTRIES: usize = 256;

#[derive(Default)]
pub(super) struct Cache {
    limit: u64,
    charged: Arc<AtomicU64>,
    entries: VecDeque<Entry>,
}

struct Entry {
    release: String,
    archive: String,
    offset: u64,
    slot: Arc<Slot>,
}

pub(in crate::transport) struct Slot {
    length: u64,
    charged: Arc<AtomicU64>,
    bytes: OnceLock<Box<[u8]>>,
}

impl Slot {
    pub(in crate::transport) fn data(&self) -> Option<&[u8]> {
        self.bytes.get().map(AsRef::as_ref)
    }

    pub(in crate::transport) fn fill(&self, bytes: &[u8]) {
        if bytes.len() as u64 == self.length {
            self.bytes.get_or_init(|| bytes.into());
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        // Evicting the key cannot refund a pending fill or a copy still in use.
        self.charged.fetch_sub(self.length, Relaxed);
    }
}

impl Cache {
    pub(super) fn resize(&mut self, bytes: u32) {
        self.limit = u64::from(bytes);
        while self.charged() > self.limit && self.entries.pop_front().is_some() {}
    }

    pub(super) fn charged(&self) -> u64 {
        self.charged.load(Relaxed)
    }

    #[cfg(test)]
    pub(super) fn limit(&self) -> u64 {
        self.limit
    }

    pub(super) fn enabled(&self) -> bool {
        self.limit != 0
    }

    // Failed and cancelled reads leave no data. Retire their reservations
    // before accounting for this frame or evicting a useful entry.
    pub(super) fn reclaim(&mut self) {
        self.entries
            .retain(|e| Arc::strong_count(&e.slot) > 1 || e.slot.data().is_some());
    }

    fn position(&self, request: &Request) -> Option<usize> {
        let release = request.release.as_ref()?;
        self.entries.iter().position(|e| {
            e.offset == request.offset
                && e.slot.length == request.length
                && e.archive == request.archive
                && &e.release == release
        })
    }

    // Checking future bandwidth demand must not move an entry in the LRU.
    pub(super) fn ready(&self, request: &Request) -> bool {
        self.position(request)
            .and_then(|index| self.entries.get(index))
            .is_some_and(|entry| entry.slot.data().is_some())
    }

    pub(super) fn hit(&mut self, request: &Request) -> Option<Arc<Slot>> {
        let index = self.position(request)?;
        self.entries.get(index)?.slot.data()?;

        let entry = self.entries.remove(index)?;
        let slot = entry.slot.clone();
        self.entries.push_back(entry);
        Some(slot)
    }

    pub(super) fn reserve(&mut self, request: &Request) -> Option<Arc<Slot>> {
        let release = request.release.as_ref()?;
        let length = request.length;
        if length > self.limit || self.position(request).is_some() {
            return None;
        }
        while self.entries.len() >= MAX_ENTRIES || self.charged() > self.limit - length {
            let index = self
                .entries
                .iter()
                .position(|e| Arc::strong_count(&e.slot) == 1)?;
            self.entries.remove(index)?;
        }
        self.charged.fetch_add(length, Relaxed);
        let slot = Arc::new(Slot {
            charged: self.charged.clone(),
            length,
            bytes: OnceLock::new(),
        });
        self.entries.push_back(Entry {
            release: release.clone(),
            archive: request.archive.clone(),
            offset: request.offset,
            slot: slot.clone(),
        });
        Some(slot)
    }
}

#[cfg(test)]
mod tests;
