//! A scenery-only MapLibre world using the host camera and GPU. The simulator's
//! multi-slot truth map owns its plugin list and cannot accept a mesh plugin.

mod air;
mod allocation;
pub use allocation::{SceneryBudget, SceneryPools, SceneryStats};
mod grounding;
mod idle;
mod landmark;
pub use landmark::{Landmark, LandmarkBudget, LandmarkError, LandmarkSet, LandmarkStats};
pub(super) mod lighting;
mod stereo;
mod streets;
mod windows;

use super::*;
use earth3d_publish::library::ArchiveProfile;
use maplibre::{
    background::BackgroundPlugin,
    celestial::{EcefDirection, TwilightBand},
    headless::{
        CoveringPolicy, MultiViewFrame, SharedMapAssets, SlotView, ViewSlotConfig, ViewSlotEntry,
        ViewSlotId, create_headless_renderer_on_host_gpu_with_shared_assets,
        environment::HeadlessEnvironment,
        map::{HeadlessMap, readback},
    },
    map::{RenderPlugin, TerrainPlugin},
    plugin::Plugin,
    raster::{DefaultRasterTransferables, RasterPlugin},
    render::frame_signals::FrameStats,
    terrain::transferables::DefaultDemTransferables,
    vector::{DefaultVectorTransferables, VectorPlugin},
    window::PhysicalSize,
};
use sim_maplibre::{supply_catalog_dem_synchronously, supply_catalog_ortho_synchronously};
use tokio::runtime::Handle;

/// Building representation selected before allocating a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildingFormat {
    /// Standard footprint extrusions.
    Mvt,
    /// Whole buildings with triangulated walls and roofs, relative to ground.
    Mlt,
}

/// Host policy shared by preflight and scenery creation.
#[derive(Clone)]
pub struct NativeOptions {
    /// Only desktop pools are sized for the dense mesh preview.
    pub tier: CockpitDeviceTier,
    /// Meshes are optional. Extrusions always use the vector archive.
    pub preferred: BuildingFormat,
    /// Share across all maps competing for archive I/O.
    pub budget: ReadBudget,
}

impl Region {
    /// Prefer meshes only when the release, decoder and budget agree. Unversioned
    /// mesh archives keep their MVT fallback. The transport still checks each read.
    pub fn select_format(&self, options: &NativeOptions) -> Result<BuildingFormat, PreviewError> {
        let limit = u64::from(options.budget.capacity_bytes()).min(transport::MAX_RANGE);
        if options.preferred == BuildingFormat::Mlt
            && matches!(options.tier, CockpitDeviceTier::Desktop)
            && cfg!(feature = "mlt")
            && self
                .mesh
                .as_ref()
                .is_some_and(|(_, profile)| compatible_mesh(profile, limit))
        {
            return Ok(BuildingFormat::Mlt);
        }
        if self
            .vector_profile
            .max_tile_bytes
            .is_some_and(|bytes| bytes > limit)
        {
            return Err(PreviewError::RangeLimit {
                region: self.map.verified().manifest().region_id.clone(),
                limit,
            });
        }
        Ok(BuildingFormat::Mvt)
    }

    // The custom shader owns color alpha only for our opaque building layer.
    // Leave generic styles and the simulator's independent truth map alone.
    fn has_vector_windows(&self) -> bool {
        self.layer.get("id").and_then(Value::as_str) == Some("buildings")
            && self
                .layer
                .get("paint")
                .and_then(|paint| paint.get("fill-extrusion-opacity"))
                .and_then(Value::as_f64)
                == Some(1.0)
            && self
                .map
                .verified()
                .manifest()
                .vector_layers
                .iter()
                .any(|l| l.id == "buildings" && l.fields.iter().any(|f| f.name == "window_v1"))
    }

    fn footprint_zoom(&self, tier: CockpitDeviceTier, dem: u8) -> Option<u8> {
        let base = self.pinned_zoom(dem)?;
        let candidate = compact_zoom(tier, base, self.vector_profile.max_zoom);
        if candidate == base {
            return Some(base);
        }
        let supports = |id| {
            self.map
                .has_vector_layer(earth3d_core::ArtifactKind::Pmtiles, id, candidate)
        };
        let layers = &self.map.verified().manifest().vector_layers;
        let covered = layers
            .iter()
            .filter(|l| matches!(l.id.as_str(), "buildings" | "street_lights"))
            .all(|l| (l.minzoom..=l.maxzoom).contains(&candidate) && supports(&l.id));
        Some(if covered { candidate } else { base })
    }

