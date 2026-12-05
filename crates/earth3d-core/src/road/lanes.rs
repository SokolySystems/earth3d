//! Lane layout of a carriageway and its vertex-attribute encoding in `roads_*.glb`.

use serde::{Deserialize, Serialize};

use super::RoadClass;

/// Added to `class_id` in `TEXCOORD_1.y` for one-way ribbons.
pub const ONEWAY_CODE: u32 = 8;
/// Added to `class_id` in `TEXCOORD_1.y` for ribbons seated on a bridge deck, whose heights
/// are the structure's and must not be re-draped on terrain.
pub const STRUCTURE_CODE: u32 = 16;
/// Multiplier of the backward lane count in `TEXCOORD_2.x`.
pub const BACKWARD_LANES_STEP: u32 = 32;
/// Most lanes one ribbon can carry (keeps the total below [`BACKWARD_LANES_STEP`]).
pub const MAX_LANES: u8 = 15;

/// Marked lanes of one ribbon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LaneLayout {
    /// Marked lanes across the ribbon in both directions; `0` paints no lane lines.
    pub total: u8,
    /// Lanes running against the centreline direction (`0` on one-way ribbons).
    pub backward: u8,
    /// Whether `total` comes from a source tag rather than the class default.
    pub tagged: bool,
    /// Width in metres of the marked travelled way, centred on the ribbon; the remainder of
    /// the paved width is parking, cycle lane or shoulder. `0` means the whole ribbon.
    pub travel_width_m: f32,
}

impl LaneLayout {
    /// Class-default layout for a ribbon `width_m` wide whose lanes are not tagged: as many
    /// 3.3 m lanes as fit, an even count on two-way streets wide enough for a centre line.
    #[must_use]
    pub fn class_default(class: RoadClass, width_m: f32, oneway: bool) -> Self {
        if !class.has_marked_lanes() {
            return Self::default();
        }
        let fit = ((width_m / 3.3 + 0.35) as u8).clamp(1, MAX_LANES);
        let two_way_pair = !oneway && class != RoadClass::Motorway && width_m > 4.6;
        let total = if two_way_pair {
            (fit.div_ceil(2) * 2).max(2)
        } else {
            fit
        };
        Self {
            total,
            backward: if oneway || total < 2 { 0 } else { total / 2 },
            tagged: false,
            travel_width_m: 0.0,
        }
    }

    /// Half width (metres) of the marked travelled way on a ribbon of half width `half_m`.
    #[must_use]
    pub fn travel_half_m(&self, half_m: f32) -> f32 {
        if self.travel_width_m > 0.0 {
            (self.travel_width_m * 0.5).min(half_m)
        } else {
            half_m
        }
    }
}

/// What the road shader paints on one ribbon, as carried by `TEXCOORD_1.y` and `TEXCOORD_2.x`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoadPaint {
    /// [`RoadClass::class_id`].
    pub class_id: u8,
    /// No centre line: every lane runs along the centreline direction.
    pub oneway: bool,
    /// Seated on a bridge deck.
    pub on_structure: bool,
    /// Marked lanes in both directions.
    pub lanes: u8,
    /// Lanes against the centreline direction; the centre line separates them from the rest.
    pub backward: u8,
}

impl RoadPaint {
    /// `(TEXCOORD_1.y, TEXCOORD_2.x)` of every vertex of the ribbon.
    #[must_use]
    pub fn encode(self) -> (f32, f32) {
        let mut code = u32::from(self.class_id);
        if self.oneway {
            code += ONEWAY_CODE;
        }
        if self.on_structure {
            code += STRUCTURE_CODE;
        }
        let lanes = u32::from(self.lanes.min(MAX_LANES));
        let backward = u32::from(self.backward.min(self.lanes.min(MAX_LANES)));
        (code as f32, (lanes + backward * BACKWARD_LANES_STEP) as f32)
    }

    /// Inverse of [`RoadPaint::encode`], tolerant of interpolation noise below one half.
    #[must_use]
    pub fn decode(code: f32, lanes: f32) -> Self {
        let code = (code.max(0.0) + 0.5) as u32;
        let lanes = (lanes.max(0.0) + 0.5) as u32;
        Self {
            class_id: (code % ONEWAY_CODE) as u8,
            oneway: code & ONEWAY_CODE != 0,
            on_structure: code & STRUCTURE_CODE != 0,
            lanes: (lanes % BACKWARD_LANES_STEP) as u8,
            backward: (lanes / BACKWARD_LANES_STEP) as u8,
        }
    }
}
