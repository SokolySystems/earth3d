//! Interpretation of one way's lane-related tags into a paintable carriageway.

use earth3d_core::road::MAX_LANES;
use earth3d_core::{LaneLayout, LaneSource, RoadClass};

/// Width added per side by kerbside parking, by orientation.
const PARALLEL_PARKING_M: f32 = 2.2;
const DIAGONAL_PARKING_M: f32 = 4.5;
const PERPENDICULAR_PARKING_M: f32 = 5.0;
/// Width added per side by a painted cycle lane.
const CYCLE_LANE_M: f32 = 1.6;
const MAX_WIDTH_M: f32 = 40.0;

/// Lane-related tags of one OSM way.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WayLanes {
    /// `lanes`: marked lanes in both directions.
    pub lanes: Option<u8>,
    /// `lanes:forward`.
    pub forward: Option<u8>,
    /// `lanes:backward`.
    pub backward: Option<u8>,
    /// `oneway`, including the one-way implied by motorways and roundabouts; `None` when the
    /// way says nothing.
    pub oneway: Option<bool>,
    /// `width`, else `est_width`: kerb-to-kerb carriageway width in metres.
    pub width_m: Option<f32>,
    /// `lane_markings=no`: the carriageway carries no painted lines at all.
    pub unmarked: bool,
    /// Hash of `name`, so pieces of one street can be told from its cross streets.
    pub name: Option<u64>,
    /// Paved width beside the marked lanes (parking and cycle lanes on the carriageway).
    pub beside_lanes_m: f32,
    /// `layer`.
    pub layer: i8,
    /// Whether the way is tagged as roofed over: in a tunnel, covered or indoors.
    pub roofed: bool,
}

/// A carriageway resolved from tags, the segment's own attributes and class defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedLanes {
    /// Paved ribbon width in metres.
    pub width_m: f32,
    /// One-way for motor traffic.
    pub is_oneway: bool,
    /// Marked lanes.
    pub lanes: LaneLayout,
}

fn leading_number(v: &str) -> Option<f32> {
    let v = v.trim();
    let end = v
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(v.len());
    v.get(..end)?.parse::<f32>().ok().filter(|n| n.is_finite())
}

fn lane_count(v: Option<&str>) -> Option<u8> {
    let n = leading_number(v?)?;
    (n >= 1.0).then(|| (n as u8).min(MAX_LANES))
}

/// Metres from a `width` value: plain or `m`-suffixed metres, or feet and inches written
/// `24'` / `24'6"`; other units are ignored.
fn metres(v: &str) -> Option<f32> {
    let v = v.trim();
    let value = if let Some((feet, rest)) = v.split_once('\'') {
        let inches = rest.trim().trim_end_matches('"').trim();
        let inches = if inches.is_empty() {
            0.0
        } else {
            inches.parse::<f32>().ok()?
        };
        (feet.trim().parse::<f32>().ok()? * 12.0 + inches) * 0.0254
    } else {
        v.strip_suffix('m')
            .map_or(v, str::trim)
            .parse::<f32>()
            .ok()?
    };
    (value.is_finite() && value > 0.5).then_some(value)
}

/// FNV-1a of a street name, ignoring case and surrounding blanks.
fn name_hash(name: &str) -> Option<u64> {
    let name = name.trim();
    (!name.is_empty()).then(|| {
        name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0000_01b3)
        })
    })
}

fn parking_side_m<'a>(tag: &impl Fn(&str) -> Option<&'a str>, side: &str) -> f32 {
    let by_orientation = |o: Option<&str>| match o {
        Some("diagonal") => DIAGONAL_PARKING_M,
        Some("perpendicular") => PERPENDICULAR_PARKING_M,
        _ => PARALLEL_PARKING_M,
    };
    let pick = |suffix: &str| {
        tag(&format!("parking:{side}{suffix}")).or_else(|| tag(&format!("parking:both{suffix}")))
    };
    match pick("") {
        Some("lane" | "street_side") => return by_orientation(pick(":orientation")),
        Some("half_on_kerb") => return by_orientation(pick(":orientation")) * 0.5,
        Some(_) => return 0.0,
        None => {}
    }
    let legacy = tag(&format!("parking:lane:{side}")).or_else(|| tag("parking:lane:both"));
    match legacy {
        Some(o @ ("parallel" | "diagonal" | "perpendicular")) => by_orientation(Some(o)),
        _ => 0.0,
    }
}

fn cycle_side_m<'a>(tag: &impl Fn(&str) -> Option<&'a str>, side: &str) -> f32 {
    let value = tag(&format!("cycleway:{side}"))
        .or_else(|| tag("cycleway:both"))
        .or_else(|| tag("cycleway"));
    if matches!(value, Some("lane" | "opposite_lane")) {
        CYCLE_LANE_M
    } else {
        0.0
    }
}

