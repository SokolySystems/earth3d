//! One depth-tested draw on the host's OTW texture. Each signed point has
//! a single owner at the pinned building zoom and one immutable GPU slot.
mod gpu;
mod tiles;

use super::*;
use earth3d_core::{GeoBbox, ground::Window};
use sim_geo::Geodetic;
use sim_maplibre::{
    CelestialTwilight, RenderBody, anchor_enu_from_local_enu, clip_from_anchor_enu,
    local_enu_from_geodetic,
};
use sim_render::WeatherRenderFrame;
use std::{
    collections::BTreeMap,
    sync::{OnceLock, atomic::AtomicUsize},
};
use tiles::{Instance, Key};

pub(super) const TEMPLATE: &str = "https://sim.earth3d/otw/{z}/{x}/{y}";
struct Tiles {
    origin: Geodetic,
    capacity: usize,
    payload: u64,
    remaining: AtomicUsize,
    cells: BTreeMap<Key, OnceLock<Vec<Instance>>>,
}

const UNIFORM_BYTES: u64 = 96;
const INSTANCE_BYTES: u64 = std::mem::size_of::<Instance>() as u64;

fn payload([width, height]: [u32; 2], count: usize) -> Option<u64> {
    let depth = u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(4)?;
    let points = (count as u64).checked_mul(2 * INSTANCE_BYTES)?;
    depth.checked_add(points)?.checked_add(UNIFORM_BYTES)
}

impl Region {
    /// Limit additional OTW payload per new preview. Zero skips light
    /// extraction and depth resolve. Native scenery uses its own MapLibre pools.
    pub fn set_otw_street_budget(&mut self, bytes: u64) {
        self.otw_street_limit = Some(bytes);
    }
}

pub(super) struct Plan {
    pub(super) zoom: Option<u8>,
    pub(super) tier: CockpitDeviceTier,
    pub(super) size: [u32; 2],
    pub(super) limit: Option<u64>,
}

impl Plan {
    fn lamp_tiles<'a>(&self, regions: impl Iterator<Item = &'a Region>) -> Option<Tiles> {
        let zoom = self.zoom?;
        let (cap, default_bytes) = match self.tier {
            CockpitDeviceTier::Desktop => (65_536, 40 << 20),
            _ => (16_384, 10 << 20),
        };
        let mut count = 0usize;
        let mut cells = BTreeMap::new();
        let mut origin = None;
        for region in regions {
            let m = region.map.verified().manifest();
            let Some(info) = m.vector_layers.iter().find(|l| l.id == "street_lights") else {
                continue;
            };
            if !(info.minzoom..=info.maxzoom).contains(&zoom)
                || region
                    .layer
                    .pointer("/layout/visibility")
                    .and_then(Value::as_str)
                    == Some("none")
            {
                continue;
            }
            count = count.checked_add(info.feature_count)?;
            let [w, s, e, n] = m.bounds;
            let window = Window::new(GeoBbox::new(w, s, e, n)?, zoom)?;
            if window.count() > 256 || count > cap {
                return None;
            }
            origin.get_or_insert_with(|| Geodetic::from_degrees((s + n) * 0.5, (w + e) * 0.5, 0.));
            for key in window.tiles() {
                cells.entry(key).or_insert_with(OnceLock::new);
                if cells.len() > 256 {
                    return None;
                }
            }
        }
        let payload = payload(self.size, count)?;
        if count == 0 || payload > self.limit.unwrap_or(default_bytes) {
            return None;
        }
        Some(Tiles {
            origin: origin?,
            capacity: count,
            payload,
            remaining: AtomicUsize::new(count),
            cells,
        })
    }

    pub(super) fn prepare<'a>(
        &self,
        regions: impl Iterator<Item = &'a Region>,
        ground: &Arc<CatalogScenery>,
        loader: SharedLoader,
        gpu: &HostGpu,
        prefix: String,
    ) -> (SharedLoader, Option<City>) {
        let Some(data) = self.lamp_tiles(regions) else {
            return (loader, None);
        };
        let tiles = Arc::new(data);
        let source = SharedLoader::new(tiles::Loader {
            prefix,
            inner: loader,
            tiles: tiles.clone(),
            ground: ground.clone(),
        });
        let city = City {
            host: gpu.clone(),
            tiles,
            pass: None,
            sun: None,
            disabled: false,
            extinction: 3. / WeatherRenderFrame::CLEAR.visibility_m,
            drawn: 0,
        };
        (source, Some(city))
    }
}

