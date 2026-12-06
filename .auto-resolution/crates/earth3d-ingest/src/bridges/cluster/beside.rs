//! Whether one group of deck ways lies on the deck of another.

use std::collections::BTreeMap;

use super::{
    Item, MAIN_SPAN_FRACTION, base_name, densify, dist_to_polyline, group_points, name_of,
};
use crate::bridges::axis::Axis;
use crate::bridges::osm::MIN_SPAN_M;
use crate::bridges::typology::class_width_m;

/// Ways whose edges lie further apart than this are not on one deck.
const BESIDE_GAP_M: f64 = 6.0;
/// The share of a group's main span that must run beside the other group: a ramp peeling off,
/// or a structure carrying on from the end of another, lies beside it for less.
const BESIDE_SHARE: f64 = 0.5;

/// Whether two decks drawn for the groups `a` and `b` would lie in each other: most ways of
/// both carry one name, both are long enough to be drawn, and the main span of one runs on the
/// deck of the other. A line running onto a bridge named otherwise is not that bridge, however
/// many of its ways the two share a name through.
pub(super) fn decks_coincide(items: &[Item<'_>], a: &[usize], b: &[usize]) -> bool {
    let drawn = |g: &[usize]| {
        let span = Axis::fit(&group_points(items, g)).map_or(0.0, |ax| ax.length());
        span >= MIN_SPAN_M
    };
    let (name_a, name_b) = (main_name(items, a), main_name(items, b));
    name_a.is_some()
        && name_a == name_b
        && drawn(a)
        && drawn(b)
        && (lies_beside(items, a, b) || lies_beside(items, b, a))
}

/// The name most deck ways of the group `g` carry, the first in order among equals.
fn main_name(items: &[Item<'_>], g: &[usize]) -> Option<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let decks = g.iter().filter_map(|&i| items.get(i));
    for name in decks.filter(|it| !it.is_outline).filter_map(name_of) {
        let slot = counts.entry(base_name(name)).or_insert(0);
        *slot = slot.wrapping_add(1);
    }
    let most = counts.values().copied().max()?;
    counts
        .into_iter()
        .find(|(_, n)| *n == most)
        .map(|(name, _)| name)
}

/// Whether the main-span ways of the group `a` lie edge to edge within [`BESIDE_GAP_M`] of
/// deck ways of the group `b` on their own `layer`, along [`BESIDE_SHARE`] of their length.
fn lies_beside(items: &[Item<'_>], a: &[usize], b: &[usize]) -> bool {
    let decks = |g: &[usize]| -> Vec<&Item<'_>> {
        let members = g.iter().filter_map(|&i| items.get(i));
        members.filter(|it| !it.is_outline).collect()
    };
    let (mine, theirs) = (decks(a), decks(b));
    let run = |it: &&Item<'_>| it.dir_len.map_or(0.0, |d| d.1);
    let longest = mine.iter().map(run).fold(0.0, f64::max);
    let (mut hits, mut all) = (0_usize, 0_usize);
    for it in mine
        .iter()
        .filter(|it| run(it) >= MAIN_SPAN_FRACTION * longest)
    {
        let half = 0.5 * f64::from(class_width_m(it.way));
        let on_level: Vec<(&Item<'_>, f64)> = theirs
            .iter()
            .filter(|m| layer_of(m) == layer_of(it))
            .map(|m| {
                (
                    *m,
                    half + 0.5 * f64::from(class_width_m(m.way)) + BESIDE_GAP_M,
                )
            })
            .collect();
        let line = densify(&it.xy);
        let beside = |p: &&(f64, f64)| {
            let mut near = on_level.iter();
            near.any(|(m, reach)| dist_to_polyline(**p, &m.xy) <= *reach)
        };
        hits += line.iter().filter(beside).count();
        all += line.len();
    }
    all > 0 && hits as f64 >= BESIDE_SHARE * all as f64
}

fn layer_of(item: &Item<'_>) -> i32 {
    let layer = item.way.tag("layer");
    layer.and_then(|l| l.trim().parse().ok()).unwrap_or(0)
}
