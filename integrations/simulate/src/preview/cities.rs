//! A view has one style source and one geometry owner per XYZ. A route may
//! cross unpopulated ground between cities without opening another renderer.
mod levels;

use super::*;
use earth3d_core::{GeoBbox, ground::Window};
use earth3d_publish::{download::release::MapScope, library::route::Report};
pub(super) use levels::Levels;
use maplibre::io::source_client::{HttpClient, SourceFetchError};

/// Ground and optional cities pinned to a single offline flight selection.
pub struct RouteScenery {
    /// One immutable catalog for both visual views.
    pub ground: Ground,
    /// None for routes containing only terrain and imagery.
    pub cities: Option<RouteCities>,
    pub(super) airport: Option<Box<str>>,
    credits: Arc<str>,
}

impl RouteScenery {
    /// Verify each selected release once on a worker before decoding its
    /// rasters and indexing buildings. No network fallback. The read budget
    /// covers PMTiles probes and reads, separate from initial file hashing.
    /// The decoded limit covers the resident ground rasters.
    ///
    /// # Errors
    ///
    /// Rejects incomplete ground, changed releases, invalid archives and
    /// insufficient memory for base terrain. Gaps in city coverage are allowed.
    pub fn open_blocking(
        library: &Library,
        report: &Report,
        flight: &sim_maplibre::FlightPlan,
        budget: &ReadBudget,
        decoded_limit: u64,
        datum: Option<&sim_scenery::RunwayDatum>,
    ) -> Result<Self, PreviewError> {
        let maps = ground::open_route_blocking(library, report, true)?;
        let ground = Ground::from_maps_blocking(&maps, flight, budget, decoded_limit, datum)?;
        Self::assemble_blocking(ground, maps, None, budget)
    }

    pub(super) fn assemble_blocking(
        ground: Ground,
        maps: Vec<OpenMap>,
        base: Option<&OpenMap>,
        budget: &ReadBudget,
    ) -> Result<Self, PreviewError> {
        let mut lines = Vec::new();
        for map in maps.iter().chain(base) {
            let line = map.verified().manifest().attribution.as_str();
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        let credits: Arc<str> = lines.join(" | ").into();
        let cities = RouteCities::from_maps_blocking(maps, credits.clone(), budget)?;
        Ok(Self {
            ground,
            cities,
            airport: None,
            credits,
        })
    }

    pub(super) fn attach_airport(&mut self, data: Box<str>, osm: bool) {
        let credit = if osm {
            "Simulate / Flightbag | © OpenStreetMap contributors (ODbL) https://www.openstreetmap.org/copyright"
        } else {
            "Simulate / Flightbag"
        };
        self.credits = format!("{} | {credit}", self.credits).into();
        self.airport = Some(data);
    }

    /// Resident GeoJSON bytes before MapLibre indexing, separate from decoded rasters.
    #[must_use]
    pub fn airport_bytes(&self) -> usize {
        self.airport.as_deref().map_or(0, str::len)
    }

    /// Signed ground and city credits together with local airport attribution.
    pub fn attribution(&self) -> &str {
        &self.credits
    }
}

/// Trusted city snapshots in route selection order. Keep across day/night
/// transitions and camera moves. Reopen on a worker when the selection changes.
/// Where archives overlap, the first populated tile owns the entire XYZ.
pub struct RouteCities {
    pub(super) first: Region,
    others: Vec<Region>,
    pub(super) bounds: [f64; 4],
    credits: Arc<str>,
    levels: Levels,
}

fn union([west, south, east, north]: [f64; 4], [w, s, e, n]: [f64; 4]) -> [f64; 4] {
    [west.min(w), south.min(s), east.max(e), north.max(n)]
}

impl RouteCities {
    pub(super) fn from_maps_blocking(
        maps: Vec<OpenMap>,
        credits: Arc<str>,
        budget: &ReadBudget,
    ) -> Result<Option<Self>, PreviewError> {
        let mut levels = Levels::default();
        let mut regions = Vec::new();
        for map in maps {
            if map.verified().scope() == MapScope::Ground {
                continue;
            }
            let name = map.verified().manifest().region_id.clone();
            let mut region = Region::from_map(map, &name)?;
            levels.include_blocking(&mut region, budget)?;
            regions.push(region);
        }
        let mut regions = regions.into_iter();
        let Some(first) = regions.next() else {
            return Ok(None);
        };
        let mut bounds = first.map.verified().manifest().bounds;
        let others: Vec<_> = regions.collect();
        for r in &others {
            bounds = union(bounds, r.map.verified().manifest().bounds);
        }
        Ok(Some(Self {
            first,
            others,
            bounds,
            credits,
            levels,
        }))
    }

    /// Signed credit lines to display alongside the route.
    pub fn attribution(&self) -> &str {
        &self.credits
    }

    /// Individual snapshots in ownership order, including their optional landmarks.
    pub fn regions(&self) -> impl Iterator<Item = &Region> {
        std::iter::once(&self.first).chain(&self.others)
    }

    /// Limit the combined optional OTW lighting payload for all cities.
    pub fn set_otw_street_budget(&mut self, bytes: u64) {
        self.first.set_otw_street_budget(bytes);
    }

    /// Build a visual-only Simulate exterior view of the selected route.
    /// All cities share the archive budget, camera and resolved depth texture.
    pub fn preview_with_budget(
        &self,
        gpu: HostGpu,
        tier: CockpitDeviceTier,
        size: [u32; 2],
        scenery: Arc<CatalogScenery>,
        aircraft: Arc<UsdAircraftAsset>,
        budget: ReadBudget,
    ) -> Result<Preview, PreviewError> {
        self.exterior(&gpu, tier, size, &scenery, budget)?
            .create(gpu, tier, size, scenery, aircraft)
    }

