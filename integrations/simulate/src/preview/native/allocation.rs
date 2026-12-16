//! Give optional geometry the remaining room after MapLibre queues the base scene.
mod imagery;
mod pools;
mod resolution;
mod shared;
mod warmup;
pub(super) use imagery::ORTHO;
pub(super) use resolution::Drapes;
use shared::Shared;
#[cfg(test)]
mod tests;

use super::{LandmarkBudget, LandmarkStats, NativeScenery};
use maplibre::context::MapContext;

/// Shared admission limits for one native mono or stereo submission. The base
/// map always runs. Use the overage counters to reduce its cost on the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneryBudget {
    /// Scene target including compressed city payloads in shared memory mode.
    pub resident_bytes: u64,
    /// Room for unmetered resources, host overlays and allocator overhead.
    pub reserved_bytes: u64,
    /// Combined queue writes across all eyes.
    pub upload_bytes: u64,
    /// Minimum allowance for writes after the primary eye queues its tiles.
    pub late_upload_reserve: u64,
    /// Allow the visual map to halve the maximum drape edge under sustained
    /// residency pressure. Switching sizes discards cached drapes for rebaking.
    /// Two successive excess samples trigger a reduction. Shared memory mode
    /// also protects room for another terrain texture as pools grow. Recovery requires
    /// one second of room for the higher tier plus 12.5% headroom.
    /// Disable to restore the device tier immediately on the next submission.
    pub adaptive_drapes: bool,
}

/// Logical GPU payload sampled when the primary view has queued its base layers.
/// This excludes driver overhead, staging rings, pipelines and
/// private renderer buffers. Cover those with the host reserve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneryPools {
    /// Maximum drape edge in pixels, zero when no terrain has been prepared.
    pub drape_edge: u32,
    /// Allocated vector slabs, including unused capacity.
    pub vectors: u64,
    /// Allocated building mesh slabs.
    pub meshes: u64,
    /// Allocated symbol slabs.
    pub symbols: u64,
    /// Active, parked and free terrain drape textures, with mipmaps.
    pub drapes: u64,
    /// Bound source imagery with its mip levels, shared across eyes.
    pub imagery: u64,
    /// Shared DEM textures counted once.
    pub elevation: u64,
    /// Multisampled terrain drape scratch targets and their depth buffers.
    pub scratch: u64,
    /// Color, depth, MSAA and optional weather depth targets across all eyes.
    pub targets: u64,
    /// Visual weather and facade uniform buffers.
    pub uniforms: u64,
}

impl SceneryPools {
    /// Accounted GPU payload before host reservations and landmarks.
    #[must_use]
    pub fn bytes(self) -> u64 {
        [
            self.vectors,
            self.meshes,
            self.symbols,
            self.drapes,
            self.imagery,
            self.elevation,
            self.scratch,
            self.targets,
            self.uniforms,
        ]
        .into_iter()
        .fold(0, u64::saturating_add)
    }
}

/// Last successful budgeted frame. Upload counts include the landmark writes.
#[derive(Clone, Copy, Debug)]
pub struct SceneryStats {
    /// Requested aggregate limits.
    pub budget: SceneryBudget,
    /// Base scene payload used for admission.
    pub pools: SceneryPools,
    /// Queue bytes already spent by the primary view at admission.
    pub early_upload_bytes: u64,
    /// Protected estimate for later writes, including the secondary eye.
    pub late_allowance: u64,
    /// Remaining limits, intersected with the explicit landmark limits.
    pub admitted: LandmarkBudget,
    /// Reserved for the entire transient city read pool, once across both eyes.
    /// Zero with independent CPU memory.
    pub read_reserve: u32,
    /// Resident landmark buffers, excluded from base pools.
    pub landmark_bytes: u64,
    /// Maximum cache payload permitted after the frame in shared memory mode.
    pub shared_cache_limit: u32,
    /// Compressed city payloads charged to this scene, including outstanding
    /// copies that cannot yet be evicted. Zero for independent CPU caches.
    pub shared_cache_bytes: u64,
    /// Base pools, host and read reserves, landmark buffers and shared cache bytes.
    pub resident_bytes: u64,
    /// Optional waypoint DEM writes included in the combined upload count.
    pub terrain_warmup_bytes: u64,
    /// Actual queue writes across all eyes.
    pub upload_bytes: u64,
    /// Excess resident bytes after optional detail was trimmed.
    pub resident_overage: u64,
    /// Excess writes including any unexpected late work.
    pub upload_overage: u64,
}

impl NativeScenery {
    /// Enable shared accounting or pass None for independent landmark limits.
    /// This never resizes or discards the host's authoritative terrain.
    pub fn set_scenery_budget(&mut self, budget: Option<SceneryBudget>) {
        let scene = &self.landmark.allocation;
        if scene.set(budget) {
            // A paused game can yield memory without waiting for another draw.
            if let Some((policy, pacer)) = scene.shared().zip(self.pacer.as_mut()) {
                policy.prepare(pacer, budget, scene.last());
            }
            self.still = None;
        }
    }

    /// Shared admission and actual charges for the last successful submission.
    /// Returns None for a frame drawn without shared accounting.
    #[must_use]
    pub fn scenery_stats(&self) -> Option<SceneryStats> {
        self.landmark.allocation.last()
    }
}

#[derive(Clone, Default)]
pub(super) struct Allocation(std::rc::Rc<std::cell::RefCell<Tracker>>);

