//! Ground-draped road and rail centrelines (`no_std` + `alloc`) with class-based width defaults.

mod lanes;
mod polyline;

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::building::LonLat;

pub use lanes::{
    BACKWARD_LANES_STEP, LaneLayout, LaneSource, MAX_LANES, ONEWAY_CODE, RoadPaint,
    SHARED_EDGES_STEP, STRUCTURE_CODE, SharedEdges,
};
pub use polyline::{densify_polyline, polyline_length_m, slice_polyline};

/// Render bucket of a road or rail centreline; the discriminant is the GLB `class_id`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoadClass {
    /// Motorways, trunk roads and their links.
    Motorway = 0,
    /// Primary and secondary arterials.
    Arterial = 1,
    /// Tertiary, residential, unclassified and living streets.
    Local = 2,
    /// Service roads, alleys, driveways, parking aisles, tracks and unknown roads.
    Service = 3,
    /// Pedestrian streets, footways, sidewalks, crosswalks, cycleways, paths and steps.
    Pedestrian = 4,
    /// Surface rail track beds.
    Rail = 5,
}

impl RoadClass {
    /// Stable numeric id written to `TEXCOORD_1.y` of `roads_*.glb`.
    #[must_use]
    pub const fn class_id(self) -> u8 {
        self as u8
    }

    /// Base paving tone written to `COLOR_0` of `roads_*.glb`, in **linear** units (glTF
    /// vertex colours are linear; sRGB-looking values would render about twice as bright).
    #[must_use]
    pub const fn base_rgb(self) -> [u8; 3] {
        match self {
            Self::Motorway => [14, 14, 15],
            Self::Arterial => [16, 17, 17],
            Self::Local => [20, 20, 21],
            Self::Service => [23, 23, 22],
            Self::Pedestrian => [66, 64, 60],
            Self::Rail => [32, 30, 27],
        }
    }

    /// Small class-ordered lift (metres) so major roads win at coplanar intersections.
    #[must_use]
    pub const fn stack_lift_m(self) -> f32 {
        match self {
            Self::Motorway => 0.10,
            Self::Arterial => 0.08,
            Self::Local => 0.06,
            Self::Service => 0.04,
            Self::Rail => 0.03,
            Self::Pedestrian => 0.02,
        }
    }

    /// Whether the class is a vehicle carriageway whose lanes are marked and counted.
    #[must_use]
    pub const fn has_marked_lanes(self) -> bool {
        matches!(self, Self::Motorway | Self::Arterial | Self::Local)
    }

    /// Whether motor vehicles drive on the class (the denominator of lane-tag coverage).
    #[must_use]
    pub const fn is_carriageway(self) -> bool {
        matches!(
            self,
            Self::Motorway | Self::Arterial | Self::Local | Self::Service
        )
    }

    /// Nominal width (metres) of one tagged lane when the way carries no explicit width.
    #[must_use]
    pub const fn lane_width_m(self) -> f32 {
        match self {
            Self::Motorway => 3.6,
            _ => 3.2,
        }
    }

    /// Maps Overture `transportation/segment` `subtype` / `class` to a render bucket.
    ///
    /// Returns `None` for segments that should not be drawn at ground level (water routes,
    /// underground subway lines, unrecognised subtypes).
    #[must_use]
    pub fn from_overture(subtype: &str, class: Option<&str>) -> Option<Self> {
        let class = class.unwrap_or("unknown");
        match subtype {
            "road" => Some(match class {
                "motorway" | "trunk" => Self::Motorway,
                "primary" | "secondary" => Self::Arterial,
                "tertiary" | "residential" | "unclassified" | "living_street" => Self::Local,
                "pedestrian" | "footway" | "sidewalk" | "crosswalk" | "cycleway" | "path"
                | "steps" | "bridleway" => Self::Pedestrian,
                _ => Self::Service,
            }),
            "rail" => match class {
                "subway" | "funicular" | "monorail" => None,
                _ => Some(Self::Rail),
            },
            _ => None,
        }
    }
}

/// Default paved width (metres) for an Overture road `class` / `subclass` pair.
///
/// Used only where neither the segment nor its source way carries a width or a lane count.
#[must_use]
pub fn default_road_width_m(subtype: &str, class: Option<&str>, subclass: Option<&str>) -> f32 {
    if subtype == "rail" {
        return match class {
            Some("standard_gauge" | "unknown") | None => 3.2,
            _ => 2.6,
        };
    }
    match subclass {
        Some("link") => return 6.0,
        Some("sidewalk") => return 2.2,
        Some("crosswalk") => return 3.0,
        Some("driveway") => return 3.0,
        Some("alley") => return 3.5,
        Some("parking_aisle") => return 5.5,
        _ => {}
    }
    match class.unwrap_or("unknown") {
        "motorway" => 3.6 * 3.0,
        "trunk" => 3.5 * 3.0,
        "primary" => 3.4 * 4.0,
        "secondary" => 3.3 * 3.0,
        "tertiary" => 3.2 * 2.5,
        "residential" => 3.0 * 2.4,
        "unclassified" => 6.0,
        "living_street" => 5.0,
        "pedestrian" => 6.0,
        "track" => 3.0,
        "footway" | "steps" | "cycleway" => 2.0,
        "path" | "bridleway" => 1.5,
        _ => 4.0,
    }
}

