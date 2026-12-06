//! Bounds a declared structural form to the part of a chained group the declaration covers.
//!
//! A line of bridge ways chains through every structure it runs over, and the mapper declares
//! a truss, arch or cable form on one of them: on the outline of that structure, or on its own
//! deck ways. The form holds for the ways on that footprint and for the ways the mapper ties to
//! it by the bridge's name or by an outline of their own; the rest of the chain is whatever
//! carries the line before and after, and becomes structures of its own.

use super::{
    Item, OUTLINE_SNAP_M, REFINE_LATERAL_M, base_name, cluster_of, densify, dist_to_polyline,
    min_gap_m, name_of, point_in_ring, related,
};
use crate::bridges::typology::declares_form;

/// A way lies on a footprint when at least this share of its length does: a way that merely
/// ends on it, or passes over it on a longer course, does not.
const ON_FOOTPRINT_SHARE: f64 = 0.5;

/// Splits every group in which a form is declared into the structure of that form and the
/// structures of the ways the declaration does not cover.
pub(super) fn bound(items: &[Item<'_>], groups: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    groups
        .into_iter()
        .flat_map(|g| bound_one(items, g))
        .collect()
}

fn bound_one(items: &[Item<'_>], group: Vec<usize>) -> Vec<Vec<usize>> {
    let members = |outline: bool| {
        let of_kind = group.iter().copied();
        of_kind.filter(move |&i| items.get(i).is_some_and(|it| it.is_outline == outline))
    };
    let declaring: Vec<&Item<'_>> = group
        .iter()
        .filter_map(|&i| items.get(i))
        .filter(|it| declares_form(it.way))
        .collect();
    if declaring.is_empty() {
        return vec![group];
    }
    let footprint = Footprint::of(items, &group, &declaring);
    let (mut typed, mut rest): (Vec<usize>, Vec<usize>) = members(false).partition(|&i| {
        items
            .get(i)
            .is_some_and(|it| declares_form(it.way) || footprint.covers(it))
    });
    if rest.is_empty() {
        return vec![group];
    }
    // An outline goes with the decks lying on it; the declaring ones stay with the form.
    for r in members(true) {
        let Some(ring) = items.get(r) else { continue };
        let carries = |decks: &[usize]| {
            let mut on = decks.iter().filter_map(|&d| items.get(d));
            on.any(|deck| related(ring, deck))
        };
        if declares_form(ring.way) || carries(&typed) || !carries(&rest) {
            typed.push(r);
        } else {
            rest.push(r);
        }
    }
    typed.sort_unstable();
    rest.sort_unstable();
    // The banks either side of the form no longer reach each other through it, so they are
    // grouped afresh.
    let mut out = reaching(items, typed);
    out.extend(cluster_of(items, &rest));
    out
}

/// Splits `typed` into the parts whose members reach one another without the rest of the
/// chain: two forms declared far apart along one line are two structures, and an outline left
/// without a deck stands alone.
fn reaching(items: &[Item<'_>], typed: Vec<usize>) -> Vec<Vec<usize>> {
    let linked = |i: usize, j: usize| {
        let (Some(a), Some(b)) = (items.get(i), items.get(j)) else {
            return false;
        };
        let near = !a.is_outline && !b.is_outline && min_gap_m(&a.xy, &b.xy) <= REFINE_LATERAL_M;
        near || related(a, b)
    };
    let mut parts: Vec<Vec<usize>> = Vec::new();
    let mut left = typed;
    while let Some(&seed) = left.first() {
        let mut part = vec![seed];
        let mut pending = vec![seed];
        while let Some(i) = pending.pop() {
            for &j in &left {
                if !part.contains(&j) && linked(i, j) {
                    part.push(j);
                    pending.push(j);
                }
            }
        }
        part.sort_unstable();
        left.retain(|i| !part.contains(i));
        parts.push(part);
    }
    parts
}

/// What the declarations of one group cover.
struct Footprint<'a> {
    /// Outlines declaring the form.
    rings: Vec<&'a Item<'a>>,
    /// Deck ways declaring the form.
    decks: Vec<&'a Item<'a>>,
    /// Outlines of the group that declare nothing.
    other_rings: Vec<&'a Item<'a>>,
    /// Names the declaring elements give the bridge.
    names: Vec<String>,
}

impl<'a> Footprint<'a> {
    fn of(items: &'a [Item<'a>], group: &[usize], declaring: &[&'a Item<'a>]) -> Self {
        let (rings, decks) = declaring.iter().copied().partition(|it| it.is_outline);
        // An outline is named for the structure; a deck way's own name is that of the road or
        // line running on over it.
        let named = |it: &&Item<'_>| {
            let own = name_of(it).filter(|_| it.is_outline);
            let names = [own, bridge_name(it)].into_iter().flatten();
            names.map(base_name).collect::<Vec<_>>()
        };
        let mut names: Vec<String> = declaring.iter().flat_map(named).collect();
        names.sort();
        names.dedup();
        Self {
            rings,
            decks,
            other_rings: group
                .iter()
                .filter_map(|&i| items.get(i))
                .filter(|it| it.is_outline && !declares_form(it.way))
                .collect(),
            names,
        }
    }

    /// Whether the deck way `it` is part of the declared structure: on a declaring outline,
    /// beside a declaring deck way, named for the bridge, or on another outline of the group.
    fn covers(&self, it: &Item<'_>) -> bool {
        let line = densify(&it.xy);
        let share = |on: &dyn Fn((f64, f64)) -> bool| {
            let hits = line.iter().filter(|&&p| on(p)).count();
            hits as f64 >= ON_FOOTPRINT_SHARE * line.len() as f64
        };
        let on_ring = |rings: &[&Item<'_>], p: (f64, f64)| {
            let mut rings = rings.iter();
            rings.any(|r| point_in_ring(p, &r.xy) || dist_to_polyline(p, &r.xy) <= OUTLINE_SNAP_M)
        };
        let beside = |p: (f64, f64)| {
            self.decks.iter().filter_map(|d| d.axis).any(|ax| {
                let (u, _) = ax.to_uv(p);
                ax.u0 <= u && u <= ax.u1 && ax.lateral_m(p) <= REFINE_LATERAL_M
            })
        };
        share(&|p| on_ring(&self.rings, p))
            || share(&beside)
            || self.names_it(it)
            || share(&|p| on_ring(&self.other_rings, p))
    }

    /// Whether `it` carries a name of the bridge, alone or ahead of a qualifier ("X Bridge
    /// Promenade" on "X Bridge").
    fn names_it(&self, it: &Item<'_>) -> bool {
        let mut carried = [name_of(it), bridge_name(it)].into_iter().flatten();
        carried.any(|n| {
            let n = base_name(n);
            self.names.iter().any(|b| {
                n.strip_prefix(b.as_str())
                    .is_some_and(|tail| tail.is_empty() || tail.starts_with(' '))
            })
        })
    }
}

fn bridge_name<'a>(it: &'a Item<'_>) -> Option<&'a str> {
    it.way.tag("bridge:name").filter(|n| !n.is_empty())
}