#[derive(Default)]
struct Tracker {
    shared: Option<Shared>,
    budget: Option<SceneryBudget>,
    late: [u64; 4],
    imagery: Option<imagery::Imagery>,
    warmup: Option<warmup::Warmup>,
    pending: Option<SceneryStats>,
    last: Option<SceneryStats>,
}

impl Allocation {
    pub(super) fn track_imagery(&self, catalog: std::sync::Arc<sim_scenery::CatalogScenery>) {
        self.0.borrow_mut().imagery = Some(imagery::Imagery::new(catalog));
    }

    fn set(&self, budget: Option<SceneryBudget>) -> bool {
        let mut tracker = self.0.borrow_mut();
        if tracker.budget == budget {
            return false;
        }
        if budget.is_none() {
            tracker.late = [0; 4];
            tracker.warmup = None;
        }
        tracker.budget = budget;
        true
    }

    pub(super) fn shared(&self) -> Option<Shared> {
        self.0.borrow().shared
    }

    pub(super) fn set_shared(&self, shared: Option<Shared>) {
        self.0.borrow_mut().shared = shared;
    }

    pub(super) fn budget(&self) -> Option<SceneryBudget> {
        self.0.borrow().budget
    }

    pub(super) fn last(&self) -> Option<SceneryStats> {
        self.0.borrow().last
    }

    pub(super) fn admit(
        &self,
        ctx: &MapContext,
        stereo: bool,
        limit: LandmarkBudget,
    ) -> LandmarkBudget {
        let mut tracker = self.0.borrow_mut();
        let Some(budget) = tracker.budget else {
            tracker.pending = None;
            return limit;
        };
        let mut pools = pools::measure(ctx, stereo);
        if let Some(imagery) = &tracker.imagery {
            pools.imagery = imagery.bytes(&ctx.world);
        }
        // The renderer exposes a draining counter. Restore this prefix in
        // NativeScenery::frame_stats so callers see both sides of admission.
        let early = ctx.renderer.queue.take_written_bytes();
        let recent = tracker.late.into_iter().max().unwrap_or_default();
        let reads = tracker.shared.map_or(0, |s| s.reads);
        let decision = budget.plan(pools, limit, early, recent, stereo, reads);
        tracker.pending = Some(decision);
        decision.admitted
    }

    pub(super) fn warm(&self, ctx: &mut MapContext, sites: LandmarkStats) {
        let mut tracker = self.0.borrow_mut();
        let Tracker {
            warmup, pending, ..
        } = &mut *tracker;
        if let (Some(work), Some(stats)) = (warmup.as_mut(), pending) {
            work.step(ctx, stats, sites);
            if work.done() {
                *warmup = None;
            }
        }
    }

    pub(super) fn finish(
        &self,
        ctx: &MapContext,
        landmarks: LandmarkStats,
        pacer: Option<&mut crate::transport::pacing::Controller>,
    ) {
        let mut tracker = self.0.borrow_mut();
        let Some(mut stats) = tracker.pending.take() else {
            tracker.last = None;
            return;
        };
        let suffix = ctx.last_frame_stats().upload_bytes;
        let late = suffix
            .saturating_sub(landmarks.upload_bytes)
            .saturating_sub(stats.terrain_warmup_bytes);
        tracker.late.rotate_right(1);
        tracker.late[0] = late;
        stats.upload_bytes = stats.early_upload_bytes.saturating_add(suffix);
        stats.landmark_bytes = landmarks.resident_bytes;
        stats.resident_bytes = stats
            .resident_bytes
            .saturating_add(landmarks.resident_bytes);
        if let Some((policy, controller)) = tracker.shared.zip(pacer) {
            policy.settle(controller, &mut stats);
        }
        stats.resident_overage = stats
            .resident_bytes
            .saturating_sub(stats.budget.resident_bytes);
        stats.upload_overage = stats.upload_bytes.saturating_sub(stats.budget.upload_bytes);
        tracker.last = Some(stats);
    }
}

impl SceneryBudget {
    fn plan(
        self,
        pools: SceneryPools,
        mut limit: LandmarkBudget,
        early: u64,
        recent: u64,
        stereo: bool,
        read_reserve: u32,
    ) -> SceneryStats {
        let resident_bytes = pools
            .bytes()
            .saturating_add(self.reserved_bytes)
            .saturating_add(u64::from(read_reserve));
        // Before the second view is queued, protect at least the cost of
        // repeating the primary. Hold recent tail peaks across short bursts.
        let late_allowance =
            self.late_upload_reserve
                .max(recent)
                .max(if stereo { early } else { 0 });
        limit.resident_bytes = limit
            .resident_bytes
            .min(self.resident_bytes.saturating_sub(resident_bytes));
        limit.upload_bytes = limit.upload_bytes.min(
            self.upload_bytes
                .saturating_sub(early)
                .saturating_sub(late_allowance),
        );
        SceneryStats {
            budget: self,
            pools,
            early_upload_bytes: early,
            late_allowance,
            admitted: limit,
            read_reserve,
            landmark_bytes: 0,
            shared_cache_limit: 0,
            shared_cache_bytes: 0,
            resident_bytes,
            upload_bytes: 0,
            terrain_warmup_bytes: 0,
            resident_overage: 0,
            upload_overage: 0,
        }
    }
}
