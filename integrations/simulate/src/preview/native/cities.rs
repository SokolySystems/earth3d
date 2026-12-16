//! One geometry representation and one pool for the entire snapshot.
use super::*;
use earth3d_core::ArtifactKind;

impl RouteCities {
    /// Admit mesh rendering only when every selected city can supply the
    /// common level. Otherwise apply the shared range limit to all footprints.
    pub fn select_format(&self, options: &NativeOptions) -> Result<BuildingFormat, PreviewError> {
        if options.preferred == BuildingFormat::Mlt
            && cfg!(feature = "mlt")
            && options.tier == CockpitDeviceTier::Desktop
            && self.regions().all(|r| {
                r.mesh
                    .as_ref()
                    .is_some_and(|(_, p)| compatible_mesh(p, u64::MAX))
            })
            && self
                .level(BuildingFormat::Mlt, 14, &options.budget)
                .is_some()
        {
            return Ok(BuildingFormat::Mlt);
        }
        if self
            .level(BuildingFormat::Mvt, 13, &options.budget)
            .is_none()
        {
            return Err(PreviewError::Levels);
        }
        Ok(BuildingFormat::Mvt)
    }

    // A variable source can request either level over any city. Mixed
    // archives and tight read pools must retain one jointly serviceable level.
    fn source_range(&self, format: BuildingFormat, zoom: u8, budget: &ReadBudget) -> (u8, u8) {
        use earth3d_core::vector_layer::{DETAIL_ZOOM, SKYLINE_ZOOM};
        let limit = u64::from(budget.capacity_bytes()).min(transport::MAX_RANGE);
        if format == BuildingFormat::Mlt
            && zoom == SKYLINE_ZOOM
            && self.regions().all(|r| {
                r.map.has_mesh_skyline()
                    && r.mesh
                        .as_ref()
                        .is_some_and(|(_, p)| compatible_mesh(p, limit))
            })
        {
            (zoom, DETAIL_ZOOM)
        } else {
            (zoom, zoom)
        }
    }

    /// Render the cities in one visual MapLibre world on the host device.
    /// Uncovered coordinates retain the shared ground. Windows and streets
    /// use the primary archive, without an additional tile stream.
    pub fn native_scenery(
        &self,
        gpu: HostGpu,
        workers: Handle,
        size: [u32; 2],
        scenery: Arc<CatalogScenery>,
        options: NativeOptions,
    ) -> Result<NativeScenery, PreviewError> {
        self.native_scenery_with_budget(gpu, workers, size, scenery, options, None)
    }

    /// Choose a fixed full-detail building zoom using the estimated expanded
    /// payload and the hard archive cap. Each submission releases queued
    /// reads against the shared upload target. One indivisible tile can
    /// exceed it, even at zero. Actual GPU writes can arrive in later frames.
    /// Updating the budget changes pacing without reselecting the zoom.
    pub fn native_scenery_with_budget(
        &self,
        gpu: HostGpu,
        workers: Handle,
        size: [u32; 2],
        scenery: Arc<CatalogScenery>,
        options: NativeOptions,
        budget: Option<SceneryBudget>,
    ) -> Result<NativeScenery, PreviewError> {
        let format = self.select_format(&options)?;
        let endpoints = catalog_endpoints(&scenery);
        let windows = self.regions().all(Region::has_vector_windows);
        let (target, kind, layer) = match format {
            BuildingFormat::Mvt => {
                let target = self
                    .first
                    .footprint_zoom(options.tier, endpoints.dem_maxzoom)
                    .unwrap_or(13)
                    .max(13);
                (
                    target,
                    ArtifactKind::Pmtiles,
                    self.first.extrusions(windows),
                )
            }
            BuildingFormat::Mlt => {
                let (_, profile) = self.first.mesh.as_ref().ok_or(PreviewError::Levels)?;
                (
                    mesh_zoom(profile),
                    ArtifactKind::MeshPmtiles,
                    Region::meshes(),
                )
            }
        };
        let zoom = self
            .pinned_level(format, target, &options.budget, budget)
            .ok_or(PreviewError::Levels)?;
        let range = self.source_range(format, zoom, &options.budget);
        let mut style = self.style(
            &endpoints,
            layer,
            range,
            crate::preview::cities::TEMPLATE,
            format,
        )?;
        lighting::configure(&mut style)?;
        let streets = self
            .regions()
            .any(|r| r.map.has_vector_layer(kind, "street_lights", zoom));
        if streets {
            streets::add_layer(&mut style, "earth3d")?;
        }
        let (controller, sender) = transport::pacing::Controller::new();
        let mut map = Mount {
            style,
            loader: self.loader(&scenery, &options.budget, format, range, Some(&sender))?,
            bounds: self.bounds,
            windows,
            streets,
            format,
        }
        .create(gpu, workers, size, scenery, options)?;
        map.pacer = Some(controller.with_levels(map.building_zoom_range()));
        map.set_scenery_budget(budget);
        Ok(map)
    }
}

