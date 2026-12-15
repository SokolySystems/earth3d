//! Quantized gains avoid invalidating a map's style for sub-visible changes.

#[cfg(test)]
mod tests;

/// MapLibre global state key for facade emission in the range zero to one.
pub const EMISSION: &str = "earth3d-emission";
/// MapLibre global state key for curb light intensity in the range zero to one.
pub const STREETS: &str = "earth3d-street-intensity";

/// Local daylight and independent lamp gains, computed once for both eyes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CityLight {
    /// Smooth daylight fraction for the host's directional lighting.
    pub daylight: f64,
    /// Window gain in steps of 1/1024.
    pub emission: f64,
    /// Curb light gain in steps of 1/64.
    pub streets: f64,
}

impl CityLight {
    /// Evaluate local sun elevation in degrees above the horizon. The interval
    /// runs from full night to full day. Invalid inputs disable artificial lights.
    #[must_use]
    pub fn at_elevation(elevation: f64, night_end: f64, day_start: f64) -> Self {
        let span = day_start - night_end;
        let t = if elevation.is_finite() && span.is_finite() && span > 0.0 {
            ((elevation - night_end) / span).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let daylight = t * t * (3.0 - 2.0 * t);
        Self {
            daylight,
            streets: ((1.0 - daylight) * 64.0).round() / 64.0,
            emission: ((1.0 - daylight) * 1024.0).round() / 1024.0,
        }
    }
}
