//! Composite local weather once over the resolved city, including terrain and
//! all emissive geometry. Clear air needs no depth target or extra draws.
mod gpu;
#[cfg(test)]
mod tests;

use super::{ConformalFrameStamp, HeadlessEnvironment, Plugin};
use maplibre::{
    context::MapContext,
    kernel::Kernel,
    plugin::PluginError,
    render::{Renderer, draw_graph::node::DEPTH_COPY},
    schedule::{RenderStageLabel, Schedule},
    tcs::world::World,
};
use sim_render::WeatherRenderFrame;
use std::{cell::Cell, rc::Rc};

const PASS: &str = "earth3d-air";
type Params = [f32; 20];

#[derive(Clone, Default)]
pub(super) struct Air {
    pub(super) weather: WeatherRenderFrame,
    daylight: f32,
    inputs: Rc<Cell<[Option<Params>; 2]>>,
}

impl Air {
    fn pair(
        &self,
        eye: &ConformalFrameStamp,
        right: Option<&ConformalFrameStamp>,
    ) -> [Option<Params>; 2] {
        [Some(eye), right]
            .map(|view| view.and_then(|v| parameters(&self.weather, v, self.daylight)))
    }

    pub(super) fn unchanged(
        &self,
        eye: &ConformalFrameStamp,
        right: Option<&ConformalFrameStamp>,
    ) -> bool {
        self.inputs.get() == self.pair(eye, right)
    }

    pub(super) fn update(
        &mut self,
        eye: &ConformalFrameStamp,
        right: Option<&ConformalFrameStamp>,
        daylight: f32,
    ) -> bool {
        self.daylight = daylight;
        let pair = self.pair(eye, right);
        self.inputs.set(pair);
        pair[0].is_some()
    }
}

fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn parameters(w: &WeatherRenderFrame, eye: &ConformalFrameStamp, daylight: f32) -> Option<Params> {
    let visibility = finite(w.visibility_m, 50_000.0).clamp(65.0, 120_000.0);
    let haze = finite(w.aerosol_optical_depth, 0.05).clamp(0.0, 16.0);
    let cloud = finite(w.in_cloud_fraction, 0.0).clamp(0.0, 1.0);
    let rain = if matches!(w.precip_kind, 1 | 2 | 5) {
        finite(w.precip_rate_mm_h, 0.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let clear = visibility >= 45_000.0 && haze <= 0.12 && cloud == 0.0;
    if clear && rain == 0.0 {
        return None;
    }
    let f = eye.external_view.frustum;
    let up = eye.external_view.view.z;
    let mut tint = [0.014, 0.019, 0.030];
    for ((value, day), default) in tint
        .iter_mut()
        .zip(w.fog_color_linear)
        .zip(WeatherRenderFrame::CLEAR.fog_color_linear)
    {
        *value += (finite(day, default).clamp(0.0, 1.0) - *value) * daylight;
    }
    let [r, g, b] = tint;
    let [vx, vy, _] = w.wind_relative_camera_m_s;
    let time = if rain > 0.0 {
        finite(w.sim_time_s, 0.0)
    } else {
        0.0
    };
    // Simulate's world fog uses 5% transmittance at the reported visibility.
    let extinction = if clear {
        0.0
    } else {
        3.0 / visibility + 0.000018 * haze
    };
    Some([
        r,
        g,
        b,
        extinction,
        f.left as f32,
        f.right as f32,
        f.top as f32,
        f.bottom as f32,
        f.near as f32,
        f.far as f32,
        cloud,
        daylight,
        up.x as f32,
        up.y as f32,
        -up.z as f32,
        eye.anchor.altitude_msl_m as f32,
        time,
        rain,
        finite(vx, 0.0).clamp(-60.0, 60.0),
        finite(vy, 0.0).clamp(-60.0, 60.0),
    ])
}

impl Plugin<HeadlessEnvironment> for Air {
    fn build(
        &self,
        schedule: &mut Schedule,
        _: Rc<Kernel<HeadlessEnvironment>>,
        world: &mut World,
        renderer: &mut Renderer,
    ) -> Result<(), PluginError> {
        world.resources.insert(gpu::State::default());
        let inputs = self.inputs.clone();
        schedule.add_system_to_stage(RenderStageLabel::Queue, move |ctx: &mut MapContext| {
            let index = super::stereo::eye_index(&ctx.world);
            if let Some(state) = ctx.world.resources.get_mut::<gpu::State>() {
                state.prepare(&ctx.renderer, inputs.get(), index);
            }
            Ok(())
        })?;
        let graph = &mut renderer.render_graph;
        graph.add_node(PASS, gpu::Pass)?;
        graph.add_node_edge(DEPTH_COPY, PASS)?;
        Ok(())
    }
}

pub(super) fn uniform_bytes(resources: &maplibre::render::RenderResources) -> u64 {
    if matches!(
        resources.depth_readout_texture,
        maplibre::render::eventually::Eventually::Initialized(_)
    ) {
        std::mem::size_of::<Params>() as u64
    } else {
        0
    }
}

pub(super) fn extra_draws(ctx: &MapContext) -> u32 {
    gpu::draws(&ctx.world)
}
