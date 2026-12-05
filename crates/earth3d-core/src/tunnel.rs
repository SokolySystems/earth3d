//! Data-driven 3D tunnel portal and ventilation shaft specifications (`no_std` + `alloc`).

use alloc::string::String;

use serde::{Deserialize, Serialize};

use crate::building::LonLat;

/// Architectural style of a 3D tunnel portal entrance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TunnelStyle {
    /// Multi-bore vehicular river tunnel with granite headwall & sunken approach trench.
    RiverTunnelPortal,
    /// Urban highway cut-and-cover underpass portal.
    UrbanUnderpass,
}

/// Parametric specification for a georeferenced 3D tunnel portal & approach ramp.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TunnelPortalSpec {
    /// Stable identifier (e.g. `"nyc-carey-manhattan"`).
    pub id: String,
    /// Human-readable tunnel name.
    pub name: String,
    /// Visual portal style.
    pub style: TunnelStyle,
    /// WGS84 center coordinate of the tunnel mouth threshold.
    pub portal_coord: LonLat,
    /// Azimuth heading in degrees clockwise from north pointing INTO the tunnel.
    pub heading_deg: f32,
    /// Total portal mouth width across all bores in meters.
    pub width_m: f32,
    /// Clear portal headwall height above roadway in meters.
    pub height_m: f32,
    /// Number of separate traffic bores (`1` or `2`).
    pub bore_count: u8,
    /// Length of open-cut sunken approach ramp outside the mouth in meters.
    pub approach_len_m: f32,
    /// Ground elevation at grade (meters NAVD88/EGM96).
    pub ground_elev_m: f32,
    /// How far the surrounding ground at the headwall stands above the approach's outer end, from
    /// the DEM. Positive means the road runs into a cutting whose walls retain that ground; zero
    /// means an at-grade mouth.
    #[serde(default)]
    pub ground_rise_m: f32,
    /// Optional ventilation tower coordinate.
    pub vent_tower_coord: Option<LonLat>,
    /// Ventilation tower height above water/ground in meters.
    pub vent_tower_height_m: f32,
}