    fn native_style(
        &self,
        format: BuildingFormat,
        tier: CockpitDeviceTier,
        endpoints: &SceneryEndpoints,
    ) -> Result<(Style, String), PreviewError> {
        if format == BuildingFormat::Mvt {
            let mut layer = self.layer.clone();
            if self.has_vector_windows()
                && let Some(fields) = layer.get_mut("paint").and_then(Value::as_object_mut)
            {
                fields.insert("fill-extrusion-color".into(), windows::paint());
            }
            let zoom = self.footprint_zoom(tier, endpoints.dem_maxzoom);
            let style = self.vector_style(endpoints, layer, None, zoom)?;
            return Ok((style, self.archive.clone()));
        }
        let (archive, profile) = self.mesh.as_ref().ok_or_else(|| {
            PreviewError::Buildings(self.map.verified().manifest().region_id.clone())
        })?;
        let manifest = self.map.verified().manifest();
        let zoom = mesh_zoom(profile);
        let source = json!({
            "type":"vector", "tiles":[format!("pmtiles://{archive}/{{z}}/{{x}}/{{y}}")],
            "minzoom":zoom,"maxzoom":zoom,
            "bounds":manifest.bounds,"attribution":manifest.attribution,
        });
        let mut style = offline_style(endpoints)?;
        style.add_source("earth3d", serde_json::from_value(source)?)?;
        style.add_layer(
            json!({
                "id":"buildings-meshes","type":"mesh","source":"earth3d","source-layer":"landmarks",
                "paint":{"mesh-color":["match",["get","part"],"roof",
                    ["to-color",["get","roof_rgb"],"#8a9199"],
                    "wall", windows::paint(),
                    ["to-color",["get","facade_rgb"],"#9aa4b2"]]}
            }),
            None,
        )?;
        Ok((style, archive.clone()))
    }

    /// Create a native MapLibre scenery view on a host device. Keep the supplied
    /// Tokio runtime alive while the map streams. Optional street points share the building read budget.
    pub fn native_scenery(
        &self,
        gpu: HostGpu,
        workers: Handle,
        size: [u32; 2],
        scenery: Arc<CatalogScenery>,
        options: NativeOptions,
    ) -> Result<NativeScenery, PreviewError> {
        let format = self.select_format(&options)?;
        let NativeOptions { tier, budget, .. } = options;
        let endpoints = catalog_endpoints(&scenery);
        let (mut style, archive) = self.native_style(format, tier, &endpoints)?;
        lighting::configure(&mut style)?;
        let streets = self.add_streets(&mut style, format, &budget, endpoints.dem_maxzoom)?;
        let loader = transport::Offline {
            budget: budget.clone(),
            catalog: CatalogTileLoader::new(scenery.clone()),
            map: self.map.clone(),
            archive,
            street_archive: matches!(streets, streets::Source::Footprints(_))
                .then(|| self.archive.clone()),
        };
        let assets = SharedMapAssets::with_loader(SharedLoader::new(loader)).with_asset_cache(
            maplibre::sdf::assets::AssetCache::with_budget(tier.shared_asset_cache_bytes()),
        );
        let [width, height] = size;
        let size = PhysicalSize::new(width, height)
            .ok_or(MapAdapterError::InvalidViewportSize { width, height })?;
        let _context = workers.enter();
        let settings = tier.truth_scene_settings(wgpu::TextureFormat::Rgba8UnormSrgb);
        let drapes = allocation::Drapes::new(settings.terrain_drape_size);
        let (kernel, renderer) =
            create_headless_renderer_on_host_gpu_with_shared_assets(16, 16, gpu, settings, &assets)
                .map_err(|source| MapAdapterError::RendererInit { source })?;
        let air = air::Air::default();
        let landmark = landmark::Layer::new(height);
        let mut map = HeadlessMap::new(
            style,
            renderer,
            kernel,
            plugins(
                format,
                scenery.clone(),
                self.map.verified().manifest().bounds,
                self.has_vector_windows(),
                streets != streets::Source::Disabled,
                air.clone(),
                landmark.clone(),
            ),
        )
        .map_err(|source| MapAdapterError::Assemble { source })?;
        map.set_atmosphere(true);
        map.set_available_memory(tier.available_memory_bytes());
        map.set_drape_budget(tier.otw_drape_budget());
        supply_catalog_dem_synchronously(&mut map, &scenery)?;
        supply_catalog_ortho_synchronously(&mut map, &scenery, "ortho")?;
        let slot = map.register_view_slot(ViewSlotConfig {
            size,
            depth_readout: false,
        });
        drop(_context);
        Ok(NativeScenery {
            map,
            still: None,
            drapes,
            workers,
            slot,
            size,
            right: None,
            lighting: lighting::Buildings::default(),
            air,
            landmark,
            format,
            budget,
        })
    }
}

