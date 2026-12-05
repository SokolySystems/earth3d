//! Groups OSM deck ways and `man_made=bridge` outlines that belong to one physical bridge.

use std::collections::HashMap;

use super::axis::Axis;
use crate::local_frame::LocalFrame;
use crate::osm_infra::OsmWay;

mod typed_extent;

/// Parallel carriageways of one bridge sit closer than this.
const SAME_NAME_GAP_M: f64 = 40.0;
/// A deck vertex this close to an outline ring still counts as on the bridge.
const OUTLINE_SNAP_M: f64 = 5.0;
/// Differently named decks this close and parallel are carriageway and rail of one structure.
const REFINE_MAX_DEG: f64 = 30.0;
const REFINE_LATERAL_M: f64 = 60.0;
const MERGE_MAX_DEG: f64 = 65.0;
const MERGE_MAX_LEN_M: f64 = 2500.0;
const MERGE_MAX_WIDTH_M: f64 = 120.0;
const DENSIFY_STEP_M: f64 = 10.0;
const CENTRAL_MARGIN: f64 = 0.2;
/// Ways at least this fraction of a group's longest way count as its main span.
pub(super) const MAIN_SPAN_FRACTION: f64 = 0.4;
const CONTINUE_MAX_DEG: f64 = 25.0;
const PARALLEL_GAP_M: f64 = 25.0;
const PARALLEL_MAX_DEG: f64 = 15.0;
const PARALLEL_MIN_LEN_M: f64 = 100.0;
const UNNAMED_GAP_M: f64 = 15.0;
const UNNAMED_MIN_LEN_M: f64 = 60.0;

/// A way prepared for clustering.
pub(super) struct Item<'a> {
    pub way: &'a OsmWay,
    pub is_outline: bool,
    pub xy: Vec<(f64, f64)>,
    /// Fitted direction and length; `None` for degenerate ways.
    pub dir_len: Option<(f64, f64)>,
    /// Fitted axis of this way alone.
    pub axis: Option<Axis>,
}

impl<'a> Item<'a> {
    pub(super) fn new(way: &'a OsmWay, is_outline: bool, frame: &LocalFrame) -> Self {
        let xy: Vec<(f64, f64)> = way.geom.iter().map(|&p| frame.to_xy(p)).collect();
        let axis = Axis::fit(&xy);
        let dir_len = axis.map(|a| (a.angle_deg(), a.length()));
        Self {
            way,
            is_outline,
            xy,
            dir_len,
            axis,
        }
    }
}

struct Dsu(Vec<usize>);

impl Dsu {
    fn find(&mut self, i: usize) -> usize {
        let mut root = i;
        while let Some(&p) = self.0.get(root) {
            if p == root {
                break;
            }
            root = p;
        }
        let mut cur = i;
        while let Some(&p) = self.0.get(cur) {
            if p == root {
                break;
            }
            if let Some(slot) = self.0.get_mut(cur) {
                *slot = root;
            }
            cur = p;
        }
        root
    }

    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if let Some(slot) = self.0.get_mut(ra) {
            *slot = rb;
        }
    }
}

