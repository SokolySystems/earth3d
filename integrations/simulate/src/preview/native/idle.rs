//! Bound redraws of the static visual underlay while the host keeps presenting.
//! The authoritative simulation, sensors and cockpit overlays have their own clocks.
use super::*;

// Let newly arrived tiles finish fading at full rate. Even a settled external
// slot can keep requesting animation, so periodically refresh it while idle.
const SETTLE: Duration = Duration::from_millis(300);
const MAX_AGE: Duration = Duration::from_millis(100);

pub(super) struct Still {
    left: ConformalFrameStamp,
    right: Option<ConformalFrameStamp>,
    lighting: lighting::Buildings,
    lights_off: bool,
    animating: bool,
    budget: LandmarkBudget,
    since: Duration,
    drawn: Duration,
    presented: Duration,
}

fn same_eye(a: &ConformalFrameStamp, b: &ConformalFrameStamp) -> bool {
    // Public stamps can be adjusted by a host without recomputing their hash.
    a.anchor == b.anchor
        && a.geoid_undulation_m == b.geoid_undulation_m
        && a.physics_ellipsoid == b.physics_ellipsoid
        && a.render_body == b.render_body
        && a.external_view.anchor == b.external_view.anchor
        && a.external_view.view == b.external_view.view
        && a.external_view.frustum == b.external_view.frustum
}

impl Still {
    fn matches(
        &self,
        scene: &NativeScenery,
        left: &ConformalFrameStamp,
        right: Option<&ConformalFrameStamp>,
    ) -> bool {
        self.budget == scene.landmark.budget
            && self.lights_off == scene.landmark.lights_off
            && self.lighting == scene.lighting
            && same_eye(&self.left, left)
            && match (&self.right, right) {
                (None, None) => true,
                (Some(old), Some(new)) => new.instant == left.instant && same_eye(old, new),
                _ => false,
            }
            && scene.air.unchanged(left, right)
    }
}

impl NativeScenery {
    /// Present a mono view or stereo pair, optionally keeping the existing color
    /// attachments for a stationary camera. Pass a monotonic presentation time.
    /// Returns true on submission and false on reuse. Frame and landmark counters
    /// always describe the last submission, so count them only on true.
    ///
    /// After 300 ms of unchanged views and quiet resources, MapLibre animation
    /// alone can be delayed by at most `max_age` (capped at 100 ms). Zero forces
    /// a draw. Camera, visual weather, lighting and resource updates bypass the cap.
    pub fn render_if_needed(
        &mut self,
        timestamp: Duration,
        left: ConformalFrameStamp,
        right: Option<ConformalFrameStamp>,
        max_age: Duration,
    ) -> Result<bool, MapAdapterError> {
        let mut since = timestamp;
        if let Some(mut prior) = self.still.take()
            && timestamp > prior.presented
            && prior.matches(self, &left, right.as_ref())
            && self.idle_animation(timestamp) == Some(prior.animating)
        {
            if reusable(timestamp, prior.since, prior.drawn, max_age) {
                prior.presented = timestamp;
                self.still = Some(prior);
                return Ok(false);
            }
            since = prior.since;
        }
        self.render_views(timestamp, left, right)?;
        // Upload-limited landmark refinement can span several unchanged poses.
        if self.landmark_stats().upload_bytes == 0
            && self.map.last_frame_stats().drape_redraws == 0
            && let Some(animating) = self.idle_animation(timestamp)
        {
            self.still = Some(Still {
                left,
                right,
                lighting: self.lighting.clone(),
                lights_off: self.landmark.lights_off,
                animating,
                budget: self.landmark.budget,
                since,
                drawn: timestamp,
                presented: timestamp,
            });
        }
        Ok(true)
    }

    // Only a steady animation request may be throttled. An edge in the dirty
    // signal also restarts settling, even if no worker has completed a tile.
    fn idle_animation(&self, now: Duration) -> Option<bool> {
        // The map restores its own camera after rendering the external slots.
        // Its camera_moved bit cannot describe either eye. Compare both above.
        let reasons = self.map.redraw_reasons_at(Some(now));
        (self.pacer.as_ref().is_none_or(|p| p.waiting() == 0)
            && !reasons.loading
            && !reasons.awaiting_images
            && !reasons.worker_results
            && !self.map.context().has_pending_drapes())
        .then_some(reasons.changed)
    }
}

fn reusable(now: Duration, since: Duration, drawn: Duration, max_age: Duration) -> bool {
    now.saturating_sub(since) >= SETTLE && now.saturating_sub(drawn) < max_age.min(MAX_AGE)
}

#[cfg(test)]
mod tests;