// A dense tile can consume most of the low-memory cache on return. Split
// only within the three unfiltered levels, keeping the last level unused
// to preserve distant buildings in pitched views. PinnedGround samples the
// same catalog even when a footprint tile is smaller than a DEM tile.
fn compact_zoom(tier: CockpitDeviceTier, base: u8, max: u8) -> u8 {
    // Keep the pitched view within the skyline coverage measured at Z14.
    if tier != CockpitDeviceTier::Desktop && base < 14 && base + 2 == max {
        base + 1
    } else {
        base
    }
}

// Each zoom duplicates every building. A single level avoids cycling duplicate
// geometry through the pool. The penultimate level keeps the pitched camera's
// mid-distance skyline that the finest-only covering misses.
fn mesh_zoom(profile: &ArchiveProfile) -> u8 {
    profile.max_zoom.saturating_sub(1).max(profile.min_zoom)
}

fn compatible_mesh(profile: &ArchiveProfile, limit: u64) -> bool {
    profile.mlt_layer_tag == Some(2)
        && profile.min_zoom <= profile.max_zoom
        && profile.max_zoom <= 30
        && profile
            .max_tile_bytes
            .is_some_and(|size| (1..=limit).contains(&size))
}

fn plugins(
    format: BuildingFormat,
    catalog: Arc<CatalogScenery>,
    bounds: [f64; 4],
    vector_windows: bool,
    streets: bool,
    air: air::Air,
    landmark: landmark::Layer,
) -> Vec<Box<dyn Plugin<HeadlessEnvironment>>> {
    let mut list: Vec<Box<dyn Plugin<HeadlessEnvironment>>> = vec![
        Box::new(RenderPlugin),
        Box::new(maplibre::starfield::StarfieldPlugin),
        Box::new(BackgroundPlugin),
        Box::new(RasterPlugin::<DefaultRasterTransferables>::default()),
        Box::new(VectorPlugin::<DefaultVectorTransferables>::default()),
    ];
    // Both representations use the same immutable host elevation catalog.
    list.push(Box::new(grounding::PinnedGround(catalog, format)));
    if format == BuildingFormat::Mlt {
        list.push(Box::new(maplibre::mesh::MeshPlugin::<
            DefaultVectorTransferables,
        >::default()));
    }
    if format == BuildingFormat::Mlt || vector_windows || streets {
        list.push(Box::new(windows::Facades {
            bounds,
            vector_windows,
        }));
    }
    list.push(Box::new(TerrainPlugin::<DefaultDemTransferables>::default()));
    list.push(Box::new(landmark));
    list.push(Box::new(air));
    list
}

/// Isolated native scene using a Simulate eye and catalog. It contains no aircraft,
/// sensor, avionics or online imagery.
pub struct NativeScenery {
    map: HeadlessMap,
    still: Option<idle::Still>,
    drapes: allocation::Drapes,
    workers: Handle,
    slot: ViewSlotId,
    size: PhysicalSize,
    right: Option<ViewSlotId>,
    lighting: lighting::Buildings,
    air: air::Air,
    landmark: landmark::Layer,
    format: BuildingFormat,
    budget: ReadBudget,
}

impl NativeScenery {
    /// Format actually mounted, including any automatic fallback.
    #[must_use]
    pub fn format(&self) -> BuildingFormat {
        self.format
    }

    /// Source level mounted for buildings, or None when coverage can select multiple levels.
    #[must_use]
    pub fn pinned_building_zoom(&self) -> Option<u8> {
        let source = self.map.context().style.sources.get("earth3d")?;
        match source {
            maplibre::style::source::Source::Vector(v) if v.minzoom == v.maxzoom => v.minzoom,
            _ => None,
        }
    }

    /// Bind a trusted application-owned landmark. Passing None frees its buffers on
    /// the next frame. This never grants a map subscription access to local paths.
    pub fn set_landmark(&mut self, site: Option<Landmark>) {
        self.set_landmarks(LandmarkSet::new(site), LandmarkBudget::UNLIMITED);
    }

    /// Bind one prepared collection and enforce one landmark allocation across both eyes.
    /// Rebinding a different collection discards stale buffers on the next frame.
    pub fn set_landmarks(&mut self, sites: LandmarkSet, budget: LandmarkBudget) {
        self.still = None;
        self.landmark.sites = sites;
        self.set_landmark_budget(budget);
    }

