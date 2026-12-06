//! Builds [`BridgeSpec`]s purely from OSM bridge ways, outlines, and mapped supports.
//!
//! No place is named anywhere in this module: every field is derived from the input elements, so
//! the same code serves every city.

mod alignment;
mod assemble;
mod courses;
mod levels;
mod pylon;
mod width;

use earth3d_core::{BridgeMaterial, BridgeSpec, BridgeStyle, GeoBbox};

pub(super) use self::alignment::{Alignment, Lay};
use self::alignment::{lay, strays};
use self::assemble::assemble;
use self::courses::courses;
use self::pylon::infer_pylon;
use self::width::seated_axis;
use super::axis::Axis;
use super::cluster::{Item, cluster};
use super::typology::{
    Declared, Resolved, declared, default_material, parse_material, parse_metres, resolve,
    suspension_for,
};
use crate::local_frame::LocalFrame;
use crate::osm_infra::OsmWay;

/// Shortest structure ingested with an axis, typology and supports of its own; the bridge pieces
/// of shorter crossings are carried by decks built from their road ribbons.
pub(super) const MIN_SPAN_M: f64 = 40.0;
/// Supports may sit this far beyond a bridge's ends or sides.
const SUPPORT_REACH_M: f64 = 30.0;
/// Deck ways of these `bridge=*` values are walkways or pontoons, not structures.
const SKIPPED_BRIDGE_VALUES: [&str; 3] = ["boardwalk", "gangway", "no"];
const SKIPPED_HIGHWAYS: [&str; 4] = ["steps", "elevator", "corridor", "proposed"];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SupportKind {
    Pylon,
    Abutment,
    Other,
}

pub(super) struct Support {
    pub kind: SupportKind,
    pub xy: (f64, f64),
    pub height_m: Option<f32>,
    pub material: Option<BridgeMaterial>,
}

/// A bridge before terrain data decides the remaining dimensions.
pub(super) struct Draft {
    pub spec: BridgeSpec,
    /// `true` when neither tags nor pylons fixed the typology.
    pub needs_terrain: bool,
    /// How a girder deck lies on the carried ways; towers, cables, trusses and arches span the
    /// straight axis.
    pub lay: Lay,
}

/// Derives bridge drafts for every structure in `ways` that intersects `bbox`.
pub(super) fn drafts_from_osm(ways: &[OsmWay], bbox: GeoBbox) -> Vec<Draft> {
    let frame = LocalFrame::new(bbox.center());
    // Grouping and the choices among equals within a group go by position in the list, so
    // the ways are taken in id order: a source is free to return them in any other.
    let mut ways: Vec<&OsmWay> = ways.iter().collect();
    ways.sort_by_key(|w| w.id);
    let items: Vec<Item<'_>> = ways
        .iter()
        .filter_map(|w| match classify(w) {
            WayRole::Deck => Some(Item::new(w, false, &frame)),
            WayRole::Outline => Some(Item::new(w, true, &frame)),
            WayRole::Other => None,
        })
        .collect();
    let supports: Vec<Support> = ways.iter().filter_map(|w| support_of(w, &frame)).collect();
    let groups = cluster(&items);
    let axes: Vec<Option<Axis>> = groups
        .iter()
        .map(|g| {
            let members: Vec<&Item<'_>> = g.iter().filter_map(|&i| items.get(i)).collect();
            Axis::fit(&source_points(&members))
        })
        .collect();
    let mut owned = assign_supports(&axes, supports);
    let mut out = Vec::new();
    for ((group, axis), own) in groups.iter().zip(&axes).zip(owned.drain(..)) {
        let members: Vec<&Item<'_>> = group.iter().filter_map(|&i| items.get(i)).collect();
        let Some(axis) = axis else { continue };
        let built = build_one(&members, own, axis, (&items, &frame));
        let inside = |d: &Draft| d.spec.bbox().is_some_and(|b| b.intersects(&bbox));
        out.extend(built.into_iter().filter(inside));
    }
    out
}

