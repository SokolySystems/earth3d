//! Share the remaining host frame allowance across all active street layers.

use super::{INSTANCE_BYTES, Instance};
use std::time::Instant;

/// Per-frame admission for tree, lamp and facade instance writes. Already
/// resident data stays visible even when there is no time or space to upload.
#[derive(Clone, Copy, Debug)]
pub struct StreetUploadBudget {
    /// Total bytes available across these layers, excluding camera uniforms.
    pub bytes: u64,
    /// Stop admitting writes after this host-clock instant. Checked between
    /// chunks of at most 64 KiB. Does not preempt queued GPU work or draws.
    pub deadline: Option<Instant>,
}

const CHUNK: u64 = 64 << 10;

impl Default for StreetUploadBudget {
    fn default() -> Self {
        Self {
            bytes: CHUNK,
            deadline: None,
        }
    }
}

impl StreetUploadBudget {
    pub(super) fn exhausted(&self) -> bool {
        self.bytes < INSTANCE_BYTES || self.deadline.is_some_and(|t| Instant::now() >= t)
    }

    pub(super) fn admit<'a>(&mut self, rows: &'a [Instance]) -> Option<&'a [Instance]> {
        if self.exhausted() || rows.is_empty() {
            return None;
        }
        let room = (self.bytes.min(CHUNK) / INSTANCE_BYTES) as usize;
        let batch = rows.get(..rows.len().min(room))?;
        self.bytes -= batch.len() as u64 * INSTANCE_BYTES;
        Some(batch)
    }
}
