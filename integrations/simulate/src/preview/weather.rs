//! The host owns the weather clock, airport data and lighting controller.
use super::Preview;
use sim_maplibre::{AtmosphereWeatherParams, WaterWeatherParams};
use sim_render::WeatherRenderFrame;
use sim_scenery::{AuthoritativeWorldSurface, LandingRunwayGeometry, RunwayLightGroupLevels};

/// Copy the simulator's weather inputs together to avoid a one-frame mismatch
/// between atmospheric extinction, reflected light and runway visibility.
#[derive(Clone, Copy, Debug, Default)]
pub struct SceneWeather {
    /// Visibility, cloud layers, precipitation and simulation clock.
    pub frame: WeatherRenderFrame,
    /// Volumetric sky, exposure and precipitation for the OTW compositor.
    pub atmosphere: AtmosphereWeatherParams,
    /// Wind, sea state and extinction for the OTW water surface.
    pub water: WaterWeatherParams,
}

impl Preview {
    /// Update visual weather for the next OTW frame without advancing the host simulation.
    pub fn set_weather(&mut self, weather: SceneWeather) {
        if let Some(city) = &mut self.lamps {
            city.set_weather(&weather.frame);
        }
        self.scene
            .set_atmosphere_weather(weather.atmosphere.sanitized());
        self.scene.set_water_weather(weather.water.sanitized());
        self.scene.set_weather(weather.frame);
    }

    /// Select a host runway or clear it with `None`. Without explicit group
    /// levels Simulate evaluates the lighting policy from the sun and weather.
    pub fn set_runway_lighting(
        &mut self,
        runway: Option<&LandingRunwayGeometry>,
        levels: Option<RunwayLightGroupLevels>,
    ) {
        if let (Some(runway), Some(levels)) = (runway, levels) {
            self.scene.set_weather_runway_lighting(Some(runway), levels);
        } else {
            self.scene.set_weather_runway(runway);
        }
    }

    /// Refresh fixture heights from the simulator's authoritative ground surface.
    pub fn update_runway_light_profile(&mut self, surface: &AuthoritativeWorldSurface) {
        self.scene.update_runway_light_profile(surface);
    }
}
