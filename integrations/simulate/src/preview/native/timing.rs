//! Use host measurements for a whole scenery submission. Neither queue polling
//! nor presentation intervals belong in the render loop's estimate of GPU cost.
use super::NativeScenery;
use maplibre::terrain::DrapeBudget;
use std::{collections::VecDeque, time::Duration};

/// Visual workload selected for one mono view or synchronized pair.
/// Memory pressure can independently require a smaller drape edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SceneryPace {
    /// Device redraw limits.
    #[default]
    Full,
    /// Spread terrain redraws over more frames without changing resolution.
    Paced,
    /// Pace redraws and cap drape resolution one tier below the device maximum.
    Reduced,
}

impl SceneryPace {
    fn budget(self, mut budget: DrapeBudget) -> DrapeBudget {
        if self != Self::Full {
            budget.per_frame = budget.per_frame.div_ceil(2);
            budget.per_eye_frame = budget.per_eye_frame.div_ceil(2);
            budget.moving_time /= 2;
        }
        budget
    }
}

impl NativeScenery {
    /// Collect a bounded MapLibre stage timeline. Pass zero to release it.
    /// GPU spans require timestamp queries on the host device. Late results
    /// are attached to the original frame while it remains in the window.
    pub fn set_frame_trace_capacity(&mut self, frames: usize) {
        if frames == 0 {
            self.map.disable_frame_trace();
        } else {
            self.map.enable_frame_trace(frames);
        }
    }

    /// Drain the active timeline without waiting for outstanding GPU work.
    /// Match frame IDs against [Self::frame_stats]'s `host_frame` to correlate
    /// map stages with the host's own submission and presentation costs.
    #[must_use]
    pub fn take_frame_trace(&mut self) -> Option<maplibre::render::frame_trace::TraceExport> {
        self.map.frame_trace_mut().map(|trace| trace.export())
    }

    /// Set the scenery share of the host's frame time. Pass None or zero for
    /// device defaults. Keep using the memory budget for independent limits.
    /// Pair with [Self::report_scenery_time] for actual completed draws.
    pub fn set_scenery_time_budget(&mut self, target: Option<Duration>) {
        if self.feedback.configure(target) {
            self.still = None;
        }
    }

    /// Report total scenery time for [Self::frame_stats]'s `host_frame` once,
    /// across both eyes. Exclude vsync, idle reuse and simulation time. The
    /// host may deliver measurements asynchronously in submission order.
    /// Returns false for disabled, zero, duplicate, superseded or stale samples.
    #[must_use]
    pub fn report_scenery_time(&mut self, host_frame: u64, elapsed: Duration) -> bool {
        let before = self.feedback.pace;
        let accepted = self.feedback.observe(host_frame, elapsed);
        if before != self.feedback.pace {
            self.still = None;
        }
        accepted
    }

    /// Redraw policy for the next submission.
    #[must_use]
    pub fn scenery_pace(&self) -> SceneryPace {
        self.feedback.pace
    }
}

// Accept delayed GPU completions without holding on to a backlog of old views.
const MAX_PENDING: usize = 8;
const MAX_GAP: Duration = Duration::from_millis(250);
const RECOVERY: Duration = Duration::from_secs(2);

pub(super) struct Feedback {
    baseline: DrapeBudget,
    applied: SceneryPace,
    pace: SceneryPace,
    target: Option<Duration>,
    pending: VecDeque<(u64, Duration)>,
    window: Window,
}

impl Feedback {
    pub(super) fn new(baseline: DrapeBudget) -> Self {
        Self {
            baseline,
            applied: SceneryPace::Full,
            pace: SceneryPace::Full,
            target: None,
            pending: VecDeque::new(),
            window: Window::default(),
        }
    }

    fn configure(&mut self, target: Option<Duration>) -> bool {
        let target = target.filter(|d| !d.is_zero());
        if target == self.target {
            return false;
        }
        self.target = target;
        self.select(SceneryPace::Full);
        true
    }

    fn select(&mut self, pace: SceneryPace) {
        self.pace = pace;
        self.window = Window::default();
        self.pending.clear();
    }

    pub(super) fn changed_budget(&mut self) -> Option<DrapeBudget> {
        if self.applied == self.pace {
            return None;
        }
        self.applied = self.pace;
        Some(self.pace.budget(self.baseline))
    }

    pub(super) fn submitted(&mut self, frame: u64, at: Duration) {
        if self.target.is_none() {
            return;
        }
        if self.pending.back().is_some_and(|&(_, t)| at < t) {
            self.pending.clear();
        }
        while self.pending.len() >= MAX_PENDING
            || self
                .pending
                .front()
                .is_some_and(|&(_, t)| at.saturating_sub(t) > MAX_GAP)
        {
            self.pending.pop_front();
        }
        self.pending.push_back((frame, at));
    }

    fn observe(&mut self, frame: u64, elapsed: Duration) -> bool {
        let Some(target) = self.target.filter(|_| !elapsed.is_zero()) else {
            return false;
        };
        let Some(index) = self.pending.iter().position(|&(id, _)| id == frame) else {
            return false;
        };
        let Some((_, at)) = self.pending.drain(..=index).next_back() else {
            return false;
        };
        let next = self.window.record(at, target, elapsed, self.pace);
        if self.pace != next {
            self.select(next);
        }
        true
    }
}

#[derive(Default)]
struct Window {
    valid: u32,
    misses: u32,
    busy: u32,
    last: Option<Duration>,
    stable: Option<Duration>,
}

impl Window {
    fn record(
        &mut self,
        at: Duration,
        target: Duration,
        cost: Duration,
        pace: SceneryPace,
    ) -> SceneryPace {
        use SceneryPace::*;
        if self
            .last
            .is_some_and(|t| at < t || at.saturating_sub(t) > MAX_GAP)
        {
            *self = Self::default();
        }
        self.last = Some(at);
        // Three misses within 32 draws indicate pressure. Require at least
        // eight measurements at each tier so a rebake cannot cascade.
        self.valid = (self.valid << 1) | 1;
        self.misses = (self.misses << 1) | u32::from(cost > target);
        self.busy = (self.busy << 1) | u32::from(cost > target - target / 5);
        if self.valid.count_ones() >= 8 && self.misses.count_ones() >= 3 {
            self.stable = None;
            return if pace == Full { Paced } else { Reduced };
        }
        // A single scheduling hiccup should not block recovery. Require a
        // full window and sustained headroom in presentation time.
        if self.busy.count_ones() > 1 {
            self.stable = None;
        } else {
            let start = *self.stable.get_or_insert(at);
            if self.valid == u32::MAX && at.saturating_sub(start) >= RECOVERY {
                return if pace == Reduced { Paced } else { Full };
            }
        }
        pace
    }
}

#[cfg(test)]
mod tests;