impl NativeScenery {
    /// Configure single-region or route payload scheduling independently of GPU limits.
    /// Returns whether a scheduler is attached.
    /// Changes apply on the next submission and leave in-flight reads alone.
    pub fn set_city_streaming(&mut self, policy: crate::CityStreaming) -> bool {
        let Some(pacer) = self.pacer.as_mut() else {
            return false;
        };
        pacer.configure(policy);
        self.still = None;
        true
    }

    /// Protect queued skyline reads during turns on a rate-limited route
    /// with view priority. Off by default. Returns false without a scheduler.
    ///
    /// In the last second before an offscreen parent enters FIFO order,
    /// delay newer detail from its archive if it would push the parent more
    /// than one burst past its deadline. This can trade nearby facade detail
    /// for earlier skyline coverage. No extra requests or credit are issued.
    pub fn set_city_skyline_reserve(&mut self, enabled: bool) -> bool {
        self.set_city_skyline_policy(if enabled {
            crate::SkylineReserve::All
        } else {
            crate::SkylineReserve::Off
        })
    }

    /// Select which queued skyline parents can reserve credit. Returns
    /// false without a scheduler. Requires a rate limit and view priority.
    pub fn set_city_skyline_policy(&mut self, policy: crate::SkylineReserve) -> bool {
        let Some(pacer) = self.pacer.as_mut() else {
            return false;
        };
        pacer.reserve_skyline = policy;
        self.still = None;
        true
    }

    /// Opt into a flight-local CPU cache of compressed building and street
    /// tiles. Only signed layers with the cache grant participate. Both eyes
    /// and all regions share the payload limit and at most 256 entries.
    /// Hits still consume GPU admission and transient read buffer capacity.
    /// Switches off shared residency accounting for this CPU cache.
    /// Zero (default) discards the index. Outstanding copies stay charged
    /// until delivery. Returns false when there is no city scheduler.
    pub fn set_city_cache_bytes(&mut self, bytes: u32) -> bool {
        let Some(pacer) = self.pacer.as_mut() else {
            return false;
        };
        self.landmark.allocation.set_shared(None);
        pacer.resize_cache(bytes);
        self.still = None;
        true
    }

    /// Estimated building work released before the last scenery submission.
    /// Unscheduled requests bypass the queue and are excluded from the count.
    #[must_use]
    pub fn city_admission(&self) -> Option<crate::CityAdmission> {
        self.pacer.as_ref().map(|p| p.last)
    }
}

impl Region {
    /// Stage visible skyline parents on a loading worker, before creating
    /// or submitting a native view. For a route, choose the departure region
    /// from [RouteCities::regions]. No network requests or GPU work.
    ///
    /// The byte allowance includes PMTiles directory lookups. The nearest
    /// nine-by-nine tile neighbourhood of each eye contributes to one ranked
    /// list of at most 32 sampled parents. Oversize tiles are skipped.
    /// Unsupported packs and layers without cache rights yield an empty result.
    ///
    /// # Errors
    ///
    /// Returns a directory error for malformed or unreadable local archives.
    pub fn preload_departure_blocking(
        &self,
        budget: &ReadBudget,
        left: &ConformalFrameStamp,
        right: Option<&ConformalFrameStamp>,
        maximum: u32,
    ) -> Result<crate::Departure, PreviewError> {
        let Some((archive, _)) = &self.mesh else {
            return Ok(crate::Departure::default());
        };
        crate::Departure::prepare_blocking(
            &self.map,
            archive,
            budget,
            [Some(left), right],
            self.mesh_bounds,
            maximum,
        )
        .map_err(|source| PreviewError::Directory {
            region: self.map.verified().manifest().region_id.clone(),
            kind: ArtifactKind::MeshPmtiles,
            source,
        })
    }
}

impl NativeScenery {
    /// Move an optional preflight cache into a multi-level view. Configure
    /// cache limits first. Returns false after submission, for an empty cache,
    /// or if the resident allowance cannot hold the whole selection.
    /// Ordinary requests must match the signed release, archive and range
    /// before reusing bytes. No flight bandwidth credit is created or spent.
    pub fn install_departure(&mut self, departure: crate::Departure) -> bool {
        let Some(pacer) = self.pacer.as_mut() else {
            return false;
        };
        let scene = &self.landmark.allocation;
        let shared = scene
            .shared()
            .map(|policy| policy.departure_limit(scene.budget()));
        pacer.install_departure(departure, shared)
    }
}
