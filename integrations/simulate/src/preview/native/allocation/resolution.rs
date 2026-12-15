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
    pressure: bool,
    recovery: Option<Duration>,
    // A stack of higher tiers and the headroom needed to restore each one.
    larger: Vec<(u32, u64)>,
}

impl Drapes {
    pub(in crate::preview::native) fn new(edge: u32) -> Self {
        Self {
            original: edge,
            edge,
            pressure: false,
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
    ) {
        let before = self.edge;
        if let Some(cap) = budget.filter(|b| b.adaptive_drapes) {
            if let Some(s) = last {
                self.adjust(
                    now,
                    cap.resident_bytes.saturating_sub(cap.reserved_bytes),
                    s.pools.bytes(),
                );
            }
        } else if self.edge != self.original {
            *self = Self::new(self.original);
        } else {
            self.pressure = false;
        }
        if before != self.edge {
            map.set_terrain_drape_mode(TerrainDrapeMode::Draped { edge_px: self.edge });
        }
    }

    fn adjust(&mut self, now: Duration, available: u64, base: u64) {
        // A single weather or camera transition should not flush the drape cache.
        if base > available {
            self.recovery = None;
            if self.pressure && self.edge > MIN_DRAPE_SIZE {
                self.larger.push((self.edge, base.saturating_add(base / 8)));
                self.edge = (self.edge / 2).max(MIN_DRAPE_SIZE);
                self.pressure = false;
            } else {
                self.pressure = true;
            }
            return;
        }
        self.pressure = false;
        // Only restore a previously expensive tier once its measured footprint
        // fits with headroom for a full second of presentation time.
        if let Some(&(edge, needed)) = self.larger.last()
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