pub(super) struct City {
    host: HostGpu,
    tiles: Arc<Tiles>,
    pass: Option<gpu::Pass>,
    sun: Option<([f64; 3], CelestialTwilight)>,
    disabled: bool,
    extinction: f32,
    drawn: u32,
}

impl Preview {
    /// Toggle inferred street lights independently of airport fixtures. Only bounded
    /// regions with signed curb points at the resident DEM zoom participate.
    pub fn set_street_lights(&mut self, enabled: bool) {
        if let Some(city) = &mut self.lamps {
            city.disabled = !enabled;
        }
    }

    /// Reserved light payload in bytes, including CPU and GPU points, uniform
    /// and 1x resolved depth, excluding driver, allocator and tile index overhead.
    #[must_use]
    pub fn street_payload_bytes(&self) -> u64 {
        self.lamps.as_ref().map_or(0, |city| city.tiles.payload)
    }

    /// Number of street light instances submitted on the last OTW frame, before depth testing.
    #[must_use]
    pub fn street_instances(&self) -> u32 {
        self.lamps.as_ref().map_or(0, |city| city.drawn)
    }
}

impl City {
    pub(super) fn set_sun(&mut self, sky: &CelestialSkyInput<'_>) {
        self.sun = Some((sky.sun_direction_ecef.normalize().to_array(), sky.twilight));
    }

    pub(super) fn set_weather(&mut self, weather: &WeatherRenderFrame) {
        let visibility = if weather.visibility_m.is_finite() {
            weather.visibility_m.clamp(65., 120_000.)
        } else {
            WeatherRenderFrame::CLEAR.visibility_m
        };
        let cloud = if weather.in_cloud_fraction.is_finite() {
            weather.in_cloud_fraction.clamp(0., 1.)
        } else {
            0.
        };
        self.extinction = 3. / visibility + 0.0065 * cloud;
    }

    pub(super) fn draw(&mut self, scene: &TruthSceneMap) {
        self.drawn = 0;
        let (Some((sun, band)), Some(eye), Some(target), Some(depth)) = (
            self.sun,
            scene.last_otw_stamp(),
            scene.otw_color_texture(),
            scene.otw_depth_view(),
        ) else {
            return;
        };
        if self.disabled || eye.render_body.radius_meters != RenderBody::EARTH.radius_meters {
            return;
        }
        let origin = &self.tiles.origin;
        let gain = native::lighting::street_gain(eye.anchor.lat_deg, eye.anchor.lon_deg, sun, band);
        if !gain.is_finite() || gain <= 0. {
            return;
        }
        let Some(delta) = local_enu_from_geodetic(&eye, origin, 0.) else {
            return;
        };
        let basis = anchor_enu_from_local_enu(&eye, origin.lat_deg(), origin.lon_deg());
        let transform = glam::DMat4::from_translation(delta) * glam::DMat4::from_mat3(basis);
        let clip = (clip_from_anchor_enu(&eye) * transform)
            .as_mat4()
            .to_cols_array_2d();
        let camera = (basis.transpose() * -delta).as_vec3().extend(0.).to_array();
        let params = [
            2. / target.width() as f32,
            2. / target.height() as f32,
            gain,
            self.extinction,
        ];
        let pass = self.pass.get_or_insert_with(|| {
            gpu::Pass::new(&self.host.device, target.format(), self.tiles.capacity)
        });
        pass.upload(&self.host.queue, &self.tiles);
        self.drawn = pass.render(&self.host, target, depth, clip, params, camera);
    }
}

#[cfg(test)]
mod tests;
