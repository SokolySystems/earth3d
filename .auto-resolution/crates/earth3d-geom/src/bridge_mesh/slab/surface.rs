//! Carried centrelines of a slab deck in tile metres, and the deck and terrain heights read
//! from them anywhere on the footprint.

use glam::Vec2;

use crate::road_mesh::MITRE_LIMIT;

/// Reach beyond a strip edge within which a point still counts as under that way.
const COVER_SLACK_M: f32 = 0.05;

/// One carried way: plan position `(east, north)`, deck surface and terrain per vertex, with
/// heights relative to the tile origin.
pub(super) struct Line {
    pub pts: Vec<Vec2>,
    pub surface: Vec<f32>,
    pub ground: Vec<f32>,
    /// Half the width of the slab strip under the way: its ribbon plus the edge margin.
    pub half: f32,
    lo: Vec2,
    hi: Vec2,
}

pub(super) struct Probe {
    /// Distance from the centreline.
    pub dist: f32,
    pub surface: f32,
    pub ground: f32,
    /// Unit direction of travel there.
    pub travel: Vec2,
}

impl Line {
    pub(super) fn new(pts: Vec<Vec2>, surface: Vec<f32>, ground: Vec<f32>, half: f32) -> Self {
        let lo = pts.iter().fold(Vec2::INFINITY, |a, p| a.min(*p));
        let hi = pts.iter().fold(Vec2::NEG_INFINITY, |a, p| a.max(*p));
        Self {
            pts,
            surface,
            ground,
            half,
            lo,
            hi,
        }
    }

    pub(super) fn length(&self) -> f32 {
        self.pts
            .windows(2)
            .filter_map(|w| Some(w.first()?.distance(*w.get(1)?)))
            .sum()
    }

    fn may_cover(&self, p: Vec2) -> bool {
        let pad = Vec2::splat(self.half + COVER_SLACK_M);
        p.cmpge(self.lo - pad).all() && p.cmple(self.hi + pad).all()
    }

    /// Heights at the centreline point nearest to `p`.
    pub(super) fn probe(&self, p: Vec2) -> Option<Probe> {
        let mut best: Option<Probe> = None;
        for (i, pair) in self.pts.windows(2).enumerate() {
            let [a, b] = pair else { continue };
            let d = *b - *a;
            let len2 = d.length_squared();
            let t = if len2 > 0.0 {
                ((p - *a).dot(d) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let dist = (*a + d * t).distance(p);
            if best.as_ref().is_some_and(|b| b.dist <= dist) {
                continue;
            }
            let lerp = |v: &[f32]| match (v.get(i), v.get(i + 1)) {
                (Some(x), Some(y)) => x + (y - x) * t,
                _ => 0.0,
            };
            best = Some(Probe {
                dist,
                surface: lerp(&self.surface),
                ground: lerp(&self.ground),
                travel: d.normalize_or_zero(),
            });
        }
        best
    }

    /// Unit direction of travel at vertex `i`.
    pub(super) fn tangent(&self, i: usize) -> Vec2 {
        let at = |k: usize| self.pts.get(k).copied();
        let here = at(i).unwrap_or(Vec2::ZERO);
        let back = i.checked_sub(1).and_then(at).map(|p| here - p);
        let ahead = at(i + 1).map(|p| p - here);
        let unit = |v: Option<Vec2>| v.map(Vec2::normalize_or_zero).unwrap_or(Vec2::ZERO);
        let sum = unit(back) + unit(ahead);
        if sum.length_squared() > 1e-6 {
            sum.normalize()
        } else {
            unit(ahead.or(back))
        }
    }

    /// Left and right strip edge at vertex `i`, mitred where the way bends.
    pub(super) fn edges(&self, i: usize) -> Option<(Vec2, Vec2)> {
        let here = *self.pts.get(i)?;
        let t = self.tangent(i);
        let right = Vec2::new(t.y, -t.x);
        let ahead = self
            .pts
            .get(i + 1)
            .map_or(t, |p| (*p - here).normalize_or_zero());
        let cos_half = t.dot(ahead).abs().max(1.0 / MITRE_LIMIT);
        let reach = right * (self.half / cos_half);
        Some((here - reach, here + reach))
    }
}

/// Deck and terrain heights of a slab at any plan position.
pub(super) struct Surface<'a> {
    pub lines: &'a [Line],
}

impl Surface<'_> {
    /// Deck surface at `p`: the lowest of the ways whose strip covers it, so a slab vertex is
    /// never above a ribbon riding there; outside every strip, the nearest way's.
    pub(super) fn deck_at(&self, p: Vec2) -> f32 {
        let covering = self
            .lines
            .iter()
            .filter(|l| l.may_cover(p))
            .filter_map(|l| Some((l, l.probe(p)?)))
            .filter(|(l, probe)| probe.dist <= l.half + COVER_SLACK_M)
            .map(|(_, probe)| probe.surface)
            .reduce(f32::min);
        covering
            .or_else(|| self.nearest(p).map(|probe| probe.surface))
            .unwrap_or(0.0)
    }

    /// Terrain height under `p`, read from the way nearest to it.
    pub(super) fn ground_at(&self, p: Vec2) -> f32 {
        self.nearest(p).map_or(0.0, |probe| probe.ground)
    }

    /// Direction of travel of the way nearest to `p`.
    pub(super) fn travel_at(&self, p: Vec2) -> Option<Vec2> {
        self.nearest(p).map(|probe| probe.travel)
    }

    fn nearest(&self, p: Vec2) -> Option<Probe> {
        self.lines
            .iter()
            .filter_map(|l| Some((l.half, l.probe(p)?)))
            .min_by(|a, b| (a.1.dist - a.0).total_cmp(&(b.1.dist - b.0)))
            .map(|(_, probe)| probe)
    }
}
