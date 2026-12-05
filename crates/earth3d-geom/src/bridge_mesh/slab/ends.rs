//! Staggered deck ends: where one carried way leaves the deck short of the way beside it, its
//! road runs on along the bank next to the rest of the deck, and that side of the deck is as
//! open as the end itself.

use glam::Vec2;

use super::surface::Line;
use crate::road_mesh::DECK_GAP_M;

/// Longest stagger between the ends of two neighbouring ways that still is one deck end; a
/// neighbour ending further on is a different span.
const STAGGER_MAX_M: f32 = 12.0;
/// Staggers shorter than this leave nothing to open.
const STAGGER_MIN_M: f32 = 0.2;
/// Two way ends face the same bank when their outward directions agree this closely.
const ALONGSIDE_COS: f32 = 0.8;
/// Slack around the stretch, so a rail piece on its rim is caught.
const RIM_M: f32 = 0.5;

/// The bank stretch a way ending short runs on along, beside the neighbour that stays on the
/// deck.
pub(super) struct OpenEnd {
    at: Vec2,
    out: Vec2,
    reach: f32,
    /// Half the width of the short way's own strip.
    half: f32,
    /// Offset of the neighbour's centreline from the short way's, positive to the left of
    /// `out`.
    across: f32,
}

impl OpenEnd {
    /// Whether `p` lies on the short way's prolongation or between it and the neighbour.
    pub(super) fn contains(&self, p: Vec2) -> bool {
        let d = p - self.at;
        let along = d.dot(self.out);
        let toward = self.out.perp_dot(d) * self.across.signum();
        (-RIM_M..=self.reach + RIM_M).contains(&along)
            && (-self.half..=self.across.abs()).contains(&toward)
    }
}

fn ends(line: &Line) -> [(Vec2, Vec2); 2] {
    let last = line.pts.len().saturating_sub(1);
    [(0, -1.0_f32), (last, 1.0)].map(|(i, sign)| {
        (
            line.pts.get(i).copied().unwrap_or(Vec2::ZERO),
            line.tangent(i) * sign,
        )
    })
}

/// One stretch per pair of a way end and a neighbouring way's end facing the same bank
/// further on. It spans the short way's own width and on to the neighbour's centreline, so
/// the deck edges facing away from the short way keep their rails.
pub(super) fn open_ends(lines: &[Line]) -> Vec<OpenEnd> {
    let mut open = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        for (at, out) in ends(line) {
            let beside = lines
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .flat_map(|(_, other)| ends(other).map(|end| (end, other.half)))
                .filter(|((_, facing), _)| facing.dot(out) >= ALONGSIDE_COS);
            for ((end, _), half) in beside {
                let (reach, across) = ((end - at).dot(out), out.perp_dot(end - at));
                let near = across.abs() <= line.half + half + DECK_GAP_M;
                if near && reach > STAGGER_MIN_M && reach <= STAGGER_MAX_M {
                    open.push(OpenEnd {
                        at,
                        out,
                        reach,
                        half: line.half,
                        across,
                    });
                }
            }
        }
    }
    open
}