/// Partitions `items` into bridges; each returned group lists item indices.
pub(super) fn cluster(items: &[Item<'_>]) -> Vec<Vec<usize>> {
    let all: Vec<usize> = (0..items.len()).collect();
    let mut out = typed_extent::bound(items, cluster_of(items, &all));
    out.sort_by_key(|g| g.first().copied());
    out
}

/// Partitions the items `subset`, listed in ascending order, into structures.
fn cluster_of(items: &[Item<'_>], subset: &[usize]) -> Vec<Vec<usize>> {
    let mut dsu = Dsu((0..items.len()).collect());
    union_shared_nodes(items, subset, &mut dsu);
    for (k, &i) in subset.iter().enumerate() {
        for &j in subset.iter().skip(k + 1) {
            if let (Some(a), Some(b)) = (items.get(i), items.get(j))
                && related(a, b)
            {
                dsu.union(i, j);
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for &i in subset {
        let root = dsu.find(i);
        groups.entry(root).or_default().push(i);
    }
    // Merging below takes the first pair that fits, so the groups go in input order rather
    // than the map's: the same ways always make the same bridges.
    let mut groups: Vec<Vec<usize>> = groups.into_values().collect();
    groups.sort_by_key(|g| g.first().copied());
    let refined = groups.into_iter().flat_map(|g| refine(items, g)).collect();
    merge_same_structure(items, refined)
}

/// Re-joins pieces of one named structure that refinement split at a bend (approach ramps, tram or
/// cycle ways): same dominant name, close, similar heading, and the union still a straight span.
fn merge_same_structure(items: &[Item<'_>], mut groups: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    loop {
        let mut merged = false;
        'search: for i in 0..groups.len() {
            for j in (i + 1)..groups.len() {
                let (Some(a), Some(b)) = (groups.get(i), groups.get(j)) else {
                    continue;
                };
                if should_merge(items, a, b) {
                    let b = groups.remove(j);
                    if let Some(a) = groups.get_mut(i) {
                        a.extend(b);
                    }
                    merged = true;
                    break 'search;
                }
            }
        }
        if !merged {
            return groups;
        }
    }
}

fn group_points(items: &[Item<'_>], g: &[usize]) -> Vec<(f64, f64)> {
    g.iter()
        .filter_map(|&i| items.get(i))
        .filter(|it| !it.is_outline)
        .flat_map(|it| it.xy.iter().copied())
        .collect()
}

fn shared_name(items: &[Item<'_>], a: &[usize], b: &[usize]) -> bool {
    let names = |g: &[usize]| -> Vec<String> {
        g.iter()
            .filter_map(|&i| items.get(i))
            .filter(|it| !it.is_outline)
            .filter_map(|it| name_of(it).map(base_name))
            .collect()
    };
    let nb = names(b);
    names(a).iter().any(|n| nb.contains(n))
}

/// Level and direction qualifiers that distinguish decks of one structure, not different bridges.
const DECK_QUALIFIERS: [&str; 12] = [
    "upper",
    "lower",
    "level",
    "deck",
    "eastbound",
    "westbound",
    "northbound",
    "southbound",
    "inbound",
    "outbound",
    "1",
    "2",
];

/// Lower-cased name without trailing deck qualifiers ("X Bridge Upper Level" -> "x bridge").
fn base_name(name: &str) -> String {
    let lower = name.to_lowercase();
    let mut words: Vec<&str> = lower.split_whitespace().collect();
    while words.len() > 1 && words.last().is_some_and(|w| DECK_QUALIFIERS.contains(w)) {
        words.pop();
    }
    words.join(" ")
}

fn should_merge(items: &[Item<'_>], a: &[usize], b: &[usize]) -> bool {
    if !shared_name(items, a, b) {
        return false;
    }
    let (pa, pb) = (group_points(items, a), group_points(items, b));
    let (Some(axa), Some(axb)) = (Axis::fit(&pa), Axis::fit(&pb)) else {
        return false;
    };
    let turn = (axa.angle_deg() - axb.angle_deg()).abs();
    if turn.min(180.0 - turn) > MERGE_MAX_DEG || min_gap_m(&pa, &pb) > SAME_NAME_GAP_M {
        return false;
    }
    let all: Vec<(f64, f64)> = pa.into_iter().chain(pb).collect();
    let main_span: Vec<(f64, f64)> = main_span_points(items, a)
        .into_iter()
        .chain(main_span_points(items, b))
        .collect();
    Axis::fit(&all).is_some_and(|ax| ax.length() <= MERGE_MAX_LEN_M)
        && central_width_m(&main_span) <= MERGE_MAX_WIDTH_M
}

/// Lateral extent over the central part of the span, where decks run side by side; bent
/// approaches at the ends do not count towards the width of the bridge.
pub(super) fn central_width_m(points: &[(f64, f64)]) -> f64 {
    let Some(ax) = Axis::fit(points) else {
        return 0.0;
    };
    let (lo, hi) = (
        ax.u0 + CENTRAL_MARGIN * ax.length(),
        ax.u1 - CENTRAL_MARGIN * ax.length(),
    );
    let (mut v0, mut v1) = (f64::INFINITY, f64::NEG_INFINITY);
    for &p in points {
        let (u, v) = ax.to_uv(p);
        if u >= lo && u <= hi {
            v0 = v0.min(v);
            v1 = v1.max(v);
        }
    }
    if v1 >= v0 { v1 - v0 } else { 0.0 }
}

/// Vertices of the ways that carry the span. Short approach stubs and ramps leaving at an angle
/// would otherwise make a plain double-deck structure look wider than any bridge.
fn main_span_points(items: &[Item<'_>], g: &[usize]) -> Vec<(f64, f64)> {
    let members: Vec<&Item<'_>> = g
        .iter()
        .filter_map(|&i| items.get(i))
        .filter(|it| !it.is_outline)
        .collect();
    let longest = members
        .iter()
        .filter_map(|it| it.dir_len.map(|d| d.1))
        .fold(0.0, f64::max);
    members
        .iter()
        .filter(|it| {
            it.dir_len
                .is_some_and(|d| d.1 >= MAIN_SPAN_FRACTION * longest)
        })
        .flat_map(|it| densify(&it.xy))
        .collect()
}

fn densify(line: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for w in line.windows(2) {
        let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
            continue;
        };
        let n = ((b.0 - a.0).hypot(b.1 - a.1) / DENSIFY_STEP_M)
            .ceil()
            .max(1.0) as usize;
        for k in 0..n {
            let t = k as f64 / n as f64;
            out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
    }
    out.extend(line.last().copied());
    out
}

/// Splits a chain-merged group into straight structures: members must run within
/// `REFINE_MAX_DEG` of the longest way and within `REFINE_LATERAL_M` of its line, and reach it
/// through members that do; the rest are refined again on their own. The line has no ends, so
/// without the reach a bridge that merely lies on its prolongation, chained in through ways
/// heading elsewhere, would stretch the structure across the ground between them.
fn refine(items: &[Item<'_>], group: Vec<usize>) -> Vec<Vec<usize>> {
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

fn union_shared_nodes(items: &[Item<'_>], subset: &[usize], dsu: &mut Dsu) {
    let mut at_node: HashMap<i64, Vec<usize>> = HashMap::new();
    let members = subset.iter().filter_map(|&i| Some((i, items.get(i)?)));
    for (i, item) in members.filter(|(_, it)| !it.is_outline) {
        for &n in &item.way.nodes {
            at_node.entry(n).or_default().push(i);
        }
    }
    for group in at_node.values() {
        for (k, &i) in group.iter().enumerate() {
            for &j in group.iter().skip(k + 1) {
                if let (Some(a), Some(b)) = (items.get(i), items.get(j))
                    && continues(a, b)
                {
                    dsu.union(i, j);
                }
            }
        }
    }
}

/// Ways meeting at a node are one structure only when they continue each other: compatible names
/// and nearly the same heading. Ramps and cross streets that merely touch stay separate.
fn continues(a: &Item<'_>, b: &Item<'_>) -> bool {
    let names_ok = match (name_of(a), name_of(b)) {
        (Some(x), Some(y)) => x == y,
        (None, None) => true,
        _ => false,
    };
    let (Some((da, _)), Some((db, _))) = (a.dir_len, b.dir_len) else {
        return false;
    };
    let turn = (da - db).abs();
    names_ok && turn.min(180.0 - turn) <= CONTINUE_MAX_DEG
}

fn related(a: &Item<'_>, b: &Item<'_>) -> bool {
    match (a.is_outline, b.is_outline) {
        (false, false) => decks_related(a, b),
        (true, false) => deck_on_outline(&b.xy, &a.xy),
        (false, true) => deck_on_outline(&a.xy, &b.xy),
        (true, true) => false,
    }
}

fn name_of<'a>(item: &'a Item<'_>) -> Option<&'a str> {
    item.way.tag("name").filter(|n| !n.is_empty())
}

/// Same-named decks join across carriageway gaps; differently named or unnamed decks join only when
/// they run parallel and close together (rail beside a roadway, unlabelled carriageways).
fn decks_related(a: &Item<'_>, b: &Item<'_>) -> bool {
    let gap = min_gap_m(&a.xy, &b.xy);
    if same_name(a, b) {
        return gap <= SAME_NAME_GAP_M;
    }
    let (max_gap, min_len) = if name_of(a).is_some() && name_of(b).is_some() {
        (PARALLEL_GAP_M, PARALLEL_MIN_LEN_M)
    } else {
        (UNNAMED_GAP_M, UNNAMED_MIN_LEN_M)
    };
    let (Some((da, la)), Some((db, lb))) = (a.dir_len, b.dir_len) else {
        return false;
    };
    let turn = (da - db).abs();
    let turn = turn.min(180.0 - turn);
    gap <= max_gap && turn <= PARALLEL_MAX_DEG && la >= min_len && lb >= min_len
}

fn same_name(a: &Item<'_>, b: &Item<'_>) -> bool {
    matches!((a.way.tag("name"), b.way.tag("name")), (Some(x), Some(y)) if !x.is_empty() && x == y)
}

fn deck_on_outline(deck: &[(f64, f64)], ring: &[(f64, f64)]) -> bool {
    deck.iter()
        .any(|&p| point_in_ring(p, ring) || dist_to_polyline(p, ring) <= OUTLINE_SNAP_M)
}

/// Smallest vertex-to-polyline distance between two polylines, in both directions.
pub(super) fn min_gap_m(a: &[(f64, f64)], b: &[(f64, f64)]) -> f64 {
    let ab = a.iter().map(|&p| dist_to_polyline(p, b));
    let ba = b.iter().map(|&p| dist_to_polyline(p, a));
    ab.chain(ba).fold(f64::INFINITY, f64::min)
}

/// Distance from `p` to the nearest point of `line`; infinite for a line without a segment.
pub(super) fn dist_to_polyline(p: (f64, f64), line: &[(f64, f64)]) -> f64 {
    line.windows(2)
        .filter_map(|w| Some(dist_to_segment(p, *w.first()?, *w.get(1)?)))
        .fold(f64::INFINITY, f64::min)
}

fn dist_to_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 < 1e-9 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    (p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy))
}

/// Even-odd point-in-polygon test; open rings are treated as closed.
pub(super) fn point_in_ring(p: (f64, f64), ring: &[(f64, f64)]) -> bool {
    let mut inside = false;
    let n = ring.len();
    for i in 0..n {
        let (Some(&(xi, yi)), Some(&(xj, yj))) = (ring.get(i), ring.get((i + n - 1) % n.max(1)))
        else {
            continue;
        };
        if (yi > p.1) != (yj > p.1) && p.0 < (xj - xi) * (p.1 - yi) / (yj - yi) + xi {
            inside = !inside;
        }
    }
    inside
}
