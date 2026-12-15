//! A read-only, coarse world stays outside the application subscription store.
mod airport;
use super::*;
use earth3d_core::{ArtifactKind, tile_bounds};
use earth3d_publish::{
    download::release::MapScope,
    library::route::{Options, Report, centreline},
};

/// Keep this handle for the lifetime of the signed installation. Hashes are
/// checked once, while per-view decoding follows the host's ground budget.
#[derive(Clone)]
pub struct BaseEarth(Arc<OpenMap>);

impl BaseEarth {
    /// Authenticate the standalone `base-earth` installation and its independent
    /// trust policy. No online source, app registration or writable storage required.
    ///
    /// # Errors
    ///
    /// Rejects failed verification, regional bounds, or an incomplete layer pair.
    pub fn open_blocking(dir: &Path, trust: &Path) -> Result<Self, GroundError> {
        let map = OpenMap::bundled_blocking(dir, trust, "base-earth")?;
        let b = tile_bounds(0, 0, 0);
        if map.verified().scope() != MapScope::Ground
            || map.verified().manifest().bounds != [b.min_lon, b.min_lat, b.max_lon, b.max_lat]
            || [ArtifactKind::TerrainPmtiles, ArtifactKind::ImageryPmtiles]
                .into_iter()
                .any(|k| {
                    map.profile(k)
                        .is_none_or(|p| p.min_zoom != 0 || !(1..=6).contains(&p.max_zoom))
                })
        {
            return Err(GroundError::Coverage);
        }
        Ok(Self(Arc::new(map)))
    }

    /// Encoded raster bytes on the installation medium, outside the shared library quota.
    #[must_use]
    pub fn archive_bytes(&self) -> u64 {
        self.0
            .verified()
            .manifest()
            .artifacts
            .iter()
            .map(|a| a.size_bytes)
            .sum()
    }

    /// Signed source credits for display by the host.
    pub fn attribution(&self) -> &str {
        &self.0.verified().manifest().attribution
    }

    pub(crate) fn fallback(&self, report: &Report) -> Option<&OpenMap> {
        (!report.installed || !report.ground_gaps.is_empty()).then_some(self.0.as_ref())
    }

    /// Load a single starting location in degrees, before a flight plan exists.
    /// This is visual relief only. It must not determine runway or collision heights.
    ///
    /// # Errors
    ///
    /// Rejects points outside Web Mercator, missing data or insufficient memory.
    pub fn at_blocking(
        &self,
        lon: f64,
        lat: f64,
        budget: &ReadBudget,
        decoded_limit: u64,
    ) -> Result<RouteScenery, PreviewError> {
        let ground = self.ground_at_blocking(lon, lat, budget, decoded_limit, true, None)?;
        RouteScenery::assemble_blocking(ground, Vec::new(), Some(&self.0), budget)
    }

    /// Start a view with a requested spacing in metres per screen pixel at
    /// its focus. With IGBP coverage and room for a complete neighbourhood,
    /// resolve nearby visual materials locally. Fields and canopy patterns
    /// are illustrative and must not be used for flight or terrain queries.
    ///
    /// # Errors
    /// As for [Self::at_blocking]. Rejects non-positive or non-finite spacing.
    pub fn at_resolution_blocking(
        &self,
        lon: f64,
        lat: f64,
        metres_per_pixel: f64,
        budget: &ReadBudget,
        decoded_limit: u64,
    ) -> Result<RouteScenery, PreviewError> {
        if !metres_per_pixel.is_finite() || metres_per_pixel <= 0. {
            return Err(GroundError::Coverage.into());
        }
        let ground = self.ground_at_blocking(
            lon,
            lat,
            budget,
            decoded_limit,
            true,
            Some(metres_per_pixel),
        )?;
        RouteScenery::assemble_blocking(ground, Vec::new(), Some(&self.0), budget)
    }

    fn ground_at_blocking(
        &self,
        lon: f64,
        lat: f64,
        budget: &ReadBudget,
        decoded_limit: u64,
        allow_cover: bool,
        spacing: Option<f64>,
    ) -> Result<Ground, GroundError> {
        if !tile_bounds(0, 0, 0).contains_point(lon, lat) {
            return Err(GroundError::Coverage);
        }
        let points = [[lon, lat]];
        let cover = allow_cover.then_some(self.0.as_ref());
        let limit = ground::cover::point_limit(cover, decoded_limit);
        let mut ground =
            Ground::from_track_blocking([self.0.as_ref()], &points, budget, limit, None)?;
        ground.cover_blocking(cover, &points, budget, decoded_limit, spacing)?;
        Ok(ground)
    }

    /// Prefer installed scenery along a Simulate flight. Admit the bundled world
    /// in the same raster budget only when the signed ground footprints leave gaps.
    /// Empty libraries work offline. A corrupt subscription remains an error.
    ///
    /// # Errors
    ///
    /// Rejects invalid plans, untrusted local data, unreadable tiles or budget overruns.
    pub fn flight_blocking(
        &self,
        library: &Library,
        flight: &sim_maplibre::FlightPlan,
        options: Options,
        budget: &ReadBudget,
        decoded_limit: u64,
        datum: Option<&sim_scenery::RunwayDatum>,
    ) -> Result<RouteScenery, PreviewError> {
        let route = crate::route::waypoints(flight);
        let (report, maps) = library.open_route_blocking(crate::resources::APP, &route, options)?;
        let base = self.fallback(&report);
        let points = centreline(&route)?;
        let limit = ground::cover::raster_limit(base, decoded_limit, maps.is_empty());
        let mut ground =
            Ground::from_track_blocking(maps.iter().chain(base), &points, budget, limit, datum)?;
        ground.cover_blocking(base, &points, budget, decoded_limit, None)?;
        RouteScenery::assemble_blocking(ground, maps, base, budget)
    }
}

impl RouteScenery {
    /// Create a Simulate exterior view, including for terrain-only routes. The
    /// in-memory catalog loader has no network fallback, even on tile misses.
    /// Airport starts retain pavement and photos when the view's read limit
    /// cannot admit a shared building level.
    pub fn preview_with_budget(
        &self,
        gpu: HostGpu,
        tier: CockpitDeviceTier,
        size: [u32; 2],
        aircraft: Arc<UsdAircraftAsset>,
        budget: ReadBudget,
    ) -> Result<Preview, PreviewError> {
        let scenery = self.ground.scenery.clone();
        let cities = self.cities.as_ref().filter(|cities| {
            self.airport.is_none() || cities.level(BuildingFormat::Mvt, 13, &budget).is_some()
        });
        let mut exterior = if let Some(cities) = cities {
            cities.exterior(&gpu, tier, size, &scenery, budget)?
        } else {
            Exterior {
                loader: SharedLoader::new(CatalogTileLoader::new(scenery.clone())),
                lamps: None,
                style: offline_style(&catalog_endpoints(&scenery))?,
                budget,
            }
        };
        if let Some(data) = &self.airport {
            airport::add_surface(&mut exterior.style, data)?;
        }
        exterior.create(gpu, tier, size, scenery, aircraft)
    }
}
