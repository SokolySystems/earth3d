//! Optional application-owned scenery in the native visual slot.
mod decode;
mod gpu;
mod schedule;
pub use schedule::LandmarkBudget;
#[cfg(test)]
mod tests;

use super::{ConformalFrameStamp, HeadlessEnvironment, Plugin};
use glam::{DMat4, DVec3};
use maplibre::{
    context::MapContext,
    kernel::Kernel,
    plugin::PluginError,
    render::{PassDrawHooks, PassHookPoint, Renderer},
    schedule::{RenderStageLabel, Schedule},
    tcs::world::World,
};
use sim_geo::Geodetic;
use sim_maplibre::{anchor_enu_from_local_enu, clip_from_anchor_enu, local_enu_from_geodetic};
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// Failures preparing the application-supplied static landmark profile.
#[derive(Debug, thiserror::Error)]
pub enum LandmarkError {
    /// Invalid binary glTF container.
    #[error("invalid landmark GLB")]
    Binary(#[from] gltf::Error),
    /// Invalid JSON data.
    #[error("invalid landmark metadata")]
    Metadata(#[from] serde_json::Error),
    /// Only local pack-landmark pairs with GPU instancing are supported.
    #[error("expected an earth3d instanced landmark with aligned Y-up LODs")]
    Profile,
    /// Even the coarse geometry exceeds the host allocation.
    #[error("landmark requires at least {needed} buffer bytes, available {available}")]
    Budget {
        /// Coarse geometry and lighting uniform bytes.
        needed: u64,
        /// Host-provided allocation.
        available: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum BufferId {
    Geometry(usize),
    Palette(usize),
}

#[derive(Clone)]
struct Stream {
    id: BufferId,
    data: Arc<[u8]>,
}

#[derive(Clone)]
struct Level {
    geometry: Stream,
    palette: Stream,
    batches: Vec<decode::Batch>,
    triangles: u64,
}

/// Prevalidated two-level local layer. Buffers are shared on the CPU across camera views.
#[derive(Clone)]
pub struct Landmark(Arc<Asset>);

#[derive(Clone)]
struct Asset {
    origin: Geodetic,
    from_ecef: glam::DMat3,
    center: DVec3,
    radius: f64,
    error: f64,
    coarse: Level,
    fine: Option<Level>,
}

impl Landmark {
    /// Decode trusted application assets from `pack-landmark --instances` without resolving
    /// any URIs. The anchor height uses the simulator's MSL datum. Map linear base RGB8 and local Y-up part offset
    /// to linear night emission RGB8 with the same palette for both LODs. Reserve a
    /// geometry and uniform buffer budget per view. Fine detail is optional.
    pub fn decode(
        tileset: &[u8],
        coarse: &[u8],
        fine: Option<&[u8]>,
        buffer_limit: u64,
        emission: impl Fn([u8; 3], [f32; 3]) -> [u8; 3],
    ) -> Result<Self, LandmarkError> {
        let (origin, center, radius, error) = anchor(tileset)?;
        let uniform = std::mem::size_of::<Params>() as u64;
        let coarse = decode::level(coarse, uniform, buffer_limit, &emission)?;
        let reserved =
            uniform + coarse.geometry.data.len() as u64 + coarse.palette.data.len() as u64;
        let fine = match fine.map(|bytes| decode::level(bytes, reserved, buffer_limit, &emission)) {
            None | Some(Err(LandmarkError::Budget { .. })) => None,
            Some(result) => Some(result?),
        };
        if fine
            .as_ref()
            .is_some_and(|lod| lod.triangles <= coarse.triangles)
        {
            return Err(LandmarkError::Profile);
        }
        let enu = earth3d_core::enu_to_ecef_matrix(origin.lon_deg(), origin.lat_deg(), 0.);
        let from_ecef = glam::DMat3::from_mat4(DMat4::from_cols_array(&enu)).transpose();
        Ok(Self(Arc::new(Asset {
            from_ecef,
            origin,
            center,
            radius,
            error,
            coarse,
            fine,
        })))
    }
}

fn anchor(bytes: &[u8]) -> Result<(Geodetic, DVec3, f64, f64), LandmarkError> {
    let bad = LandmarkError::Profile;
    if bytes.len() > 65536 {
        return Err(bad);
    }
    let doc: serde_json::Value = serde_json::from_slice(bytes)?;
    let root = doc.get("root").ok_or(LandmarkError::Profile)?;
    let required = |path: &str| root.pointer(path).ok_or(LandmarkError::Profile);
    let [x, y, z, r]: [f64; 4] =
        serde_json::from_value(required("/boundingVolume/sphere")?.clone())?;
    let error = required("/geometricError")?
        .as_f64()
        .ok_or(LandmarkError::Profile)?;
    if doc
        .pointer("/asset/version")
        .and_then(serde_json::Value::as_str)
        != Some("1.1")
        || doc
            .pointer("/asset/gltfUpAxis")
            .and_then(serde_json::Value::as_str)
            != Some("Y")
        || root
            .get("children")
            .and_then(serde_json::Value::as_array)
            .is_none_or(|nodes| nodes.len() != 1)
        || DVec3::new(x, y, z).length() > 20000.0
        || r <= 0.0
        || r > 20000.0
        || error <= 0.0
        || required("/refine")? != "REPLACE"
        || required("/content/uri")? != "coarse.glb"
        || required("/children/0/content/uri")? != "fine.glb"
        || required("/children/0/geometricError")?.as_f64() != Some(0.)
        || required("/children/0/boundingVolume")? != required("/boundingVolume")?
        || root.pointer("/children/0/transform").is_some()
    {
        return Err(bad);
    }
    let m: [f64; 16] = serde_json::from_value(required("/transform")?.clone())?;
    let mat = DMat4::from_cols_array(&m);
    let lat = mat.z_axis.z.clamp(-1., 1.).asin().to_degrees();
    let lon = (-mat.x_axis.x).atan2(mat.x_axis.y).to_degrees();
    let zero = DVec3::from_array(earth3d_core::geodetic_to_ecef(lon, lat, 0.));
    let altitude = (mat.w_axis.truncate() - zero).dot(mat.z_axis.truncate());
    let reference = earth3d_core::enu_to_ecef_matrix(lon, lat, altitude);
    if !altitude.is_finite()
        || altitude.abs() > 100_000.
        || !mat.abs_diff_eq(DMat4::from_cols_array(&reference), 0.00001)
    {
        return Err(bad);
    }
    Ok((
        Geodetic::from_degrees(lat, lon, altitude),
        DVec3::new(x, y, z),
        r,
        error,
    ))
}

/// Geometry issued through the MapLibre pass and buffer traffic for the latest frame.
#[derive(Default, Clone, Copy, Debug)]
pub struct LandmarkStats {
    /// Unique placements drawn in either eye.
    pub drawn_sites: usize,
    /// Visible placements omitted to enforce the view's limits.
    pub deferred_sites: usize,
    /// Drawn placements using the detailed representation.
    pub fine_sites: usize,
    /// Distinct geometry buffers including cached inactive levels.
    pub geometry_buffers: usize,
    /// Distinct base colour and night emission buffers, including inactive levels.
    pub palette_buffers: usize,
    /// At least one active fine representation.
    pub fine: bool,
    /// Instanced draw calls.
    pub draws: u32,
    /// Triangles including repeated instances and both eyes.
    pub triangles: u64,
    /// Allocated geometry and uniform bytes, including cached inactive detail.
    pub resident_bytes: u64,
    /// Bytes uploaded in advance for a deferred representation this frame.
    pub staged_bytes: u64,
    /// All writes this frame, including staging, palettes and uniforms.
    pub upload_bytes: u64,
}

type Params = [f32; 24];
type Projections = [Option<Params>; 2];

/// Immutable placements prepared on a worker, shareable across camera views.
/// Geometry and appearance are interned independently so different night
/// palettes can reference the same mesh and instance transforms.
#[derive(Clone, Default)]
pub struct LandmarkSet(Arc<[Landmark]>);

impl LandmarkSet {
    /// Intern equal lighting and geometry streams once, outside the frame loop.
    pub fn new(sites: impl IntoIterator<Item = Landmark>) -> Self {
        let mut geometry = std::collections::HashMap::new();
        let mut palettes = std::collections::HashMap::new();
        let sites = sites
            .into_iter()
            .map(|mut site| {
                let asset = Arc::make_mut(&mut site.0);
                for level in std::iter::once(&mut asset.coarse).chain(asset.fine.iter_mut()) {
                    level.geometry.intern(&mut geometry);
                    level.palette.intern(&mut palettes);
                }
                site
            })
            .collect();
        Self(sites)
    }
}

impl Stream {
    fn intern(&mut self, pool: &mut std::collections::HashMap<Arc<[u8]>, BufferId>) {
        if let Some((data, id)) = pool.get_key_value(&self.data) {
            self.data = data.clone();
            self.id = *id;
        } else {
            self.id = match self.id {
                BufferId::Geometry(_) => BufferId::Geometry(pool.len()),
                BufferId::Palette(_) => BufferId::Palette(pool.len()),
            };
            pool.insert(self.data.clone(), self.id);
        }
    }
}

impl Level {
    fn streams(&self) -> [&Stream; 2] {
        [&self.geometry, &self.palette]
    }
}

#[derive(Default, Clone)]
pub(super) struct Layer {
    pub(super) sites: LandmarkSet,
    pub(super) budget: LandmarkBudget,
    pub(super) lights_off: bool,
    pub(super) allocation: super::allocation::Allocation,
    height: u32,
    frame: Rc<RefCell<Frame>>,
}

#[derive(Default)]
struct Frame {
    stereo: bool,
    sites: LandmarkSet,
    budget: LandmarkBudget,
    visible: Vec<Candidate>,
}

struct Candidate {
    index: usize,
    params: Projections,
    diameter: f64,
    error_px: f64,
}

impl Layer {
    pub(super) fn new(height: u32) -> Self {
        Self {
            height,
            ..Self::default()
        }
    }

    pub(super) fn update(
        &self,
        eye: &ConformalFrameStamp,
        right: Option<&ConformalFrameStamp>,
        daylight: f32,
        sun: DVec3,
    ) {
        let mut frame = self.frame.borrow_mut();
        frame.sites = self.sites.clone();
        frame.stereo = right.is_some();
        frame.budget = self.budget;
        frame.visible.clear();
        if self.sites.0.is_empty() {
            return;
        }
        let eyes = [Some(eye), right].map(|eye| {
            let eye = eye?;
            let f = eye.external_view.frustum;
            let focal = f64::from(self.height) / (f.top + f.bottom);
            (focal.is_finite() && focal > 0.).then(|| (eye, clip_from_anchor_enu(eye), focal))
        });
        let emission = if self.lights_off { 0. } else { 1. - daylight };
        for (index, asset) in self.sites.0.iter().enumerate() {
            let mut candidate = Candidate {
                index,
                params: [None; 2],
                diameter: 0.,
                error_px: 0.,
            };
            // A single representation must satisfy the more demanding eye,
            // even when a silhouette only enters the secondary frustum.
            for (params, view) in candidate.params.iter_mut().zip(eyes) {
                if let Some(view) = view
                    && let Some((values, diameter, error)) =
                        project(view, &asset.0, sun, daylight, emission)
                {
                    *params = Some(values);
                    candidate.diameter = candidate.diameter.max(diameter);
                    candidate.error_px = candidate.error_px.max(error);
                }
            }
            if candidate.params.iter().any(Option::is_some) {
                frame.visible.push(candidate);
            }
        }
    }
}

fn project(
    (eye, projection, focal): (&ConformalFrameStamp, DMat4, f64),
    site: &Asset,
    sun: DVec3,
    daylight: f32,
    emission: f32,
) -> Option<(Params, f64, f64)> {
    let f = eye.external_view.frustum;
    let offset = local_enu_from_geodetic(eye, &site.origin, 0.)?;
    let basis = anchor_enu_from_local_enu(eye, site.origin.lat_deg(), site.origin.lon_deg());
    let center = offset + basis * site.center;
    let clip = projection * center.extend(1.);
    let diameter = 2. * site.radius * focal / clip.w.max(f.near);
    if clip.w + site.radius < f.near
        || diameter < 1.
        || clip.w - site.radius > f.far
        || [0, 1].into_iter().any(|i| {
            projection.row(i).dot(center.extend(1.)).abs()
                > clip.w + site.radius * (projection.row(i).truncate().length() + 1.)
        })
    {
        return None;
    }
    let error_px = site.error * focal / (clip.w - site.radius).max(f.near);
    let m = projection * DMat4::from_translation(offset) * DMat4::from_mat3(basis);
    let dir = (site.from_ecef * sun).normalize_or(DVec3::Z);
    let mut params = [0.; 24];
    let (matrix, light) = params.split_at_mut(16);
    matrix.copy_from_slice(&m.as_mat4().to_cols_array());
    light.copy_from_slice(&[
        dir.x as f32,
        dir.y as f32,
        dir.z as f32,
        daylight,
        emission,
        0.,
        0.,
        0.,
    ]);
    Some((params, diameter, error_px))
}

impl Plugin<HeadlessEnvironment> for Layer {
    fn build(
        &self,
        schedule: &mut Schedule,
        _: Rc<Kernel<HeadlessEnvironment>>,
        world: &mut World,
        _: &mut Renderer,
    ) -> Result<(), PluginError> {
        world.resources.insert(gpu::State::default());
        let frame = self.frame.clone();
        let allocation = self.allocation.clone();
        schedule.add_system_to_stage(
            RenderStageLabel::PhaseSort,
            move |ctx: &mut MapContext| {
                if super::stereo::eye_index(&ctx.world) == 0 {
                    let mut frame = frame.borrow_mut();
                    frame.budget = allocation.admit(ctx, frame.stereo, frame.budget);
                    if let Some(state) = ctx.world.resources.get_mut::<gpu::State>() {
                        state.prepare(&ctx.renderer, &frame);
                        let sites = state.stats;
                        allocation.warm(ctx, sites);
                    }
                }
                Ok(())
            },
        )?;
        if world.resources.get::<PassDrawHooks>().is_none() {
            world.resources.insert(PassDrawHooks::new());
        }
        if let Some(hooks) = world.resources.get_mut::<PassDrawHooks>() {
            hooks.register_conditional(PassHookPoint::TranslucentPassEnd, gpu::visible, gpu::draw);
        }
        Ok(())
    }
}

pub(super) fn stats(ctx: &MapContext) -> LandmarkStats {
    ctx.world
        .resources
        .get::<gpu::State>()
        .map(|s| s.stats)
        .unwrap_or_default()
}
