//! Span-rule defaults and final [`BridgeSpec`] assembly for one clustered bridge.

use std::collections::BTreeMap;

use earth3d_core::{BridgeMaterial, BridgeSpec, BridgeStyle, LonLat};

use super::levels::deck_stack;
use super::pylon::main_span_m;
use super::width::deck_width;
use super::{Support, SupportKind, merged_pylons};
use crate::bridges::axis::Axis;
use crate::bridges::typology::parse_metres;
use crate::local_frame::LocalFrame;
use crate::osm_infra::OsmWay;

/// Side-span fraction of a suspension bridge when no towers are mapped.
const SUSPENSION_TOWER_FRACTIONS: [f32; 2] = [0.26, 0.74];
const TRUSS_TOWER_FRACTIONS: [f32; 2] = [0.3, 0.7];
/// Abutments closer to each other than this along the axis are not a pair of end anchorages.
const MIN_ANCHORAGE_SEPARATION_M: f64 = 100.0;
/// Pylon top above the datum per metre of main span for a single-pylon cable-stayed bridge,
/// whose stays fan from one mast over the whole main span.
const SINGLE_PYLON_HEIGHT_PER_SPAN: f64 = 0.49;
const SINGLE_PYLON_MIN_M: f32 = 40.0;
const SINGLE_PYLON_MAX_M: f32 = 220.0;
/// A structure `height` this tall on a cable-stayed bridge is its pylon, not its clearance.
const MIN_TAGGED_PYLON_M: f32 = 40.0;

struct Dims {
    clearance: f32,
    thick: f32,
    tower_h: f32,
    cable_sag: f32,
}

pub(in crate::bridges) fn assemble(
    ways: &[&OsmWay],
    deck_ways: &[&OsmWay],
    own: &[Support],
    axis: &Axis,
    frame: &LocalFrame,
    style: BridgeStyle,
    material: BridgeMaterial,
) -> BridgeSpec {
    let length = axis.length() as f32;
    let deck_width_m = deck_width(deck_ways, axis, frame);
    let pylons: Vec<&Support> = own
        .iter()
        .filter(|s| s.kind == SupportKind::Pylon)
        .collect();
    let towers = merged_pylons(&pylons, axis);
    let single_span = match towers.as_slice() {
        [only] => main_span_m(own, axis, only.0),
        _ => None,
    };
    let dims = dims_for(
        style,
        length,
        ways,
        (
            towers.iter().filter_map(|t| t.1).reduce(f32::max),
            single_span,
        ),
    );
    let (deck_layer, lower_decks) = deck_stack(deck_ways, axis, frame, deck_width_m);
    let at = |u: f64| frame.to_lonlat(axis.to_xy(u, axis.v_mid).0, axis.to_xy(u, axis.v_mid).1);
    let centerline = vec![at(axis.u0), at(0.5 * (axis.u0 + axis.u1)), at(axis.u1)];
    let tower_coords: Vec<LonLat> = towers.iter().map(|t| at(t.0)).collect();
    let mut fractions: Vec<f32> = towers
        .iter()
        .map(|t| (((t.0 - axis.u0) / axis.length()) as f32).clamp(0.05, 0.95))
        .collect();
    if fractions.is_empty() {
        fractions = default_fractions(style);
    }
    BridgeSpec {
        id: format!(
            "osm-bridge-{}",
            ways.iter().map(|w| w.id).min().unwrap_or(0)
        ),
        name: most_common_name(ways),
        style,
        material,
        centerline,
        tower_coords,
        anchorage_coords: anchorages(style, own, axis, &at),
        deck_width_m,
        deck_thickness_m: dims.thick,
        deck_clearance_m: dims.clearance,
        approach_elev_m: 4.0,
        deck_levels: u8::try_from(lower_decks.len() + 1).unwrap_or(u8::MAX),
        deck_layer,
        lower_decks,
        carried_way_ids: deck_ways.iter().map(|w| w.id).collect(),
        has_central_promenade: false,
        cable_count: if deck_width_m >= 24.0 { 4 } else { 2 },
        tower_fractions: fractions,
        tower_height_m: dims.tower_h,
        tower_width_m: deck_width_m + 10.0,
        cable_sag_m: dims.cable_sag,
        ground_profile_m: Vec::new(),
        slab: None,
    }
}

