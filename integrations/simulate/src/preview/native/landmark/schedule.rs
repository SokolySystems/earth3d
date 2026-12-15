//! Select a complete frame before evicting or uploading anything. Geometry is
//! charged once per buffer, transforms and draw work per visible eye.

use super::{BufferId, Candidate, Frame, Level, Params, Projections, Stream};
use std::collections::BTreeMap;

/// Aggregate limits for landmarks in a mono or stereo frame. The host reserves
/// these resources from its frame budget after allowing for terrain and buildings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LandmarkBudget {
    /// Geometry and transform buffers, including inactive cached detail.
    pub resident_bytes: u64,
    /// Geometry and changed transform writes per frame. Each buffer uploads atomically.
    pub upload_bytes: u64,
    /// Maximum visible triangles, counting every instance.
    pub triangles: u64,
    /// Maximum indexed batches in the landmark pass.
    pub draws: u32,
}

impl LandmarkBudget {
    /// Preserve each asset's decode limits without imposing additional restrictions.
    pub const UNLIMITED: Self = Self {
        resident_bytes: u64::MAX,
        upload_bytes: u64::MAX,
        triangles: u64::MAX,
        draws: u32::MAX,
    };

    fn fits(self, limit: Self) -> bool {
        self.resident_bytes <= limit.resident_bytes
            && self.upload_bytes <= limit.upload_bytes
            && self.triangles <= limit.triangles
            && self.draws <= limit.draws
    }
}

#[derive(Clone, Copy)]
pub(super) struct Pick<'a> {
    pub candidate: &'a Candidate,
    pub level: &'a Level,
    pub fine: bool,
    cold: [bool; 2],
    changed: u32,
}

impl Pick<'_> {
    fn charge(self, references: &BTreeMap<BufferId, usize>) -> LandmarkBudget {
        let uniform = std::mem::size_of::<Params>() as u64;
        let eyes = self.candidate.params.iter().flatten().count() as u32;
        let mut cost = LandmarkBudget {
            resident_bytes: uniform * u64::from(eyes),
            upload_bytes: uniform * u64::from(self.changed),
            triangles: self.level.triangles * u64::from(eyes),
            draws: self.level.batches.len() as u32 * eyes,
        };
        for (stream, cold) in self.level.streams().into_iter().zip(self.cold) {
            if !references.contains_key(&stream.id) {
                let size = stream.data.len() as u64;
                cost.resident_bytes = cost.resident_bytes.saturating_add(size);
                if cold {
                    cost.upload_bytes = cost.upload_bytes.saturating_add(size);
                }
            }
        }
        cost
    }
}

struct Request<'a> {
    coarse: Pick<'a>,
    fine: Option<Pick<'a>>,
    hold: Option<Pick<'a>>,
    priority: f64,
}

#[derive(Default)]
pub(super) struct Plan<'a> {
    pub active: BTreeMap<usize, Pick<'a>>,
    pub references: BTreeMap<BufferId, usize>,
    pub cost: LandmarkBudget,
    pub staged: BTreeMap<BufferId, &'a Stream>,
    upload_limited: bool,
}