    /// Adjust the view's allocation without replacing the collection or flushing warm LODs.
    pub fn set_landmark_budget(&mut self, budget: LandmarkBudget) {
        self.landmark.budget = budget;
    }

    /// Control landmark emission independently of windows, roads and sunlight.
    pub fn set_landmark_lights(&mut self, enabled: bool) {
        self.landmark.lights_off = !enabled;
    }

    /// Aggregate resource use of the landmarks on the last rendered frame.
    pub fn landmark_stats(&self) -> LandmarkStats {
        landmark::stats(self.map.context())
    }

    /// Enable procedural lights on annotated MVT or MLT walls (enabled by default).
    /// Switching them leaves ambient sunlight and ground shading unchanged.
    pub fn set_window_lights(&mut self, enabled: bool) {
        self.lighting.set_window_lights(enabled);
    }

    /// Toggle the inferred curb lights independently of building interiors.
    pub fn set_street_lights(&mut self, enabled: bool) {
        self.lighting.set_street_lights(enabled);
    }

    /// Supply the host's visibility and precipitation. Volumetric clouds and
    /// runway fixtures belong to the separate Simulate OTW compositor.
    pub fn set_weather(&mut self, weather: SceneWeather) {
        self.air.weather = weather.frame;
    }

    /// Set the simulator's sun and twilight ramp for terrain and buildings.
    pub fn set_daylight(&mut self, sky: &CelestialSkyInput<'_>) -> Result<(), MapAdapterError> {
        let sun = sky.sun_direction_ecef;
        let direction = EcefDirection::new(sun.x, sun.y, sun.z)
            .map_err(|source| MapAdapterError::Celestial { source })?;
        let band = sky.twilight;
        let twilight = TwilightBand::new(
            band.night_end_deg,
            band.day_start_deg,
            band.night_brightness,
        )
        .map_err(|source| MapAdapterError::Celestial { source })?;
        self.lighting.set_sky(sky);
        self.map.set_sun_direction(Some(direction));
        self.map.set_twilight_band(twilight);
        Ok(())
    }

    /// Render one external camera frame, with the same covering margin as the OTW preview.
    pub fn render(
        &mut self,
        timestamp: Duration,
        eye: ConformalFrameStamp,
    ) -> Result<(), MapAdapterError> {
        self.render_views(timestamp, eye, None)
    }

    #[cfg(test)]
    pub(crate) fn dem_writes(&self) -> u64 {
        self.map
            .context()
            .world
            .resources
            .get::<maplibre::terrain::GpuDemPool>()
            .map_or(0, |pool| pool.upload_count())
    }

    /// Renderer counters for the last submitted frame.
    #[must_use]
    pub fn frame_stats(&self) -> FrameStats {
        let mut stats = self.map.last_frame_stats();
        if let Some(shared) = self.scenery_stats() {
            stats.upload_bytes = shared.upload_bytes;
        }
        // The depth resolve and weather composite issue raw wgpu draws.
        stats.draws = stats
            .draws
            .saturating_add(air::extra_draws(self.map.context()));
        stats
    }

    /// Visible terrain textures still loading or queued for repaint on the
    /// primary view. The second eye reuses that coverage. A host can defer
    /// a still capture until this settles without blocking the flight loop.
    /// Zero before the first render and for permanent ancestor fallbacks.
    pub fn pending_drapes(&self) -> Result<usize, MapAdapterError> {
        self.map
            .view_slot_pending_drapes(self.slot)
            .map_err(|source| MapAdapterError::MultiView { source })
    }

    /// Archive activity across views sharing this budget.
    #[must_use]
    pub fn read_stats(&self) -> ReadStats {
        self.budget.stats()
    }

    /// Color attachment for presentation on the host GPU.
    pub fn color_view(&self) -> Option<&wgpu::TextureView> {
        self.map.view_slot_color_view(self.slot)
    }

    /// Synchronous screenshot for offline diagnostics.
    pub fn read_rgba_blocking(&self) -> Result<Vec<u8>, PreviewError> {
        self.read_slot_blocking(self.slot)
    }

    fn read_slot_blocking(&self, slot: ViewSlotId) -> Result<Vec<u8>, PreviewError> {
        let texture = self
            .map
            .view_slot_color_texture(slot)
            .ok_or(PreviewError::NoFrame)?;
        Ok(readback::read_blocking(
            &self.map,
            texture,
            wgpu::TextureAspect::All,
        )?)
    }
}

#[cfg(test)]
mod tests;