/// Deck vertices decide the axis; outline vertices only when a bridge has no mapped deck.
fn source_points(members: &[&Item<'_>]) -> Vec<(f64, f64)> {
    let decks: Vec<&&Item<'_>> = members.iter().filter(|m| !m.is_outline).collect();
    if decks.is_empty() {
        members.iter().flat_map(|m| m.xy.iter().copied()).collect()
    } else {
        decks.iter().flat_map(|m| m.xy.iter().copied()).collect()
    }
}

/// Gives each support to the bridge whose axis it stands closest to, within the support reach.
fn assign_supports(axes: &[Option<Axis>], supports: Vec<Support>) -> Vec<Vec<Support>> {
    let mut owned: Vec<Vec<Support>> = axes.iter().map(|_| Vec::new()).collect();
    for s in supports {
        let best = axes
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.as_ref().map(|a| (i, support_distance(a, s.xy))))
            .filter(|&(_, d)| d <= SUPPORT_REACH_M + 12.0)
            .min_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((i, _)) = best
            && let Some(bucket) = owned.get_mut(i)
        {
            bucket.push(s);
        }
    }
    owned
}

/// Distance from `xy` to the bridge's centre line segment; towers stand on the centre line.
fn support_distance(axis: &Axis, xy: (f64, f64)) -> f64 {
    let (u, v) = axis.to_uv(xy);
    let du = (axis.u0 - u).max(u - axis.u1).max(0.0);
    du.hypot(v - axis.v_mid)
}

enum WayRole {
    Deck,
    Outline,
    Other,
}

fn classify(w: &OsmWay) -> WayRole {
    if w.tag("man_made") == Some("bridge") {
        return WayRole::Outline;
    }
    let is_deck = (w.tag("highway").is_some() || w.tag("railway").is_some())
        && w.tag("bridge")
            .is_some_and(|b| !SKIPPED_BRIDGE_VALUES.contains(&b))
        && w.tag("highway")
            .is_none_or(|h| !SKIPPED_HIGHWAYS.contains(&h));
    if is_deck {
        WayRole::Deck
    } else {
        WayRole::Other
    }
}

fn support_of(w: &OsmWay, frame: &LocalFrame) -> Option<Support> {
    let kind = match w.tag("bridge:support")? {
        "pylon" | "tower" => SupportKind::Pylon,
        "abutment" => SupportKind::Abutment,
        _ => SupportKind::Other,
    };
    let n = w.geom.len() as f64;
    let (x, y) = w.geom.iter().fold((0.0, 0.0), |acc, &p| {
        let (px, py) = frame.to_xy(p);
        (acc.0 + px / n, acc.1 + py / n)
    });
    Some(Support {
        kind,
        xy: (x, y),
        // `ele` is the base of the support; tower heights compare against the datum.
        height_m: w
            .tag("height")
            .and_then(parse_metres)
            .map(|h| h + w.tag("ele").and_then(parse_metres).unwrap_or(0.0)),
        material: w.tag("material").and_then(parse_material),
    })
}

