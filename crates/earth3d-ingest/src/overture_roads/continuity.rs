//! Lane continuity along a street: a piece with no lane evidence of its own takes the layout of
//! the nearest lane-tagged piece of the same named road, class and direction state that it
//! connects to, instead of a class guess.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use earth3d_core::road::polyline_length_m;
use earth3d_core::{LaneLayout, LaneSource, LonLat, RoadClass, RoadSegment};

use crate::osm_lanes::LaneTagIndex;

/// Farthest (metres along the road) a piece may start from the tagged piece it inherits from.
/// Lane counts change along a street, so evidence is only carried over a block or two.
const MAX_REACH_M: f64 = 250.0;

/// Same street, same carriageway kind: name, class and one-way state.
type StreetKey = (u64, RoadClass, bool);
type Node = (i64, i64);

fn node(p: LonLat) -> Node {
    ((p.lon * 1e6).round() as i64, (p.lat * 1e6).round() as i64)
}

fn ends(road: &RoadSegment) -> impl Iterator<Item = Node> {
    [road.points.first(), road.points.last()]
        .into_iter()
        .flatten()
        .map(|p| node(*p))
}

fn street_key(road: &RoadSegment, tags: &LaneTagIndex) -> Option<StreetKey> {
    if !road.class.has_marked_lanes() {
        return None;
    }
    let name = tags.get(road.osm_way_id?)?.name?;
    Some((name, road.class, road.is_oneway))
}

/// What an inheriting piece takes from its donor.
#[derive(Clone, Copy)]
struct Inherited {
    lanes: LaneLayout,
    width_m: f32,
}

/// Gives every class-default piece that connects, within [`MAX_REACH_M`] along pieces of the
/// same street, to a lane-tagged piece the nearest such piece's lanes and width. Where tagged
/// pieces on both sides disagree, each untagged piece follows the nearer one. Returns the
/// number of pieces changed.
pub(super) fn inherit_lanes(roads: &mut [RoadSegment], tags: &LaneTagIndex) -> usize {
    let keys: Vec<Option<StreetKey>> = roads.iter().map(|r| street_key(r, tags)).collect();
    let mut at_node: HashMap<(StreetKey, Node), Vec<usize>> = HashMap::new();
    for (i, road) in roads.iter().enumerate() {
        if let Some(key) = keys.get(i).copied().flatten() {
            for end in ends(road) {
                at_node.entry((key, end)).or_default().push(i);
            }
        }
    }
    // Distance in centimetres keeps the heap totally ordered; fewer lanes win a tie.
    let mut heap: BinaryHeap<Reverse<(u64, u8, usize)>> = BinaryHeap::new();
    let mut given: Vec<Option<Inherited>> = vec![None; roads.len()];
    for (i, road) in roads.iter().enumerate() {
        if road.lanes.is_tagged() && keys.get(i).copied().flatten().is_some() {
            heap.push(Reverse((0, road.lanes.total, i)));
            if let Some(slot) = given.get_mut(i) {
                *slot = Some(Inherited {
                    lanes: road.lanes,
                    width_m: road.width_m,
                });
            }
        }
    }
    let mut changed = 0_usize;
    while let Some(Reverse((dist_cm, _, i))) = heap.pop() {
        let (Some(road), Some(key), Some(from)) = (
            roads.get(i),
            keys.get(i).copied().flatten(),
            given.get(i).copied().flatten(),
        ) else {
            continue;
        };
        if dist_cm as f64 > MAX_REACH_M * 100.0 {
            continue;
        }
        let neighbours: Vec<usize> = ends(road)
            .filter_map(|end| at_node.get(&(key, end)))
            .flatten()
            .copied()
            .collect();
        for j in neighbours {
            let Some(next) = roads.get(j) else { continue };
            let open = next.lanes.source == LaneSource::ClassDefault
                && given.get(j).is_some_and(Option::is_none);
            if !open {
                continue;
            }
            if let Some(slot) = given.get_mut(j) {
                *slot = Some(from);
            }
            let len_cm = (polyline_length_m(&next.points) * 100.0) as u64;
            heap.push(Reverse((
                dist_cm.saturating_add(len_cm),
                from.lanes.total,
                j,
            )));
            changed = changed.wrapping_add(1);
        }
    }
    for (road, inherited) in roads.iter_mut().zip(given) {
        if let Some(from) = inherited.filter(|_| road.lanes.source == LaneSource::ClassDefault) {
            road.lanes = LaneLayout {
                source: LaneSource::Continuity,
                ..from.lanes
            };
            road.width_m = from.width_m;
        }
    }
    changed
}

#[cfg(test)]
mod tests;
