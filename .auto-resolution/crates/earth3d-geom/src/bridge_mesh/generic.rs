//! Terrain-following generic bridges: ramped deck with kerbs and parapets, piers to the ground, and
//! cable-stayed or deck-arch silhouettes selected by the ingest-side typology heuristic.

mod arch;
mod deck;
mod piers;
mod stayed;

#[cfg(test)]
mod tests;

use earth3d_core::{BridgeSpec, BridgeStyle};
use glam::Vec3;

pub(crate) use self::deck::EMBANKMENT_MAX_M;
use super::{BRIDGE_STRUCT_ALPHA, DeckSample};
use crate::mesh::BuildingMesh;

/// Maximum approach grade the deck may climb away from the ground-level ends.
pub(crate) const MAX_GRADE: f32 = 0.045;
/// Deck-surface offset above the terrain at both ends.
const END_LIFT_M: f32 = 0.35;
/// A deck surface never comes closer to the terrain under it than this.
const MIN_OVER_GROUND_M: f32 = 0.3;
const LAND_CLEARANCE_M: f32 = 5.5;
/// DEM samples at or below this elevation read as a water surface.
pub(crate) const WATER_LEVEL_M: f32 = 1.5;
const SAMPLE_SPACING_M: f32 = 14.0;
/// Deepest pier footing; keeps geometry inside the tileset bounding volume.
pub(crate) const SEABED_FLOOR_M: f32 = -5.0;
/// Shortest span meshed as a deck; anything shorter is a joint, not a structure.
const MIN_SPAN_M: f32 = 1.0;
/// Decks at least this wide carry a raised sidewalk on each side; narrower ones are a single
/// carriageway or a footbridge between parapets.
const SIDEWALK_MIN_DECK_M: f32 = 9.0;
const SIDEWALK_M: f32 = 1.5;

/// Deck centerline resampled with terrain and deck elevations, in tile-local Y-up meters.
pub(super) struct Plan {
    pub samples: Vec<DeckSample>,
    /// Terrain height under each sample.
    pub ground: Vec<f32>,
    pub total: f32,
    pub width: f32,
    /// Raised sidewalk width on each side (`0` on narrow decks).
    pub walk: f32,
    pub thick: f32,
    pub origin_alt: f32,
    /// Mapped pylon stations along the span in meters; empty when none were ingested.
    pub pylon_s: Vec<f32>,
    /// Pylon top from the ingested spec when its pylons were mapped or inferred.
    pub pylon_top_y: Option<f32>,
}

impl Plan {
    fn index_at(&self, s: f32) -> (usize, f32) {
        let n = self.samples.len();
        let f = (s / self.total).clamp(0.0, 1.0) * ((n - 1) as f32);
        let i = (f as usize).min(n.saturating_sub(2));
        (i, f - (i as f32))
    }

    /// Interpolated deck sample at distance `s` along the span.
    pub(super) fn sample_at(&self, s: f32) -> DeckSample {
        let (i, t) = self.index_at(s);
        match (self.samples.get(i), self.samples.get(i + 1)) {
            (Some(a), Some(b)) => DeckSample {
                pos: a.pos.lerp(b.pos, t),
                right: a.right.lerp(b.right, t).normalize_or_zero(),
                s_m: s,
            },
            _ => self.samples.first().copied().unwrap_or(DeckSample {
                pos: Vec3::ZERO,
                right: Vec3::X,
                s_m: s,
            }),
        }
    }

    /// Terrain height at distance `s`.
    pub(super) fn ground_at(&self, s: f32) -> f32 {
        let (i, t) = self.index_at(s);
        match (self.ground.get(i), self.ground.get(i + 1)) {
            (Some(&a), Some(&b)) => a + (b - a) * t,
            _ => 0.0,
        }
    }

    /// Lowest allowed footing height for a pier founded at `s`.
    pub(super) fn footing_y(&self, s: f32) -> f32 {
        self.ground_at(s).max(SEABED_FLOOR_M - self.origin_alt)
    }

    /// Whether the terrain at `s` reads as open water.
    pub(super) fn is_wet(&self, s: f32) -> bool {
        self.ground_at(s) + self.origin_alt <= WATER_LEVEL_M
    }

    pub(super) fn trim_rgba(&self, br: &BridgeSpec) -> [u8; 4] {
        let c = br.structure_rgb();
        [c[0], c[1], c[2], BRIDGE_STRUCT_ALPHA]
    }
}

/// Level (absolute meters) a deck of `total` meters holds to clear the `interior` terrain under
/// it: the land or water clearance above the highest sample, and never below `floor`.
pub(crate) fn clearance_level_m(
    interior: impl Iterator<Item = f32>,
    total: f32,
    floor: f32,
) -> f32 {
    let water_clear = (6.0 + total * 0.012).clamp(9.0, 24.0);
    interior.fold(floor, |acc, g| {
        let clear = if g <= WATER_LEVEL_M {
            water_clear
        } else {
            LAND_CLEARANCE_M
        };
        acc.max(g.max(0.0) + clear)
    })
}

