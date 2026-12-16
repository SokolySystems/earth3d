//! Give visible scenery first use of unified memory. Re-evaluate the spare
//! capacity on host budget changes and when a submission has allocated new slabs.
use super::{NativeScenery, SceneryBudget, SceneryPools, SceneryStats};
use crate::transport::pacing::Controller;

#[derive(Clone, Copy)]
pub(in crate::preview::native) struct Shared {
    maximum: u32,
    pub(super) reads: u32,
}

impl NativeScenery {
    /// Share the scene's resident target with the flight's compressed city
    /// cache and the entire transient read pool. The pool is charged once per
    /// scene even when idle so a worker burst cannot spend landmark memory.
    /// Exclude it from the host reserve. Use this on devices where CPU and
    /// GPU draw from the same memory.
    /// The host caps the cache in bytes. It only grows on licensed reads
    /// and yields to scenery, including landmarks, across both eyes.
    ///
    /// A staged departure can use spare bytes before the first submission.
    /// Other fills wait for a budgeted submission. With adaptive drapes,
    /// sustained growth near the target can reduce the drape edge before an
    /// overrun. Zero permits this protection without storing payloads.
    /// Use [Self::set_city_cache_bytes] to resume separate accounting.
    /// Returns false if the view has no city scheduler.
    pub fn set_shared_residency(&mut self, maximum: u32) -> bool {
        let Some(pacer) = self.pacer.as_mut() else {
            return false;
        };
        let policy = Shared {
            maximum,
            reads: self.budget.capacity_bytes(),
        };
        let scene = &self.landmark.allocation;
        policy.prepare(pacer, scene.budget(), scene.last());
        scene.set_shared(Some(policy));
        self.still = None;
        true
    }
}

impl SceneryPools {
    pub(super) fn drape_reserve(self) -> u64 {
        if self.drapes == 0 {
            return 0;
        }
        // Match MapLibre's RGBA mip-chain charge for one maximum-size drape.
        u64::from(self.drape_edge).pow(2).saturating_mul(16) / 3
    }
}

impl Shared {
    pub(in crate::preview::native) fn departure_limit(self, budget: Option<SceneryBudget>) -> u32 {
        budget.map_or(0, |cap| {
            cap.resident_bytes
                .saturating_sub(cap.reserved_bytes)
                .saturating_sub(u64::from(self.reads))
                .min(u64::from(self.maximum)) as u32
        })
    }

    fn capacity(self, budget: SceneryBudget, frame: SceneryStats, charged: u64) -> u32 {
        // Reprice the last frame under the current host reservation. Carrying
        // its own cache charge forward would make the limit oscillate.
        let visible = frame.pools.bytes().saturating_add(frame.landmark_bytes);
        let reserve = if budget.adaptive_drapes {
            frame.pools.drape_reserve()
        } else {
            0
        };
        let room = budget
            .resident_bytes
            .saturating_sub(budget.reserved_bytes)
            .saturating_sub(u64::from(self.reads))
            .saturating_sub(visible);
        // Stop growing before a drape allocation. Evict hot payloads only
        // when actual demand or a reduced host ceiling requires their space.
        room.saturating_sub(reserve)
            .max(charged.min(room))
            .min(u64::from(self.maximum)) as u32
    }

    pub(in crate::preview::native) fn prepare(
        self,
        pacer: &mut Controller,
        budget: Option<SceneryBudget>,
        last: Option<SceneryStats>,
    ) {
        let limit = budget.zip(last).map_or(0, |(cap, frame)| {
            self.capacity(cap, frame, pacer.cache_bytes())
        });
        pacer.resize_cache(limit);
    }

    pub(super) fn settle(self, pacer: &mut Controller, frame: &mut SceneryStats) {
        let limit = self.capacity(frame.budget, *frame, pacer.cache_bytes());
        frame.shared_cache_limit = limit;
        frame.shared_cache_bytes = pacer.settle_cache(limit);
        frame.resident_bytes = frame
            .resident_bytes
            .saturating_add(frame.shared_cache_bytes);
    }
}

#[cfg(test)]
mod tests;
