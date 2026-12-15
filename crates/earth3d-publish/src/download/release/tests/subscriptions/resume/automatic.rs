use super::*;
use std::sync::atomic::AtomicBool;

mod tests;

impl Shared {
    fn auto(&self, budget: u64) -> Result<Option<crate::library::Progress>, PublishError> {
        self.library.update_followed_blocking(
            SIM,
            REGION,
            &self.base,
            budget,
            &AtomicBool::new(false),
        )
    }
}
