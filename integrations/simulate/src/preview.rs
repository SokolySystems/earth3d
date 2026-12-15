//! Native, offline building previews for the `simulate` earth3d subscription.
//! Keep the preview world separate because all slots on a truth map share its style.

use std::{path::Path, sync::Arc, time::Duration};

use earth3d_publish::{
    PublishError,
    library::{Library, OpenMap},
};
use maplibre::{io::resource_loader::SharedLoader, style::Style};
use serde_json::{Value, json};
use sim_scenery::CatalogScenery;

use crate::{ReadBudget, ReadStats, transport};
use sim_maplibre::{
    CatalogTileLoader, CelestialSkyInput, CockpitDeviceTier, ConformalFrameStamp, HostGpu,
    MapAdapterError, SceneryEndpoints, SharedMapRuntime, TruthSceneConfig, TruthSceneFrame,
    TruthSceneMap, TruthSlotMask, UsdAircraftAsset, truth_real_world_style,
};

mod ground;
pub use ground::{Ground, GroundError};
mod weather;
pub use weather::SceneWeather;
mod native;
pub use native::{BuildingFormat, NativeOptions, NativeScenery};

#[cfg(test)]
mod tests;

/// Failures opening a signed local vector subscription or creating its view.
#[derive(Debug, thiserror::Error)]
pub enum PreviewError {
    /// Publisher trust, subscription scope, or archive verification failed.
    #[error("earth3d subscription unavailable")]
    Subscription(#[from] PublishError),
    /// The subscription cannot provide building extrusions.
    #[error("missing earth3d vector building layer for {0}")]
    Buildings(String),
    /// An incompatible vector source was generated.
    #[error("cannot decode earth3d vector source")]
    Source(#[from] serde_json::Error),
    /// The simulator cannot apply the building style.
    #[error("cannot add earth3d buildings to the simulator style")]
    Style(#[from] maplibre::style::mutation::StyleMutationError),
    /// Neither installed representation fits this host's archive read limit.
    #[error("building tiles for {region} exceed the {limit} byte range limit")]
    RangeLimit {
        /// Subscribed region.
        region: String,
        /// Effective per-request limit in bytes.
        limit: u64,
    },
    /// Readback requires a completed render.
    #[error("render a scenery frame before requesting its pixels")]
    NoFrame,
    /// Texture readback failed.
    #[error("cannot read the native scenery frame")]
    Readback(#[from] maplibre::headless::map::readback::ReadbackError),
    /// The offline view could not be created.
    #[error("cannot assemble earth3d preview")]
    Scene(#[from] MapAdapterError),
}

/// A pinned snapshot. Load it on a blocking worker before preparing the GPU view.
pub struct Region {
    map: Arc<OpenMap>,
    archive: String,
    vector_profile: earth3d_publish::library::ArchiveProfile,
    mesh: Option<(String, earth3d_publish::library::ArchiveProfile)>,
    layer: Value,
    source: Value,
}

impl Region {
    /// Verify the installed `simulate` subscription against independently configured
    /// publisher keys. Both formats refer to the same verified release.
    pub fn open_blocking(root: &Path, trust: &Path, region: &str) -> Result<Self, PreviewError> {
        let map = Library::new(root, trust).open_blocking("simulate", region)?;
        let docs = map.documents()?;
        let missing = || PreviewError::Buildings(region.to_owned());
        let path = docs
            .entry
            .urls
            .as_ref()
            .and_then(|urls| urls.pmtiles.as_deref())
            .and_then(|url| url.strip_prefix('.'))
            .ok_or_else(missing)?;
        let profile = |path: &str| map.profile(map.archive_for_path(path)?);
        let vector_profile = profile(path).ok_or_else(missing)?;
        let mesh = docs
            .entry
            .urls
            .as_ref()
            .and_then(|urls| urls.mesh_pmtiles.as_deref())
            .and_then(|url| url.strip_prefix('.'))
            .and_then(|path| Some((format!("https://sim.earth3d{path}"), profile(path)?)));
        let archive = format!("https://sim.earth3d{path}");
        let manifest = map.verified().manifest();
        let buildings = manifest
            .vector_layers
            .iter()
            .find(|l| l.id == "buildings")
            .ok_or_else(missing)?;
        let source = json!({
            "type": "vector",
            "tiles": [format!("pmtiles://{archive}/{{z}}/{{x}}/{{y}}")],
            "minzoom": buildings.minzoom,
            "maxzoom": buildings.maxzoom,
            "bounds": manifest.bounds,
            "attribution": manifest.attribution
        });
        // Only the generated building layer belongs here. Importing the background,
        // projection or terrain would replace the simulator's own depth and datum.
        let layer = docs
            .style
            .get("layers")
            .and_then(Value::as_array)
            .and_then(|layers| {
                layers.iter().find(|l| {
                    l.get("type").and_then(Value::as_str) == Some("fill-extrusion")
                        && l.get("source-layer").and_then(Value::as_str) == Some("buildings")
                        && l.get("source").and_then(Value::as_str) == Some("earth3d")
                })
            })
            .ok_or_else(missing)?
            .clone();
        Ok(Self {
            map: Arc::new(map),
            mesh,
            vector_profile,
            archive,
            layer,
            source,
        })
    }

    /// Credit line for display alongside the preview.
    #[must_use]
    pub fn attribution(&self) -> &str {
        &self.map.verified().manifest().attribution
    }

    /// Content identity for matching captures across machines.
    #[must_use]
    pub fn release_id(&self) -> &str {
        self.map.verified().id()
    }

    fn style(&self, endpoints: &SceneryEndpoints, buildings: Value) -> Result<Style, PreviewError> {
        let mut style = truth_real_world_style(endpoints)?;
        let mut source = self.source.clone();
        // Align footprint and DEM boundaries. Finer footprint tiles can
        // change elevation on a return visit to the same camera pose.
        if endpoints.dem_maxzoom > 0
            && self
                .map
                .profile(earth3d_core::ArtifactKind::TerrainPmtiles)
                .is_some()
            && let Some(fields) = source.as_object_mut()
        {
            let zoom = endpoints
                .dem_maxzoom
                .min(self.vector_profile.max_zoom)
                .max(self.vector_profile.min_zoom);
            fields.insert("minzoom".into(), zoom.into());
            fields.insert("maxzoom".into(), zoom.into());
        }
        style.add_source("earth3d", serde_json::from_value(source)?)?;
        style.add_layer(buildings, None)?;
        Ok(style)
    }

    /// Create an offline OTW view on the host device. The catalog supplies ground
    /// and imagery exclusively. No online loader or sensor is driven by this view.
    pub fn preview(
        &self,
        gpu: HostGpu,
        tier: CockpitDeviceTier,
        size: [u32; 2],
        scenery: Arc<CatalogScenery>,
        aircraft: Arc<UsdAircraftAsset>,
    ) -> Result<Preview, PreviewError> {
        self.preview_with_budget(
            gpu,
            tier,
            size,
            scenery,
            aircraft,
            ReadBudget::for_tier(tier),
        )
    }

    /// Share the archive read limits across previews by passing clones of one budget.
    pub fn preview_with_budget(
        &self,
        gpu: HostGpu,
        tier: CockpitDeviceTier,
        size: [u32; 2],
        scenery: Arc<CatalogScenery>,
        aircraft: Arc<UsdAircraftAsset>,
        budget: ReadBudget,
    ) -> Result<Preview, PreviewError> {
        self.select_format(&NativeOptions {
            tier,
            preferred: BuildingFormat::Mvt,
            budget: budget.clone(),
        })?;
        let endpoints = catalog_endpoints(&scenery);
        let loader = transport::Offline {
            street_archive: None,
            budget: budget.clone(),
            catalog: CatalogTileLoader::new(Arc::clone(&scenery)),
            map: Arc::clone(&self.map),
            archive: self.archive.clone(),
        };
        let runtime = SharedMapRuntime::new(
            gpu,
            tier,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            Some(SharedLoader::new(loader)),
        )?;
        let config = TruthSceneConfig {
            otw_size: size,
            sensor_size: [1, 1],
            otw_depth_readout: false,
            ..TruthSceneConfig::default()
        };
        let mut scene = TruthSceneMap::new(
            &runtime,
            self.style(&endpoints, self.layer.clone())?,
            config,
            aircraft,
        )?;
        scene.supply_dem_synchronously(&scenery)?;
        scene.supply_ortho_synchronously(&scenery)?;
        Ok(Preview { scene, budget })
    }
}

fn catalog_endpoints(scenery: &CatalogScenery) -> SceneryEndpoints {
    SceneryEndpoints::catalog(
        scenery.elevation_tiles().map(|t| t.zoom).max().unwrap_or(0),
        scenery.imagery_tiles().map(|t| t.zoom).max().unwrap_or(0),
    )
}

/// An isolated, visual-only world. The underlying multi-slot map stays private.
pub struct Preview {
    scene: TruthSceneMap,
    budget: ReadBudget,
}

impl Preview {
    /// Archive activity across all previews using this budget.
    #[must_use]
    pub fn read_stats(&self) -> ReadStats {
        self.budget.stats()
    }

    /// Use the host simulator's ECEF sun, twilight and sky for this visual world.
    pub fn set_celestial(&mut self, sky: &CelestialSkyInput<'_>) {
        self.scene.set_celestial(sky);
    }

    /// Render one external-eye frame without advancing simulation time or sensors.
    pub fn render(
        &mut self,
        timestamp: Duration,
        eye: ConformalFrameStamp,
    ) -> Result<(), MapAdapterError> {
        self.scene.render_frame_slots(
            TruthSceneFrame {
                timestamp,
                otw_stamp: Some(eye),
                stereo_right_stamp: None,
                sensor_stamp: None,
                extra_camera_slots: &[],
                entities: &[],
                aircraft: &[],
                ownship_camera_roles: &[],
                polar_runway: None,
            },
            TruthSlotMask::OTW_ONLY,
        )
    }

    /// Borrow the rendered sRGB texture for zero-copy display.
    pub fn color_view(&self) -> Option<&wgpu::TextureView> {
        self.scene.otw_color_view()
    }

    /// Copy the last rendered frame for a screenshot or regression check.
    pub fn read_rgba(&self) -> Result<Vec<u8>, MapAdapterError> {
        self.scene.read_slot_rgba(self.scene.otw_slot())
    }
}
