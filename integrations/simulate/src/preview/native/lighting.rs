//! Ground shading consumes ECEF sunlight. MapLibre's separate building shaders
//! consume a map-relative style light shared by both geometry representations.

use super::{CelestialSkyInput, HeadlessMap, Style, json};
use sim_maplibre::CelestialTwilight;

pub(super) const EMISSION: &str = "earth3d-emission";
const POSITION: &str = "earth3d-position";
const INTENSITY: &str = "earth3d-intensity";

pub(super) fn configure(style: &mut Style) -> Result<(), serde_json::Error> {
    style.light = Some(serde_json::from_value(json!({
        "anchor":"map",
        "position":["global-state",POSITION],
        "intensity":["global-state",INTENSITY]
    }))?);
    style.set_global_state(POSITION, json!([1.0, 210.0, 30.0]));
    style.set_global_state(INTENSITY, json!(0.5));
    Ok(())
}

#[derive(Default, Clone, PartialEq)]
pub(super) struct Buildings {
    sky: Option<([f64; 3], CelestialTwilight)>,
    last: Option<Light>,
    windows_disabled: bool,
    streets_disabled: bool,
}

impl Buildings {
    pub(super) fn sun(&self) -> glam::DVec3 {
        self.sky
            .map_or(glam::DVec3::ZERO, |(sun, _)| glam::DVec3::from_array(sun))
    }

    pub(super) fn set_window_lights(&mut self, enabled: bool) {
        self.windows_disabled = !enabled;
    }

    pub(super) fn set_street_lights(&mut self, enabled: bool) {
        self.streets_disabled = !enabled;
    }

    pub(super) fn set_sky(&mut self, sky: &CelestialSkyInput<'_>) {
        self.sky = Some((sky.sun_direction_ecef.normalize().to_array(), sky.twilight));
    }

    pub(super) fn apply(&mut self, map: &mut HeadlessMap, latitude: f64, longitude: f64) -> f32 {
        let Some((sun, band)) = self.sky else {
            return 1.0;
        };
        let mut light = local_light(latitude, longitude, sun, band);
        let daylight = 1.0 - light.emission as f32;
        if self.streets_disabled {
            light.streets = 0.0;
        }
        if self.windows_disabled {
            light.emission = 0.0;
        }
        if self.last != Some(light) {
            map.set_global_state(POSITION, json!([1.0, light.azimuth, light.polar]));
            map.set_global_state(INTENSITY, json!(light.intensity));
            if self.last.is_none_or(|last| last.emission != light.emission) {
                map.set_global_state(EMISSION, json!(light.emission));
            }
            if self.last.is_none_or(|last| last.streets != light.streets) {
                map.set_global_state(super::streets::STREETS, json!(light.streets));
            }
            self.last = Some(light);
        }
        daylight
    }
}

pub(in crate::preview) fn night_gains(
    lat: f64,
    lon: f64,
    sun: [f64; 3],
    band: CelestialTwilight,
) -> (f32, f32) {
    let light = local_light(lat, lon, sun, band);
    (light.streets as f32, light.emission as f32)
}

#[derive(Debug, Copy, Clone, PartialEq)]
struct Light {
    azimuth: f64,
    polar: f64,
    intensity: f64,
    emission: f64,
    streets: f64,
}

fn local_light(lat: f64, lon: f64, [x, y, z]: [f64; 3], band: CelestialTwilight) -> Light {
    let (sin_lat, cos_lat) = lat.to_radians().sin_cos();
    let (sin_lon, cos_lon) = lon.to_radians().sin_cos();
    let radial = x * cos_lon + y * sin_lon;
    let up = radial * cos_lat + z * sin_lat;
    let east = y * cos_lon - x * sin_lon;
    let north = z * cos_lat - radial * sin_lat;
    let elevation = up.clamp(-1.0, 1.0).asin().to_degrees();
    let t = ((elevation - band.night_end_deg) / (band.day_start_deg - band.night_end_deg))
        .clamp(0.0, 1.0);
    let daylight = t * t * (3.0 - 2.0 * t);
    // Intensity controls directional contrast. Under the horizon move the
    // light below the buildings so only the ambient floor reaches the walls.
    let ambient = f64::from(band.night_brightness);
    let quantize = |v: f64| (v * 4.0).round() / 4.0;
    Light {
        streets: ((1.0 - daylight) * 64.0).round() / 64.0,
        emission: ((1.0 - daylight) * 1024.0).round() / 1024.0,
        azimuth: quantize(180.0 + east.atan2(north).to_degrees()),
        polar: quantize(180.0 - daylight * (90.0 + elevation)),
        intensity: (1000.0 * (1.0 - 0.5 * (ambient + (1.0 - ambient) * daylight))).round() / 1000.0,
    }
}

#[cfg(test)]
mod tests;
