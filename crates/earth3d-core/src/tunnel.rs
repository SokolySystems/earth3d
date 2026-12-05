//! Data-driven 3D tunnel portal and ventilation shaft specifications (`no_std` + `alloc`).

use alloc::string::String;
use alloc::vec::Vec;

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

/// One tube mouth in a portal headwall.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TunnelBore {
    /// Lateral offset of the bore centre from the portal centre in metres, positive to the
    /// right when facing into the tunnel.
    pub offset_m: f32,
    /// Clear width of the bore in metres.
    pub width_m: f32,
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
    /// Number of separate traffic bores.
    pub bore_count: u8,
    /// Bores at the lateral positions of the carriageways entering them; empty spreads
    /// `bore_count` equal bores across `width_m`.
    #[serde(default)]
    pub bores: Vec<TunnelBore>,
    /// Length of open-cut sunken approach ramp outside the mouth in meters.
    pub approach_len_m: f32,
    /// Centreline of the approach cutting from the mouth outward, following the carriageways
    /// that leave the tunnel; empty runs the cutting straight back along `heading_deg`.
    #[serde(default)]
    pub approach_path: Vec<LonLat>,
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

/// One straight stretch of an approach cutting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApproachLeg {
    /// End of the stretch nearer the mouth.
    pub inner: LonLat,
    /// Azimuth in degrees clockwise from north from the outer end towards `inner`.
    pub heading_deg: f32,
    /// Length of the stretch in metres.
    pub len_m: f32,
}

impl TunnelPortalSpec {
    /// The approach cutting as straight stretches, the one at the mouth first.
    #[must_use]
    pub fn approach_legs(&self) -> Vec<ApproachLeg> {
        let mut legs = Vec::new();
        for pair in self.approach_path.windows(2) {
            let [inner, outer] = pair else { continue };
            let east =
                (inner.lon - outer.lon) * 111_320.0 * libm::cos(inner.lat.to_radians()).max(0.05);
            let north = (inner.lat - outer.lat) * 110_574.0;
            let len_m = libm::hypot(east, north) as f32;
            if len_m > 0.05 {
                legs.push(ApproachLeg {
                    inner: *inner,
                    heading_deg: libm::atan2(east, north).to_degrees() as f32,
                    len_m,
                });
            }
        }
        if legs.is_empty() {
            legs.push(ApproachLeg {
                inner: self.portal_coord,
                heading_deg: self.heading_deg,
                len_m: self.approach_len_m,
            });
        }
        legs
    }
}