impl WayLanes {
    /// Reads the lane-related tags through `tag` (key to value).
    #[must_use]
    pub fn from_tags<'a>(tag: impl Fn(&str) -> Option<&'a str>) -> Self {
        let implied = matches!(tag("highway"), Some("motorway" | "motorway_link"))
            || matches!(tag("junction"), Some("roundabout" | "circular"));
        let oneway = match tag("oneway") {
            Some("yes" | "true" | "1" | "-1" | "reverse") => Some(true),
            Some("no" | "false" | "0") => Some(false),
            _ => implied.then_some(true),
        };
        Self {
            lanes: lane_count(tag("lanes")),
            forward: lane_count(tag("lanes:forward")),
            backward: lane_count(tag("lanes:backward")),
            oneway,
            width_m: tag("width")
                .and_then(metres)
                .or_else(|| tag("est_width").and_then(metres)),
            unmarked: tag("lane_markings") == Some("no"),
            name: tag("name").and_then(name_hash),
            beside_lanes_m: ["left", "right"]
                .iter()
                .map(|side| parking_side_m(&tag, side) + cycle_side_m(&tag, side))
                .sum(),
            layer: tag("layer")
                .and_then(|l| l.trim().parse::<i8>().ok())
                .unwrap_or(0),
            roofed: ["tunnel", "covered", "indoor"]
                .iter()
                .any(|key| tag(key).is_some_and(|v| v != "no")),
        }
    }

    /// Tagged lane total: `lanes`, else the two directional counts, else the forward count
    /// alone on a way tagged one-way.
    #[must_use]
    pub fn tagged_total(&self) -> Option<u8> {
        self.lanes.or(match (self.forward, self.backward) {
            (Some(f), Some(b)) => Some(f.saturating_add(b).min(MAX_LANES)),
            (Some(f), None) if self.oneway == Some(true) => Some(f),
            _ => None,
        })
    }
}

/// Resolves the carriageway of one segment piece.
///
/// Tagged lanes win; an explicit width (`segment_width_m` from the segment itself, else the
/// way's width) fixes the ribbon and, without lane tags, how many lanes fit beside the mapped
/// parking and cycle lanes; `default_width_m` and the class lane default apply only where
/// neither is mapped. A way tagged as carrying no lane markings is painted bare whatever its
/// lane count. `segment_oneway` stands when the way does not say.
#[must_use]
pub fn resolve_lanes(
    way: Option<&WayLanes>,
    class: RoadClass,
    segment_oneway: bool,
    segment_width_m: Option<f32>,
    default_width_m: f32,
) -> ResolvedLanes {
    let is_oneway = way.and_then(|w| w.oneway).unwrap_or(segment_oneway);
    let explicit = segment_width_m
        .or(way.and_then(|w| w.width_m))
        .map(|w| w.clamp(1.0, MAX_WIDTH_M));
    let bare = LaneLayout {
        source: LaneSource::Tagged,
        ..LaneLayout::default()
    };
    let unmarked = way.is_some_and(|w| w.unmarked);
    let Some((way, total)) = way.and_then(|w| Some((w, w.tagged_total()?))) else {
        let width_m = explicit.unwrap_or(default_width_m);
        let lanes = match explicit {
            _ if unmarked => bare,
            Some(mapped) if class.has_marked_lanes() => {
                let beside = way.map_or(0.0, |w| w.beside_lanes_m);
                let travel = (mapped - beside).max(class.lane_width_m());
                LaneLayout {
                    travel_width_m: travel.min(mapped),
                    ..LaneLayout::fitted(class, travel, is_oneway, LaneSource::Width)
                }
            }
            _ => LaneLayout::class_default(class, width_m, is_oneway),
        };
        return ResolvedLanes {
            width_m,
            is_oneway,
            lanes,
        };
    };
    let backward = if is_oneway || total < 2 {
        0
    } else {
        way.backward
            .or(way.forward.map(|f| total.saturating_sub(f)))
            .unwrap_or(total / 2)
            .min(total - 1)
    };
    let travel = f32::from(total) * class.lane_width_m();
    let width_m = explicit.unwrap_or((travel + way.beside_lanes_m).min(MAX_WIDTH_M));
    ResolvedLanes {
        width_m,
        is_oneway,
        lanes: if unmarked {
            bare
        } else {
            LaneLayout {
                total,
                backward,
                source: LaneSource::Tagged,
                travel_width_m: travel.min(width_m),
            }
        },
    }
}
