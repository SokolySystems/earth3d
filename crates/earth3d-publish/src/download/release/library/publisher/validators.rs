//! Retain only independently admitted responses in memory. Validators save
//! body traffic but never suppress the GET or the local admission checks.

use super::super::super::digest;
use std::{collections::VecDeque, sync::Mutex};

const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 32;

#[derive(Default)]
pub(super) struct Cache(Mutex<VecDeque<Entry>>);

pub(in crate::download::release::library) struct Entry {
    key: String,
    pub(super) tag: String,
    pub(super) body: Box<[u8]>,
}

fn storable(response: &ureq::Response) -> bool {
    let has_directive = |header: &str, value: &str| {
        response
            .all(header)
            .iter()
            .flat_map(|s| s.split(','))
            .any(|s| s.trim().eq_ignore_ascii_case(value))
    };
    !has_directive("Cache-Control", "no-store")
        && response
            .all("Vary")
            .iter()
            .flat_map(|s| s.split(','))
            .all(|s| s.trim().eq_ignore_ascii_case("accept-encoding"))
}

fn validator(response: &ureq::Response) -> Option<String> {
    let tags = response.all("ETag");
    let [tag] = tags.as_slice() else { return None };
    let opaque = tag
        .strip_prefix("W/")
        .unwrap_or(tag)
        .strip_prefix('"')?
        .strip_suffix('"')?;
    (tag.len() <= 256 && opaque.bytes().all(|b| b.is_ascii_graphic() && b != b'"'))
        .then(|| tag.to_string())
}

impl Entry {
    pub(super) fn candidate(url: &str, response: &ureq::Response) -> Option<Self> {
        if !storable(response) {
            return None;
        }
        Some(Self {
            key: digest(url.as_bytes()),
            tag: validator(response)?,
            body: Box::default(),
        })
    }

    pub(super) fn matches(&self, response: &ureq::Response) -> bool {
        !response.has("ETag") || validator(response).as_ref() == Some(&self.tag)
    }

    fn size(&self) -> usize {
        self.body.len() + self.tag.len() + self.key.len()
    }
}

impl Cache {
    pub(super) fn take(&self, url: &str) -> Option<Entry> {
        let key = digest(url.as_bytes());
        let mut entries = self.0.lock().ok()?;
        let i = entries.iter().position(|e| e.key == key)?;
        entries.remove(i)
    }

    pub(super) fn insert(&self, entry: Entry) {
        if entry.size() > MAX_BYTES {
            return;
        }
        if let Ok(mut entries) = self.0.lock() {
            entries.retain(|e| e.key != entry.key);
            entries.push_back(entry);
            while entries.len() > MAX_ENTRIES
                || entries.iter().map(Entry::size).sum::<usize>() > MAX_BYTES
            {
                entries.pop_front();
            }
        }
    }
}

pub(super) fn retain(response: &ureq::Response, entry: Entry) -> Option<Entry> {
    storable(response).then_some(entry)
}
