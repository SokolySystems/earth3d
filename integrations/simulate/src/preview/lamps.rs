//! Terrain-seated instances from the same vector tiles as the host's buildings.
//! Trees write reversed depth before additive street lights test against it.
mod gpu;
mod tiles;
mod upload;
pub use upload::StreetUploadBudget;
mod walls;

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
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Lamps,
    Trees,
    Windows,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Lamps => "street_lights",
            Self::Trees => "trees",
            Self::Windows => "buildings",
        }
    }
}

struct Tiles {
    kind: Kind,
    origin: Geodetic,
    capacity: usize,
    payload: u64,
    remaining: AtomicUsize,
    wall_radius_m: AtomicUsize,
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
    /// Limit shared lamp, tree, facade and depth bytes per OTW preview. Zero skips instance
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
    fn instances(
        &self,
        regions: &[&Region],
        kind: Kind,
        used: u64,
        points: usize,
    ) -> Option<Tiles> {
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
            let Some(info) = m.vector_layers.iter().find(|l| l.id == kind.name()) else {
                continue;
            };
            if (kind == Kind::Windows && !region.has_vector_windows())
                || !(info.minzoom..=info.maxzoom).contains(&zoom)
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
            if window.count() > 256 || count.checked_add(points)? > cap {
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
        if kind == Kind::Windows {
            count = count.checked_mul(walls::PER_BUILDING)?;
        }
        // Share the resolved depth texture across all instance layers.
        let payload = payload(if used == 0 { self.size } else { [0, 0] }, count)?;
        if count == 0 || used.checked_add(payload)? > self.limit.unwrap_or(default_bytes) {
            return None;
        }
        Some(Tiles {
            kind,
            origin: origin?,
            capacity: count,
            payload,
            remaining: AtomicUsize::new(count),
            wall_radius_m: AtomicUsize::new(0),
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
        let regions: Vec<_> = regions.collect();
        let lamps = self.instances(&regions, Kind::Lamps, 0, 0);
        let (bytes, points) = lamps.as_ref().map_or((0, 0), |t| (t.payload, t.capacity));
        let trees = self.instances(&regions, Kind::Trees, bytes, points);
        let bytes = bytes + trees.as_ref().map_or(0, |t| t.payload);
        let windows = self.facades(&regions, bytes);
        // Prepare night shaders before flight, sharing the same pipeline
        // across admitted cities. GPU buffers stay lazy until twilight.
        let facades = (!windows.is_empty())
            .then(|| gpu::compile(&gpu.device, OTW_FORMAT, Kind::Windows, false));
        let curbs = (facades.is_some() && lamps.is_some())
            .then(|| gpu::compile(&gpu.device, OTW_FORMAT, Kind::Lamps, false));
        let tiles: Vec<_> = trees
            .into_iter()
            .chain(lamps)
            .chain(windows)
            .map(Arc::new)
            .collect();
        if tiles.is_empty() {
            return (loader, None);
        }
        let source = SharedLoader::new(tiles::Loader {
            prefix,
            inner: loader,
            tiles: tiles.clone(),
            ground: ground.clone(),
        });
        let city = City {
            host: gpu.clone(),
            layers: tiles
                .into_iter()
                .map(|tiles| Layer {
                    prepared: match tiles.kind {
                        Kind::Trees => None,
                        Kind::Windows => facades.clone(),
                        Kind::Lamps => curbs.clone(),
                    },
                    tiles,
                    pass: None,
                    disabled: false,
                    active: false,
                    drawn: 0,
                    uploaded: 0,
                })
                .collect(),
            sun: None,
            extinction: 3. / WeatherRenderFrame::CLEAR.visibility_m,
        };
        (source, Some(city))
    }
}

pub(super) struct City {
    host: HostGpu,
    layers: Vec<Layer>,
    sun: Option<([f64; 3], CelestialTwilight)>,
    extinction: f32,
}

struct Layer {
    tiles: Arc<Tiles>,
    prepared: Option<wgpu::RenderPipeline>,
    pass: Option<gpu::Pass>,
    disabled: bool,
    active: bool,
    drawn: u32,
    uploaded: u32,
}

impl Preview {
    /// Toggle inferred street lights independently of airport fixtures. Only bounded
    /// regions with signed curb points at the resident DEM zoom participate.
    pub fn set_street_lights(&mut self, enabled: bool) {
        self.enable_layer(Kind::Lamps, enabled);
    }

    /// Toggle signed visual tree instances without changing the simulator terrain.
    pub fn set_trees(&mut self, enabled: bool) {
        self.enable_layer(Kind::Trees, enabled);
    }

    fn enable_layer(&mut self, kind: Kind, enabled: bool) {
        if let Some(city) = &mut self.lamps {
            for layer in city.layers.iter_mut().filter(|l| l.tiles.kind == kind) {
                layer.disabled = !enabled;
            }
        }
    }

    fn instances(&self, kind: Kind) -> u32 {
        self.lamps
            .as_ref()
            .into_iter()
            .flat_map(|city| &city.layers)
            .filter(|l| l.tiles.kind == kind)
            .map(|l| l.drawn)
            .sum()
    }

    /// Tree instances submitted before frustum and depth rejection.
    #[must_use]
    pub fn tree_instances(&self) -> u32 {
        self.instances(Kind::Trees)
    }

    /// Combined tree, lamp and facade instance uploads on the last frame, excluding uniforms.
    #[must_use]
    pub fn street_upload_bytes(&self) -> u64 {
        self.lamps.as_ref().map_or(0, |city| {
            city.layers
                .iter()
                .map(|l| u64::from(l.uploaded) * INSTANCE_BYTES)
                .sum()
        })
    }

    /// Decoded instance bytes waiting for upload on layers active in the
    /// last frame. Does not count pending fetches, decodes or uniform writes.
    /// Disabled layers, daytime lights and distant facades do not hold up startup.
    #[must_use]
    pub fn pending_street_bytes(&self) -> u64 {
        self.lamps
            .iter()
            .flat_map(|city| &city.layers)
            .filter(|layer| layer.active)
            .map(|layer| {
                let ready: usize = layer
                    .tiles
                    .cells
                    .values()
                    .filter_map(OnceLock::get)
                    .map(Vec::len)
                    .sum();
                ready.saturating_sub(layer.drawn as usize) as u64 * INSTANCE_BYTES
            })
            .sum()
    }

    /// Reserved street payload in bytes, including CPU and GPU instances, uniform
    /// and 1x resolved depth, excluding driver, allocator and tile index overhead.
    #[must_use]
    pub fn street_payload_bytes(&self) -> u64 {
        self.lamps
            .as_ref()
            .map_or(0, |city| city.layers.iter().map(|l| l.tiles.payload).sum())
    }

    /// Number of street light instances submitted on the last OTW frame, before depth testing.
    #[must_use]
    pub fn street_instances(&self) -> u32 {
        self.instances(Kind::Lamps)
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

    pub(super) fn draw(&mut self, scene: &TruthSceneMap, mut budget: StreetUploadBudget) {
        for layer in &mut self.layers {
            layer.active = false;
            layer.drawn = 0;
            layer.uploaded = 0;
        }
        let (Some((sun, band)), Some(eye), Some(target), Some(depth)) = (
            self.sun,
            scene.last_otw_stamp(),
            scene.otw_color_texture(),
            scene.otw_depth_view(),
        ) else {
            return;
        };
        if !glam::DVec3::from_array(sun).is_finite()
            || eye.render_body.radius_meters != RenderBody::EARTH.radius_meters
        {
            return;
        }
        let (streets, windows) =
            native::lighting::night_gains(eye.anchor.lat_deg, eye.anchor.lon_deg, sun, band);
        for layer in &mut self.layers {
            let gain = if layer.tiles.kind == Kind::Windows {
                windows
            } else {
                streets
            };
            if layer.disabled
                || (layer.tiles.kind != Kind::Trees && (!gain.is_finite() || gain <= 0.))
            {
                continue;
            }
            let origin = &layer.tiles.origin;
            let Some(delta) = local_enu_from_geodetic(&eye, origin, 0.) else {
                continue;
            };
            if !layer.tiles.in_range(delta.length()) {
                continue;
            }
            layer.active = true;
            if budget.exhausted() && layer.pass.is_none() {
                continue;
            }
            let basis = anchor_enu_from_local_enu(&eye, origin.lat_deg(), origin.lon_deg());
            let transform = glam::DMat4::from_translation(delta) * glam::DMat4::from_mat3(basis);
            let clip = (clip_from_anchor_enu(&eye) * transform)
                .as_mat4()
                .to_cols_array_2d();
            let camera = (basis.transpose() * -delta)
                .as_vec3()
                .extend(target.height() as f32 * 0.5)
                .to_array();
            let params = layer
                .tiles
                .parameters(&eye, target, gain, self.extinction, sun);
            let pass = layer.pass.get_or_insert_with(|| {
                gpu::Pass::new(
                    &self.host.device,
                    target.format(),
                    &layer.tiles,
                    depth,
                    layer.prepared.take(),
                )
            });
            layer.uploaded = pass.upload(&self.host.queue, &layer.tiles, &mut budget);
            layer.drawn = pass.render(&self.host, target, depth, clip, params, camera);
        }
    }
}

impl Tiles {
    fn parameters(
        &self,
        eye: &ConformalFrameStamp,
        target: &wgpu::Texture,
        gain: f32,
        extinction: f32,
        sun: [f64; 3],
    ) -> [f32; 4] {
        match self.kind {
            Kind::Windows => {
                let f = &eye.external_view.frustum;
                [
                    (f.near / (1. - f.near / f.far)) as f32,
                    walls::RANGE_M,
                    gain,
                    extinction,
                ]
            }
            Kind::Lamps => [
                2. / target.width() as f32,
                2. / target.height() as f32,
                gain,
                extinction,
            ],
            Kind::Trees => {
                let frame = sim_geo::LocalFrame::at(&self.origin);
                let sun = glam::DVec3::from_array(sun);
                [
                    sun.dot(frame.east()) as f32,
                    sun.dot(frame.north()) as f32,
                    sun.dot(frame.up()) as f32,
                    extinction,
                ]
            }
        }
    }
}

#[cfg(test)]
mod tests;
