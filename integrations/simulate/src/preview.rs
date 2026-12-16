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

mod base;
pub use base::BaseEarth;
mod cities;
mod ground;
mod lamps;
pub use lamps::StreetUploadBudget;
mod roads;
pub use cities::{RouteCities, RouteScenery};
pub use ground::{Ground, GroundError};
mod weather;
pub use weather::SceneWeather;
mod native;
pub use native::{
    BuildingFormat, Landmark, LandmarkBudget, LandmarkError, LandmarkSet, LandmarkStats,
    NativeOptions, NativeScenery, SceneryBudget, SceneryPace, SceneryPools, SceneryStats,
};

#[cfg(test)]
pub(crate) mod tests;

/// Failures opening a signed local vector subscription or creating its view.
#[derive(Debug, thiserror::Error)]
pub enum PreviewError {
    /// Publisher trust, subscription scope, or archive verification failed.
    #[error("earth3d subscription unavailable")]
    Subscription(#[from] PublishError),
    /// Signed geometry is not usable by the application renderer.
    #[error("cannot load landmark {id}")]
    Landmark {
        /// Published landmark slug.
        id: String,
        /// Decoder or GPU budget rejection.
        #[source]
        source: LandmarkError,
    },
    /// Offline route verification or resident terrain admission failed.
    #[error("preparing offline route")]
    Ground(#[from] GroundError),
    /// Could not inspect the tile directory of a signed city.
    #[error("reading city tile index for {region} ({kind:?})")]
    Directory {
        /// Region in the flight selection.
        region: String,
        /// Building representation.
        kind: earth3d_core::ArtifactKind,
        /// PMTiles directory or local I/O failure.
        #[source]
        source: pmtiles::PmtError,
    },
    /// No common building level is available for the selected areas.
    #[error("incompatible city tile levels")]
    Levels,
    /// No airport matched this code in the simulator's local database.
    #[error("unknown Simulate airport {0}")]
    Airport(String),
    /// The subscription cannot provide building extrusions.
    #[error("missing earth3d vector building layer for {0}")]
    Buildings(String),
    /// An incompatible vector source was generated.
    #[error("cannot decode earth3d vector source")]
    Source(#[from] serde_json::Error),
    /// The simulator cannot apply the building style.
    #[error("cannot apply earth3d layers to the simulator style")]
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
    mesh_bounds: [f64; 4],
    mesh: Option<(String, earth3d_publish::library::ArchiveProfile)>,
    layer: Value,
    source: Value,
    otw_street_limit: Option<u64>,
    otw_roads: bool,
    otw_windows: bool,
    levels: Option<Box<cities::Levels>>,
}

impl Region {
    /// Verify the installed `simulate` subscription against independently configured
    /// publisher keys. Both formats refer to the same verified release.
    pub fn open_blocking(root: &Path, trust: &Path, region: &str) -> Result<Self, PreviewError> {
        let map = Library::new(root, trust).open_blocking(crate::resources::APP, region)?;
        let mut snapshot = Self::from_map(map, region)?;
        if snapshot.map.has_mesh_skyline()
            || snapshot
                .map
                .profile(earth3d_core::ArtifactKind::TerrainPmtiles)
                .is_some()
        {
            snapshot.inspect_levels_blocking()?;
        }
        Ok(snapshot)
    }

    fn from_map(map: OpenMap, region: &str) -> Result<Self, PreviewError> {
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
            mesh_bounds: manifest.bounds,
            map: Arc::new(map),
            mesh,
            vector_profile,
            archive,
            layer,
            source,
            otw_street_limit: None,
            otw_roads: false,
            otw_windows: false,
            levels: None,
        })
    }

    /// Visual landmarks available in this region, independent of the active building format.
    pub fn landmark_ids(&self) -> impl Iterator<Item = &str> {
        self.map.landmark_ids()
    }

    /// Prepare a signed visual landmark on a worker. The encoded read limit and the
    /// per-view GPU allocation independently constrain refinement. Missing sites or
    /// insufficient encoded bytes for the silhouette leave the base map visible.
    ///
    /// # Errors
    ///
    /// Reports invalid local bytes, unsupported geometry or a GPU allocation too small
    /// for the silhouette. Never feed this scenery into simulation height queries.
    pub fn landmark_blocking(
        &self,
        id: &str,
        encoded_limit: u64,
        buffer_limit: u64,
        emission: impl Fn([u8; 3], [f32; 3]) -> [u8; 3],
    ) -> Result<Option<Landmark>, PreviewError> {
        let Some(asset) = self.map.landmark_blocking(id, encoded_limit)? else {
            return Ok(None);
        };
        Landmark::decode(
            &asset.tileset,
            &asset.coarse,
            asset.fine.as_deref(),
            buffer_limit,
            emission,
        )
        .map(Some)
        .map_err(|source| PreviewError::Landmark {
            id: id.to_owned(),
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

    fn pinned_zoom(&self, dem: u8) -> Option<u8> {
        if dem == 0
            || self
                .map
                .profile(earth3d_core::ArtifactKind::TerrainPmtiles)
                .is_none()
        {
            return None;
        }
        Some(
            dem.min(self.vector_profile.max_zoom)
                .max(self.vector_profile.min_zoom),
        )
    }

    fn vector_style(
        &self,
        endpoints: &SceneryEndpoints,
        buildings: Value,
        tiles: Option<String>,
        pinned: Option<u8>,
    ) -> Result<Style, PreviewError> {
        let mut style = offline_style(endpoints)?;
        let mut source = self.source.clone();
        if let Some(zoom) = pinned
            && let Some(fields) = source.as_object_mut()
        {
            fields.insert("minzoom".into(), zoom.into());
            fields.insert("maxzoom".into(), zoom.into());
        }
        if let (Some(url), Some(fields)) = (tiles, source.as_object_mut()) {
            fields.insert("tiles".into(), json!([url]));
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
        let endpoints = catalog_endpoints(&scenery);
        let zoom = self.otw_zoom(endpoints.dem_maxzoom, tier, &budget)?;
        let loader = transport::Offline {
            gate: None,
            street_archive: None,
            budget: budget.clone(),
            catalog: CatalogTileLoader::new(Arc::clone(&scenery)),
            map: Arc::clone(&self.map),
            archive: self.archive.clone(),
        };
        let lights = lamps::Plan {
            zoom,
            size,
            tier,
            limit: self.otw_street_limit,
        };
        let (loader, lamps) = lights.prepare(
            std::iter::once(self),
            &scenery,
            SharedLoader::new(loader),
            &gpu,
            format!("pmtiles://{}/", self.archive),
        );
        let mut style = self.vector_style(
            &endpoints,
            self.layer.clone(),
            lamps.as_ref().map(|_| lamps::TEMPLATE.to_owned()),
            zoom,
        )?;
        roads::add(&mut style, std::iter::once(self), zoom)?;
        Exterior {
            loader,
            lamps,
            style,
            budget,
        }
        .create(gpu, tier, size, scenery, aircraft)
    }
}

const OTW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

struct Exterior {
    loader: SharedLoader,
    lamps: Option<lamps::City>,
    style: Style,
    budget: ReadBudget,
}

impl Exterior {
    fn create(
        self,
        gpu: HostGpu,
        tier: CockpitDeviceTier,
        size: [u32; 2],
        scenery: Arc<CatalogScenery>,
        aircraft: Arc<UsdAircraftAsset>,
    ) -> Result<Preview, PreviewError> {
        let Self {
            loader,
            lamps,
            style,
            budget,
        } = self;
        let runtime = SharedMapRuntime::new(gpu, tier, OTW_FORMAT, Some(loader))?;
        let config = TruthSceneConfig {
            otw_size: size,
            sensor_size: [1, 1],
            otw_depth_readout: lamps.is_some(),
            ..TruthSceneConfig::default()
        };
        let mut scene = TruthSceneMap::new(&runtime, style, config, aircraft)?;
        scene.supply_dem_synchronously(&scenery)?;
        scene.supply_ortho_synchronously(&scenery)?;
        Ok(Preview {
            scene,
            budget,
            lamps,
        })
    }
}

// Terrain without an ortho tile exposes the drape clear color. A muted
// ground tone keeps the edge of a local pack from glowing at the horizon.
fn offline_style(endpoints: &SceneryEndpoints) -> Result<Style, PreviewError> {
    let mut style = truth_real_world_style(endpoints)?;
    let first = style.layers.first().map(|layer| layer.id.clone());
    style.add_layer(
        json!({
            "id":"earth3d-uncovered","type":"background",
            "paint":{"background-color":"#4b5d5b"}
        }),
        first.as_deref(),
    )?;
    Ok(style)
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
    lamps: Option<lamps::City>,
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
        if let Some(city) = &mut self.lamps {
            city.set_sun(sky);
        }
        self.scene.set_celestial(sky);
    }

    /// Render one external-eye frame without advancing simulation time or sensors.
    pub fn render(
        &mut self,
        timestamp: Duration,
        eye: ConformalFrameStamp,
    ) -> Result<(), MapAdapterError> {
        self.render_with_street_budget(timestamp, eye, StreetUploadBudget::default())
    }

    /// Set this frame's combined instance-write allowance for trees, lamps and
    /// windows. Zero keeps resident instances visible. The default
    /// [Self::render] allows 64 KiB. MapLibre uploads and uniforms are separate.
    pub fn render_with_street_budget(
        &mut self,
        timestamp: Duration,
        eye: ConformalFrameStamp,
        budget: StreetUploadBudget,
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
        )?;
        if let Some(city) = &mut self.lamps {
            city.draw(&self.scene, budget);
        }
        Ok(())
    }

    /// Borrow the rendered sRGB texture for zero-copy display.
    pub fn color_view(&self) -> Option<&wgpu::TextureView> {
        self.scene.otw_color_view()
    }

    /// Whether a rendered exterior view has finished baking its visible ground.
    /// During startup hold the camera pose and redraw within the host's time
    /// allowance until this returns true. This does not track building requests.
    #[must_use]
    pub fn ground_settled(&self) -> bool {
        self.scene.last_otw_stamp().is_some()
            && self.scene.otw_pending_drapes() == 0
            && self.scene.drape_redraws_last_frame() == 0
    }

    /// Copy the last rendered frame for a screenshot or regression check.
    pub fn read_rgba(&self) -> Result<Vec<u8>, MapAdapterError> {
        self.scene.read_slot_rgba(self.scene.otw_slot())
    }
}