impl<'a> Plan<'a> {
    pub(super) fn build(
        frame: &'a Frame,
        previous: impl Fn(usize) -> Option<(Projections, bool)>,
        cached: impl Fn(BufferId) -> bool,
    ) -> Self {
        let mut requests = Vec::with_capacity(frame.visible.len());
        for view in &frame.visible {
            let Some(site) = frame.sites.0.get(view.index) else {
                continue;
            };
            let last = previous(view.index);
            let detailed = last.is_some_and(|(_, fine)| fine);
            let previous_params = last.map_or([None; 2], |(params, _)| params);
            let changed = view
                .params
                .iter()
                .zip(&previous_params)
                .filter(|(now, was)| now.is_some() && now != was)
                .count() as u32;
            let pick = |level: &'a Level, fine| Pick {
                candidate: view,
                level,
                fine,
                changed,
                cold: level.streams().map(|s| !cached(s.id)),
            };
            let level = site.0.fine.as_ref().map(|level| pick(level, true));
            let fine = level.filter(|_| view.error_px > if detailed { 2.5 } else { 3.0 });
            let hold = level.filter(|p| fine.is_none() && detailed && !p.cold.contains(&true));
            requests.push(Request {
                coarse: pick(&site.0.coarse, false),
                fine,
                hold,
                priority: view.diameter,
            });
        }
        let mut plan = Self::select(&mut requests, frame.budget);
        if plan.upload_limited {
            // During a turn away, an already resident fine mesh can bridge a
            // delayed coarse upload. Never draw with a stale camera uniform.
            for pick in requests.iter().filter_map(|r| r.hold) {
                if !plan.active.contains_key(&pick.candidate.index) {
                    plan.admit(pick, frame.budget);
                }
            }
            // Small palette streams can cross the frame boundary while every
            // silhouette stays visible. Only stage a layout that fits in VRAM.
            let goal = Self::select(
                &mut requests,
                LandmarkBudget {
                    upload_bytes: u64::MAX,
                    ..frame.budget
                },
            );
            if goal.active.len() >= plan.active.len() {
                plan.stage(&goal, frame.budget);
            }
        }
        plan
    }

    fn stage(&mut self, goal: &Self, limit: LandmarkBudget) {
        let mut pending = BTreeMap::new();
        for pick in goal.active.values() {
            for (stream, cold) in pick.level.streams().into_iter().zip(pick.cold) {
                if !self.references.contains_key(&stream.id) {
                    pending.insert((cold, stream.data.len(), stream.id), stream);
                }
            }
        }
        // Keep already staged components before adding more. Avoid churn if
        // an individual stream can never pass the upload limit.
        if pending
            .keys()
            .any(|(cold, len, _)| *cold && *len as u64 > limit.upload_bytes)
        {
            return;
        }
        for ((cold, size, id), stream) in pending {
            let bytes = size as u64;
            let upload = bytes * u64::from(cold);
            if bytes <= limit.resident_bytes - self.cost.resident_bytes
                && upload <= limit.upload_bytes - self.cost.upload_bytes
            {
                self.cost.resident_bytes = self.cost.resident_bytes.saturating_add(bytes);
                self.cost.upload_bytes = self.cost.upload_bytes.saturating_add(upload);
                self.staged.insert(id, stream);
            }
        }
    }

    fn select(requests: &mut [Request<'a>], limit: LandmarkBudget) -> Self {
        requests.sort_unstable_by(|a, b| {
            b.priority
                .total_cmp(&a.priority)
                .then_with(|| a.coarse.candidate.index.cmp(&b.coarse.candidate.index))
        });
        let mut preferred = Self::default();
        for r in requests.iter() {
            if !r.fine.is_some_and(|pick| preferred.admit(pick, limit)) {
                preferred.admit(r.coarse, limit);
            }
        }
        if preferred.active.len() == requests.len() || requests.len() <= 1 {
            return preferred;
        }
        // A large foreground model must not consume the last bytes needed for
        // several silhouettes. Retain the direct plan if sharing full detail wins.
        let mut coverage = Self::default();
        for r in requests.iter() {
            if !coverage.admit(r.coarse, limit)
                && let Some(fine) = r.fine
            {
                coverage.admit(fine, limit);
            }
        }
        if coverage.active.len() <= preferred.active.len() {
            return preferred;
        }
        requests.sort_by(|a, b| {
            b.coarse
                .candidate
                .error_px
                .total_cmp(&a.coarse.candidate.error_px)
        });
        for pick in requests.iter().filter_map(|r| r.fine) {
            coverage.refine(pick, limit);
        }
        coverage.upload_limited |= preferred.upload_limited;
        coverage
    }

    fn admit(&mut self, pick: Pick<'a>, limit: LandmarkBudget) -> bool {
        let charge = pick.charge(&self.references);
        let Some(draws) = self.cost.draws.checked_add(charge.draws) else {
            return false;
        };
        let total = LandmarkBudget {
            resident_bytes: self.cost.resident_bytes + charge.resident_bytes,
            upload_bytes: self.cost.upload_bytes + charge.upload_bytes,
            triangles: self.cost.triangles + charge.triangles,
            draws,
        };
        if !total.fits(limit) {
            self.upload_limited |= total.fits(LandmarkBudget {
                upload_bytes: u64::MAX,
                ..limit
            });
            return false;
        }
        self.cost = total;
        self.active.insert(pick.candidate.index, pick);
        for stream in pick.level.streams() {
            let count = self.references.entry(stream.id).or_default();
            *count = count.saturating_add(1);
        }
        true
    }

    fn refine(&mut self, fine: Pick<'a>, limit: LandmarkBudget) {
        let Some(&old) = self.active.get(&fine.candidate.index) else {
            return;
        };
        if old.fine {
            return;
        }
        for stream in old.level.streams() {
            if let Some(count) = self.references.get_mut(&stream.id) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    self.references.remove(&stream.id);
                }
            }
        }
        let charge = old.charge(&self.references);
        self.cost.resident_bytes -= charge.resident_bytes;
        self.cost.upload_bytes -= charge.upload_bytes;
        self.cost.triangles -= charge.triangles;
        self.cost.draws -= charge.draws;
        if !self.admit(fine, limit) {
            self.admit(old, limit);
        }
    }
}
