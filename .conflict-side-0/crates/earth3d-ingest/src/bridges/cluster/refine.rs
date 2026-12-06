//! Splits a chain of bridge ways into the straight structures along it.

use super::{Item, REFINE_LATERAL_M, min_gap_m, related};

const REFINE_MAX_DEG: f64 = 30.0;

/// Splits a chain-merged group into straight structures: members must run within
/// [`REFINE_MAX_DEG`] of the longest way and within [`REFINE_LATERAL_M`] of its line, and reach
/// it through members that do; the rest are refined again on their own. The line has no ends,
/// so without the reach a bridge that merely lies on its prolongation, chained in through ways
/// heading elsewhere, would stretch the structure across the ground between them.
pub(super) fn refine(items: &[Item<'_>], group: Vec<usize>) -> Vec<Vec<usize>> {
    let outlines: Vec<usize> = group
        .iter()
        .copied()
        .filter(|&i| items.get(i).is_some_and(|it| it.is_outline))
        .collect();
    refine_on(items, group, &outlines)
}

/// [`refine`] of `group`, a part of the chain-merged group whose rings are `outlines`.
fn refine_on(items: &[Item<'_>], group: Vec<usize>, outlines: &[usize]) -> Vec<Vec<usize>> {
    let seed_index = group
        .iter()
        .filter_map(|&i| items.get(i).and_then(|it| Some((i, it.dir_len?))))
        .max_by(|a, b| a.1.1.total_cmp(&b.1.1))
        .map(|(i, _)| i);
    let seed = seed_index
        .and_then(|i| items.get(i))
        .and_then(|s| Some((s.axis?, s.dir_len?.0)));
    let (Some(seed_index), Some((seed_axis, seed_angle))) = (seed_index, seed) else {
        return vec![group];
    };
    let (aligned, mut rest): (Vec<usize>, Vec<usize>) = group.into_iter().partition(|&i| {
        items.get(i).is_some_and(|it| match (it.axis, it.dir_len) {
            (Some(a), Some((ang, _))) => {
                let turn = (ang - seed_angle).abs();
                let mid = a.to_xy(0.5 * (a.u0 + a.u1), a.v_mid);
                turn.min(180.0 - turn) <= REFINE_MAX_DEG
                    && seed_axis.lateral_m(mid) <= REFINE_LATERAL_M
            }
            _ => it.is_outline,
        })
    });
    let (keep, apart) = reached_from(items, seed_index, aligned, outlines);
    rest.extend(apart);
    let mut out = vec![keep];
    if !rest.is_empty() {
        out.extend(refine_on(items, rest, outlines));
    }
    out
}

/// Splits `members` into those lying within [`REFINE_LATERAL_M`] of the member `seed` or of
/// one another in a chain from it, and the others: a structure reaches as far along its line
/// as it does to the side. Two decks on one of `outlines` reach each other whichever way the
/// ring itself is taken to head.
fn reached_from(
    items: &[Item<'_>],
    seed: usize,
    members: Vec<usize>,
    outlines: &[usize],
) -> (Vec<usize>, Vec<usize>) {
    let linked = |i: usize, j: usize| {
        let (Some(a), Some(b)) = (items.get(i), items.get(j)) else {
            return false;
        };
        let on = |o: &usize| {
            items
                .get(*o)
                .is_some_and(|o| related(a, o) && related(b, o))
        };
        min_gap_m(&a.xy, &b.xy) <= REFINE_LATERAL_M || related(a, b) || outlines.iter().any(on)
    };
    let mut reached: Vec<usize> = vec![seed];
    let mut pending = vec![seed];
    while let Some(i) = pending.pop() {
        for &j in &members {
            if !reached.contains(&j) && linked(i, j) {
                reached.push(j);
                pending.push(j);
            }
        }
    }
    members.into_iter().partition(|i| reached.contains(i))
}