/// One drawable road or rail centreline piece in WGS84 with per-vertex ground elevation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoadSegment {
    /// Upstream feature identifier (suffixed `#n` when one feature splits into pieces).
    pub id: String,
    /// Render bucket.
    pub class: RoadClass,
    /// Paved width in metres.
    pub width_m: f32,
    /// Distance (metres) of `points[0]` from the start of the upstream feature, so texture
    /// coordinates stay continuous across bridge / tunnel cuts.
    pub v_start_m: f32,
    /// Whether this piece is flagged as a bridge deck upstream (kept at ground level).
    pub is_bridge: bool,
    /// Motor traffic may only travel one way (one carriageway of a divided road, or a
    /// one-way street), so no centre line is painted.
    #[serde(default)]
    pub is_oneway: bool,
    /// Marked lanes; the class default when the source carries no lane tags.
    #[serde(default)]
    pub lanes: LaneLayout,
    /// Vertical ordering among crossing ways (OSM `layer`), `0` at ground.
    #[serde(default)]
    pub level: i8,
    /// `OpenStreetMap` way the piece derives from, when the source names one.
    #[serde(default)]
    pub osm_way_id: Option<i64>,
    /// `elev_m` holds the surface of the bridge deck carrying the piece, not terrain.
    #[serde(default)]
    pub on_structure: bool,
    /// Per-vertex half-width (metres) where a parallel neighbour narrows the ribbon or a
    /// carriageway sharing its edge closes the gap; empty means `width_m / 2` everywhere.
    #[serde(default)]
    pub half_width_m: Vec<f32>,
    /// Per-vertex [`SharedEdges::bits`]; empty means no edge is shared.
    #[serde(default)]
    pub shared_edges: Vec<u8>,
    /// Centreline vertices.
    pub points: Vec<LonLat>,
    /// Ground elevation in metres per vertex (same length as `points`; empty when no DEM).
    pub elev_m: Vec<f32>,
}

impl RoadSegment {
    /// Paint attributes of the ribbon.
    #[must_use]
    pub fn paint(&self) -> RoadPaint {
        RoadPaint {
            class_id: self.class.class_id(),
            oneway: self.is_oneway,
            on_structure: self.on_structure,
            lanes: self.lanes.total,
            backward: if self.is_oneway {
                0
            } else {
                self.lanes.backward
            },
        }
    }

    /// Half-width (metres) of the ribbon at vertex `i`.
    #[must_use]
    pub fn half_width_at(&self, i: usize) -> f32 {
        self.half_width_m
            .get(i)
            .copied()
            .unwrap_or(self.width_m * 0.5)
    }

    /// Edges shared with a neighbouring carriageway between vertices `i` and `i + 1`.
    #[must_use]
    pub fn shared_edges_along(&self, i: usize) -> SharedEdges {
        match (self.shared_edges.get(i), self.shared_edges.get(i + 1)) {
            (Some(a), Some(b)) => SharedEdges::along(*a, *b),
            _ => SharedEdges::default(),
        }
    }

    /// Splits the centreline into maximal runs of consecutive vertices satisfying `keep`
    /// (runs shorter than two vertices are dropped); `v_start_m` advances along the way so
    /// texture distance stays continuous across the cut.
    #[must_use]
    pub fn split_runs(self, keep: impl Fn(LonLat) -> bool) -> Vec<Self> {
        let inside: Vec<bool> = self.points.iter().map(|p| keep(*p)).collect();
        if inside.iter().all(|b| *b) {
            return alloc::vec![self];
        }
        let mut out = Vec::new();
        let mut start: Option<usize> = None;
        for i in 0..=inside.len() {
            match (start, inside.get(i).copied().unwrap_or(false)) {
                (None, true) => start = Some(i),
                (Some(s), false) => {
                    if i - s >= 2 {
                        out.push(self.sub_run(s, i, out.len()));
                    }
                    start = None;
                }
                _ => {}
            }
        }
        out
    }

    fn sub_run(&self, from: usize, to: usize, serial: usize) -> Self {
        let prefix = self.points.get(..=from).map_or(0.0, polyline_length_m);
        Self {
            id: alloc::format!("{}~{serial}", self.id),
            class: self.class,
            width_m: self.width_m,
            v_start_m: self.v_start_m + prefix as f32,
            is_bridge: self.is_bridge,
            is_oneway: self.is_oneway,
            lanes: self.lanes,
            level: self.level,
            osm_way_id: self.osm_way_id,
            on_structure: self.on_structure,
            half_width_m: self
                .half_width_m
                .get(from..to)
                .map(<[f32]>::to_vec)
                .unwrap_or_default(),
            shared_edges: self
                .shared_edges
                .get(from..to)
                .map(<[u8]>::to_vec)
                .unwrap_or_default(),
            points: self
                .points
                .get(from..to)
                .map(<[LonLat]>::to_vec)
                .unwrap_or_default(),
            elev_m: self
                .elev_m
                .get(from..to)
                .map(<[f32]>::to_vec)
                .unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests;
