//! Estimate time to the conservative frustum boundary for queued parents.
//! Keep observations local to each request and eye, including across turns.
use std::time::Duration;

#[derive(Default)]
pub(in crate::transport::pacing) struct Approach {
    at: Duration,
    gaps: [f64; 2],
    closing: [bool; 2],
    pub(super) arriving: bool,
}

impl Approach {
    // Extrapolate only after two successive closing intervals in the same
    // eye. A new request, a camera jump or a pause cannot establish motion.
    pub(super) fn observe(&mut self, now: Duration, gaps: [f64; 2], horizon: f64) {
        let elapsed = now.saturating_sub(self.at);
        self.arriving = false;
        for ((old, closing), gap) in self.gaps.iter_mut().zip(&mut self.closing).zip(gaps) {
            let advance = *old - gap;
            let toward = !elapsed.is_zero()
                && elapsed <= Duration::from_millis(250)
                && gap > 0.
                && advance > 0.
                && advance < 1.;
            if toward && *closing && gap * elapsed.as_secs_f64() <= advance * horizon {
                self.arriving = true;
            }
            *closing = toward;
            *old = gap;
        }
        self.at = now;
    }
}

#[cfg(test)]
mod tests;