/// Deck-surface elevations (absolute meters) for evenly spaced `ground` stations over `total` meters.
///
/// The deck leaves each end flush with the terrain, climbs at no more than [`MAX_GRADE`], and holds
/// a level that clears the highest interior terrain by the land or water clearance plus `stack_m`,
/// the depth of the roadways hung below the main deck.
pub(super) fn deck_elevations(ground: &[f32], total: f32, stack_m: f32) -> Vec<f32> {
    let n = ground.len();
    let (Some(&g0), Some(&g1)) = (ground.first(), ground.last()) else {
        return Vec::new();
    };
    let (d0, d1) = (g0 + END_LIFT_M, g1 + END_LIFT_M);
    let lo = n / 10;
    let interior = ground.get(lo..n - lo).unwrap_or(ground);
    let flat = clearance_level_m(interior.iter().copied(), total, d0.max(d1) - stack_m) + stack_m;
    ground
        .iter()
        .enumerate()
        .map(|(i, &g)| {
            let s = total * (i as f32) / ((n - 1).max(1) as f32);
            let ramp = (d0 + MAX_GRADE * s).min(d1 + MAX_GRADE * (total - s));
            flat.min(ramp).max(g + MIN_OVER_GROUND_M)
        })
        .collect()
}

/// Terrain and deck-surface elevations (absolute meters) at the deck's evenly spaced stations, or
/// `None` when the span is too short or carries no terrain profile.
pub(super) fn deck_profile_abs(br: &BridgeSpec, total: f32) -> Option<(Vec<f32>, Vec<f32>)> {
    if total < MIN_SPAN_M {
        return None;
    }
    let steps = ((total / SAMPLE_SPACING_M).ceil() as usize).clamp(6, 600);
    let ground_abs: Vec<f32> = (0..=steps)
        .map(|i| br.ground_at((i as f32) / (steps as f32)))
        .collect::<Option<_>>()?;
    let stack_m = super::deck::deepest_drop_m(br);
    let deck_abs = deck_elevations(&ground_abs, total, stack_m);
    Some((ground_abs, deck_abs))
}

/// Builds the terrain-aware deck plan for a footprint-derived bridge, or `None` when degenerate.
pub(super) fn build_plan(br: &BridgeSpec, pts: &[Vec3], origin_alt: f32) -> Option<Plan> {
    let (cum, total) = super::polyline_lengths(pts);
    let (ground_abs, deck_abs) = deck_profile_abs(br, total)?;
    let steps = ground_abs.len().saturating_sub(1).max(1);
    let stations: Vec<f32> = (0..=steps)
        .map(|i| total * (i as f32) / (steps as f32))
        .collect();
    let xz: Vec<Vec3> = stations
        .iter()
        .map(|&s| super::interp_polyline(pts, &cum, s))
        .collect();
    let samples = stations
        .iter()
        .zip(&xz)
        .zip(&deck_abs)
        .enumerate()
        .map(|(i, ((&s_m, p), &y))| {
            let prev = xz.get(i.saturating_sub(1)).copied().unwrap_or(*p);
            let next = xz.get(i + 1).copied().unwrap_or(*p);
            let tangent = Vec3::new(next.x - prev.x, 0.0, next.z - prev.z).normalize_or_zero();
            let fwd = if tangent == Vec3::ZERO {
                Vec3::X
            } else {
                tangent
            };
            DeckSample {
                pos: Vec3::new(p.x, y - origin_alt, p.z),
                right: fwd.cross(Vec3::Y).normalize_or_zero(),
                s_m,
            }
        })
        .collect();
    let width = br.deck_width_m.clamp(2.4, 40.0);
    // A footbridge girder is far shallower than a road deck's.
    let min_thick = if width < 5.0 { 0.5 } else { 1.3 };
    Some(Plan {
        samples,
        ground: ground_abs.iter().map(|g| g - origin_alt).collect(),
        total,
        width,
        walk: if width >= SIDEWALK_MIN_DECK_M {
            SIDEWALK_M
        } else {
            0.0
        },
        thick: (0.9 + total * 0.0035).clamp(min_thick, 2.6),
        origin_alt,
        pylon_s: br
            .tower_fractions
            .iter()
            .map(|f| f.clamp(0.0, 1.0) * total)
            .collect(),
        pylon_top_y: (!br.tower_fractions.is_empty() && br.tower_height_m > 0.0)
            .then_some(br.tower_height_m - origin_alt),
    })
}

/// Emits the full generic bridge for `br` using the typology stored in `br.style`.
pub(super) fn append_generic_bridge(
    br: &BridgeSpec,
    pts: &[Vec3],
    origin_alt: f32,
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let Some(plan) = build_plan(br, pts, origin_alt) else {
        return;
    };
    let trim = plan.trim_rgba(br);
    deck::append_deck(&plan, trim, fid, mesh);
    deck::append_lower_decks(br, &plan, trim, fid, mesh);
    let skip = match br.style {
        BridgeStyle::CableStayed => stayed::append_pylons_and_cables(&plan, trim, fid, mesh),
        BridgeStyle::Arch => arch::append_deck_arch(&plan, trim, fid, mesh),
        _ => None,
    };
    piers::append_piers(&plan, skip, trim, fid, mesh);
}