    pub(super) fn exterior(
        &self,
        gpu: &HostGpu,
        tier: CockpitDeviceTier,
        size: [u32; 2],
        scenery: &Arc<CatalogScenery>,
        budget: ReadBudget,
    ) -> Result<Exterior, PreviewError> {
        let format = self.select_format(&NativeOptions {
            tier,
            preferred: BuildingFormat::Mvt,
            budget: budget.clone(),
        })?;
        let endpoints = catalog_endpoints(scenery);
        let target = endpoints.dem_maxzoom;
        let zoom = self
            .level(format, target.max(13), &budget)
            .ok_or(PreviewError::Levels)?;
        let loader = self.loader(scenery, &budget, format, (zoom, zoom), None)?;
        let lights = lamps::Plan {
            zoom: (target > 0).then_some(zoom),
            size,
            tier,
            limit: self.first.otw_street_limit,
        };
        let (loader, lamps) =
            lights.prepare(self.regions(), scenery, loader, gpu, PREFIX.to_owned());
        let template = if lamps.is_some() {
            lamps::TEMPLATE
        } else {
            TEMPLATE
        };
        let mut style = self.style(
            &endpoints,
            self.first.layer.clone(),
            (zoom, zoom),
            template,
            BuildingFormat::Mvt,
        )?;
        roads::add(&mut style, self.regions(), lights.zoom)?;
        Ok(Exterior {
            loader,
            lamps,
            style,
            budget,
        })
    }

    pub(super) fn style(
        &self,
        endpoints: &SceneryEndpoints,
        layer: Value,
        (min, max): (u8, u8),
        template: &str,
        format: BuildingFormat,
    ) -> Result<Style, PreviewError> {
        let bounds = match format {
            BuildingFormat::Mlt => self
                .regions()
                .map(|r| r.mesh_bounds)
                .fold(self.bounds, union),
            BuildingFormat::Mvt => self.bounds,
        };
        let mut style = offline_style(endpoints)?;
        let source = json!({
            "type":"vector","tiles":[template],"minzoom":min,"maxzoom":max,
            "bounds":bounds,"attribution":self.attribution(),
        });
        style.add_source("earth3d", serde_json::from_value(source)?)?;
        style.add_layer(layer, None)?;
        Ok(style)
    }

    pub(super) fn loader(
        &self,
        scenery: &Arc<CatalogScenery>,
        budget: &ReadBudget,
        format: BuildingFormat,
        (min, max): (u8, u8),
        sender: Option<&transport::pacing::Sender>,
    ) -> Result<SharedLoader, PreviewError> {
        let mut packs = Vec::new();
        for r in self.regions() {
            let [w, s, e, n] = match format {
                BuildingFormat::Mlt => r.mesh_bounds,
                BuildingFormat::Mvt => r.map.verified().manifest().bounds,
            };
            let bounds = GeoBbox::new(w, s, e, n).ok_or(PreviewError::Levels)?;
            let windows = (min..=max)
                .map(|z| {
                    Window::new(bounds, z)
                        .map(|window| (z, window))
                        .ok_or(PreviewError::Levels)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let archive = match format {
                BuildingFormat::Mvt => &r.archive,
                BuildingFormat::Mlt => &r.mesh.as_ref().ok_or(PreviewError::Levels)?.0,
            };
            let loader = transport::Offline {
                budget: budget.clone(),
                catalog: CatalogTileLoader::new(scenery.clone()),
                map: r.map.clone(),
                archive: archive.clone(),
                gate: sender.cloned(),
                street_archive: None,
            };
            packs.push(Pack {
                windows,
                prefix: format!("pmtiles://{archive}/"),
                loader: SharedLoader::new(loader),
            });
        }
        Ok(SharedLoader::new(Router {
            packs: packs.into(),
            catalog: CatalogTileLoader::new(scenery.clone()),
        }))
    }
}

pub(super) const TEMPLATE: &str = "https://sim.earth3d/cities/{z}/{x}/{y}";
const PREFIX: &str = "https://sim.earth3d/cities/";

struct Pack {
    windows: Vec<(u8, Window)>,
    prefix: String,
    loader: SharedLoader,
}

#[derive(Clone)]
struct Router {
    packs: Arc<[Pack]>,
    catalog: CatalogTileLoader,
}

pub(super) fn coordinates(path: &str) -> Option<(u8, u32, u32)> {
    let mut parts = path.split('/');
    let z = parts.next()?.parse::<u8>().ok()?;
    let x = parts.next()?.parse::<u32>().ok()?;
    let y = parts.next()?.parse::<u32>().ok()?;
    let side = 1_u32.checked_shl(z.into())?;
    (x < side && y < side && parts.next().is_none() && path == format!("{z}/{x}/{y}"))
        .then_some((z, x, y))
}

#[async_trait::async_trait]
impl HttpClient for Router {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceFetchError> {
        let Some(path) = url.strip_prefix(PREFIX) else {
            return self.catalog.fetch(url).await;
        };
        let missing = || SourceFetchError::not_found(url);
        let (z, x, y) = coordinates(path).ok_or_else(missing)?;
        for pack in self.packs.iter().filter(|p| {
            p.windows
                .iter()
                .any(|(level, window)| *level == z && window.around(x, y, 0).is_some())
        }) {
            // Only a sparse tile can yield ownership. Never hide a read error
            // or a budget rejection by retrying it against a different release.
            let tile = format!("{}{path}", pack.prefix);
            match transport::pacing::TILE
                .scope((z, x, y), pack.loader.fetch(&tile))
                .await
            {
                Err(e) if e.is_not_found() => continue,
                result => return result,
            }
        }
        Err(missing())
    }
}

#[cfg(test)]
mod tests;
