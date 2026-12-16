//! Keep the DEM, camera resolution and overlay geometry intact while resizing
//! the textures used to paint the terrain.
use super::{SceneryBudget, SceneryStats};
use maplibre::{
    headless::map::HeadlessMap, render::settings::TerrainDrapeMode,
    terrain::resources::MIN_DRAPE_SIZE,
};
use std::time::Duration;

pub(in crate::preview::native) struct Drapes {
    original: u32,
    edge: u32,
    pressure: Option<u64>,
    reduced: bool,
    recovery: Option<Duration>,
    // A stack of higher tiers and the headroom needed to restore each one.
    larger: Vec<(u32, u64)>,
}

impl Drapes {
    pub(in crate::preview::native) fn new(edge: u32) -> Self {
        Self {
            original: edge,
            edge,
            pressure: None,
            reduced: false,
            recovery: None,
            larger: Vec::new(),
        }
    }

    pub(in crate::preview::native) fn apply(
        &mut self,
        map: &mut HeadlessMap,
        now: Duration,
        budget: Option<SceneryBudget>,
        last: Option<SceneryStats>,
        shared: Option<super::Shared>,
        reduced: bool,
    ) {
        let before = self.edge;
        let memory = budget
            .filter(|b| b.adaptive_drapes)
            .zip(last)
            .map(|(cap, s)| {
                let available = cap
                    .resident_bytes
                    .saturating_sub(cap.reserved_bytes)
                    .saturating_sub(shared.map_or(0, |s| u64::from(s.reads)));
                let reserve = if shared.is_some() {
                    s.pools.drape_reserve()
                } else {
                    0
                };
                (available, s.pools.bytes(), reserve)
            });
        self.select(now, memory, reduced);
        if before != self.edge {
            map.set_terrain_drape_mode(TerrainDrapeMode::Draped { edge_px: self.edge });
        }
    }

    fn select(&mut self, now: Duration, memory: Option<(u64, u64, u64)>, reduced: bool) {
        self.reduced = reduced;
        let needed = if let Some((available, base, reserve)) = memory {
            self.adjust(now, available, base, reserve);
            base.saturating_add(reserve)
        } else {
            self.edge = self.original;
            self.larger.clear();
            self.recovery = None;
            self.pressure = None;
            0
        };
        // Time pressure removes only the top tier. Never halve again just
        // because memory already placed this device on a smaller tier.
        if reduced && self.edge == self.original && self.edge > MIN_DRAPE_SIZE {
            self.lower(needed);
        }
    }

    fn lower(&mut self, needed: u64) {
        self.larger.push((self.edge, needed));
        self.edge = (self.edge / 2).max(MIN_DRAPE_SIZE);
        self.pressure = None;
        self.recovery = None;
    }

    fn adjust(&mut self, now: Duration, available: u64, base: u64, reserve: u64) {
        // A single weather or camera transition should not flush the drape cache.
        let needed = base.saturating_add(reserve);
        if needed > available {
            self.recovery = None;
            // A stationary view can keep its last high-resolution textures
            // even if a new one would not fit.
            let previous = self.pressure.replace(base);
            if self.edge > MIN_DRAPE_SIZE
                && previous.is_some_and(|old| base > available || base > old)
            {
                self.lower(needed.saturating_add(needed / 8));
            }
            return;
        }
        self.pressure = None;
        // Only restore a previously expensive tier once its measured footprint
        // fits with headroom for a full second of presentation time.
        if let Some(&(edge, needed)) = self.larger.last()
            && (!self.reduced || edge < self.original)
            && available >= needed
        {
            let start = *self.recovery.get_or_insert(now);
            if now.saturating_sub(start) >= Duration::from_secs(1) {
                self.edge = edge;
                self.larger.pop();
                self.recovery = None;
            }
        } else {
            self.recovery = None;
        }
    }
}

#[cfg(test)]
mod tests;