fn build_one(
    members: &[&Item<'_>],
    mut own: Vec<Support>,
    axis: &Axis,
    (all, frame): (&[Item<'_>], &LocalFrame),
) -> Vec<Draft> {
    if axis.length() < MIN_SPAN_M {
        return Vec::new();
    }
    let ways: Vec<&OsmWay> = members.iter().map(|m| m.way).collect();
    let deck_ways: Vec<&OsmWay> = members
        .iter()
        .filter(|m| !m.is_outline)
        .map(|m| m.way)
        .collect();
    let cable_declared = matches!(
        declared(&ways),
        Some(Declared::Suspension | Declared::CableStayed)
    );
    if cable_declared
        && !own.iter().any(|s| s.kind == SupportKind::Pylon)
        && let Some(p) = infer_pylon(&own, axis)
    {
        own.push(p);
    }
    own.sort_by(|a, b| axis.to_uv(a.xy).0.total_cmp(&axis.to_uv(b.xy).0));
    let pylons: Vec<&Support> = own
        .iter()
        .filter(|s| s.kind == SupportKind::Pylon)
        .collect();
    let Some(resolved) = resolve(declared(&ways), merged_pylons(&pylons, axis).len()) else {
        return Vec::new();
    };
    let material = material_of(&ways, &own, resolved);
    let style = match resolved {
        Resolved::Style(BridgeStyle::SteelSuspension) => suspension_for(material),
        Resolved::Style(s) => s,
        Resolved::NeedsTerrain => BridgeStyle::Beam,
    };
    let spec = assemble(&ways, &deck_ways, &own, axis, frame, style, material);
    let needs_terrain = matches!(resolved, Resolved::NeedsTerrain);
    let lay = match style {
        BridgeStyle::Beam => lay(&deck_ways, axis, frame),
        _ => Lay::Straight,
    };
    if style == BridgeStyle::Beam
        && lay == Lay::Straight
        && strays(&deck_ways, spec.deck_width_m, axis, frame)
    {
        return decks_by_course(&deck_ways, all, frame, (material, needs_terrain));
    }
    let spec = if lay == Lay::Straight {
        let stands: Vec<(f64, f64)> = own.iter().map(|s| s.xy).collect();
        let seated = seated_axis(&deck_ways, &stands, axis, frame);
        assemble(&ways, &deck_ways, &own, &seated, frame, style, material)
    } else {
        spec
    };
    vec![Draft {
        spec,
        needs_terrain,
        lay,
    }]
}

/// One girder per course of `deck_ways`, for a structure whose ways share none, except where a
/// deck among `all` that belongs to another structure crosses the course on another layer. A
/// course that bends is a girder whatever the terrain under the chord between its ends suggests.
fn decks_by_course(
    deck_ways: &[&OsmWay],
    all: &[Item<'_>],
    frame: &LocalFrame,
    (material, needs_terrain): (BridgeMaterial, bool),
) -> Vec<Draft> {
    let own = |i: &&Item<'_>| deck_ways.iter().any(|w| w.id == i.way.id);
    let others = || {
        let decks = all.iter().filter(|i| !i.is_outline && !own(i));
        decks.map(|i| (i.way, i.xy.as_slice()))
    };
    let mut out = Vec::new();
    for course in courses(deck_ways, frame) {
        if course.is_stacked_with(others()) {
            continue;
        }
        let Some(axis) = Axis::fit(&courses::points(&course, frame)) else {
            continue;
        };
        if axis.length() < MIN_SPAN_M {
            continue;
        }
        let ways = course.ways.as_slice();
        let lay = if course.bends() {
            Lay::Along(course.alignment(&axis, frame))
        } else {
            lay(ways, &axis, frame)
        };
        let deck_axis = if lay == Lay::Straight {
            seated_axis(ways, &[], &axis, frame)
        } else {
            axis
        };
        let (style, bends) = (BridgeStyle::Beam, course.bends());
        let mut spec = assemble(ways, ways, &[], &deck_axis, frame, style, material);
        if spec.lower_decks.is_empty() {
            // The strands of a course share one layer, which a bend hides from the levels
            // read along the straight axis.
            spec.deck_layer = course.layer;
        }
        out.push(Draft {
            spec,
            needs_terrain: needs_terrain && !bends,
            lay,
        });
    }
    out
}

/// Pylons closer than a tower footprint along the axis are one tower (twin legs, base + shaft).
pub(super) fn merged_pylons(
    pylons: &[&Support],
    axis: &Axis,
) -> Vec<(f64, Option<f32>, Option<BridgeMaterial>)> {
    let mut out: Vec<(f64, Option<f32>, Option<BridgeMaterial>)> = Vec::new();
    let mut sorted: Vec<&&Support> = pylons.iter().collect();
    sorted.sort_by(|a, b| axis.to_uv(a.xy).0.total_cmp(&axis.to_uv(b.xy).0));
    for s in sorted {
        let u = axis.to_uv(s.xy).0;
        match out.last_mut() {
            Some(last) if u - last.0 < 30.0 => {
                last.1 = match (last.1, s.height_m) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                last.2 = last.2.or(s.material);
            }
            _ => out.push((u, s.height_m, s.material)),
        }
    }
    out
}

fn material_of(ways: &[&OsmWay], own: &[Support], resolved: Resolved) -> BridgeMaterial {
    let tagged = ways
        .iter()
        .find_map(|w| w.tag("material").and_then(parse_material));
    let pylon_mat = own
        .iter()
        .filter(|s| s.kind == SupportKind::Pylon)
        .find_map(|s| s.material);
    let style_hint = match resolved {
        Resolved::Style(s) => s,
        Resolved::NeedsTerrain => BridgeStyle::Beam,
    };
    pylon_mat
        .or(tagged)
        .unwrap_or_else(|| default_material(style_hint))
}