/// `pylon` is the tallest tagged pylon top and the main span beside a lone pylon.
fn dims_for(
    style: BridgeStyle,
    length: f32,
    ways: &[&OsmWay],
    (pylon_h, single_span): (Option<f32>, Option<f64>),
) -> Dims {
    let tagged = ways
        .iter()
        .find_map(|w| w.tag("height").and_then(parse_metres))
        .filter(|h| (6.0..=70.0).contains(h));
    let long_span = (0.04 * length).clamp(20.0, 55.0);
    let (clearance, thick) = match style {
        BridgeStyle::MasonrySuspension | BridgeStyle::SteelSuspension => {
            (tagged.unwrap_or(long_span), 6.0)
        }
        BridgeStyle::Truss => (tagged.unwrap_or(25.0), 9.0),
        BridgeStyle::CableStayed => (24.0, 3.0),
        BridgeStyle::Arch => (25.0, 2.5),
        BridgeStyle::Beam => (12.0, 2.0),
    };
    let default_tower = match style {
        BridgeStyle::CableStayed => (0.25 * length).clamp(30.0, 140.0),
        _ => (0.04 * length).clamp(20.0, 80.0),
    };
    let tower_h = pylon_h.or_else(|| tagged_cable_stayed_pylon(style, ways));
    let tower_h = match (tower_h, style, single_span) {
        (Some(h), _, _) => h,
        (None, BridgeStyle::CableStayed, Some(span)) => ((SINGLE_PYLON_HEIGHT_PER_SPAN * span)
            as f32)
            .clamp(SINGLE_PYLON_MIN_M, SINGLE_PYLON_MAX_M),
        (None, _, _) => clearance + default_tower,
    };
    Dims {
        clearance,
        thick,
        tower_h,
        cable_sag: clearance + 6.0,
    }
}

fn tagged_cable_stayed_pylon(style: BridgeStyle, ways: &[&OsmWay]) -> Option<f32> {
    if style != BridgeStyle::CableStayed {
        return None;
    }
    ways.iter()
        .filter_map(|w| w.tag("height").and_then(parse_metres))
        .filter(|h| *h >= MIN_TAGGED_PYLON_M)
        .reduce(f32::max)
}

fn default_fractions(style: BridgeStyle) -> Vec<f32> {
    match style {
        BridgeStyle::MasonrySuspension | BridgeStyle::SteelSuspension => {
            SUSPENSION_TOWER_FRACTIONS.to_vec()
        }
        BridgeStyle::Truss => TRUSS_TOWER_FRACTIONS.to_vec(),
        BridgeStyle::CableStayed | BridgeStyle::Arch | BridgeStyle::Beam => Vec::new(),
    }
}

fn anchorages(
    style: BridgeStyle,
    own: &[Support],
    axis: &Axis,
    at: &dyn Fn(f64) -> LonLat,
) -> Vec<LonLat> {
    if !matches!(
        style,
        BridgeStyle::MasonrySuspension | BridgeStyle::SteelSuspension
    ) {
        return Vec::new();
    }
    let mid = 0.5 * (axis.u0 + axis.u1);
    let us: Vec<f64> = own
        .iter()
        .filter(|s| s.kind == SupportKind::Abutment)
        .map(|s| axis.to_uv(s.xy).0)
        .collect();
    let first = us.iter().copied().filter(|&u| u < mid).reduce(f64::min);
    let last = us.iter().copied().filter(|&u| u >= mid).reduce(f64::max);
    match (first, last) {
        (Some(a), Some(b)) if b - a >= MIN_ANCHORAGE_SEPARATION_M => vec![at(a), at(b)],
        _ => Vec::new(),
    }
}

fn most_common_name(ways: &[&OsmWay]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for name in ways.iter().filter_map(|w| w.tag("name")) {
        let slot = counts.entry(name).or_insert(0);
        *slot = slot.wrapping_add(1);
    }
    counts
        .into_iter()
        .max_by_key(|&(_, c)| c)
        .map(|(n, _)| n.to_string())
        .unwrap_or_default()
}
