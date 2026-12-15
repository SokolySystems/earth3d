//! Reserve base coverage and allocate flight detail before decoding. A shared XYZ
//! belongs to one verified archive, even where two regions overlap.
use super::*;
use earth3d_publish::{
    download::release::MapScope,
    library::{Library, route::Report},
};
use sim_maplibre::FlightPlan;
use sim_scenery::ElevationSource;
use std::collections::BTreeMap;

struct Pack {
    bounds: GeoBbox,
    layers: [ArchiveProfile; 2],
}
type Plan = [BTreeMap<TileId, usize>; 2];

impl Ground {
    /// Load the selected route's complete base terrain and imagery into a
    /// single Simulate catalog on a blocking worker. No network fallback.
    /// The local flight plan prioritizes the two terminal areas after base coverage.
    /// The allowance covers resident raster payloads, excluding temporary
    /// decode buffers, the archive read pool and the renderer.
    ///
    /// # Errors
    ///
    /// Requires a completed selection with no ground gaps. Rejects changed
    /// subscriptions, incomplete levels, bad tiles and insufficient memory.
    pub fn route_blocking(
        library: &Library,
        report: &Report,
        flight: &FlightPlan,
        budget: &ReadBudget,
        decoded_limit: u64,
        datum: Option<&sim_scenery::RunwayDatum>,
    ) -> Result<Self, GroundError> {
        let maps = open_route_blocking(library, report, false)?;
        Self::from_maps_blocking(&maps, flight, budget, decoded_limit, datum)
    }

    pub(in crate::preview) fn from_maps_blocking(
        selected: &[OpenMap],
        flight: &FlightPlan,
        budget: &ReadBudget,
        decoded_limit: u64,
        datum: Option<&sim_scenery::RunwayDatum>,
    ) -> Result<Self, GroundError> {
        let points = earth3d_publish::library::route::centreline(&crate::route::waypoints(flight))?;
        Self::from_track_blocking(selected, &points, budget, decoded_limit, datum)
    }

    pub(crate) fn from_track_blocking<'a>(
        selected: impl IntoIterator<Item = &'a OpenMap>,
        points: &[[f64; 2]],
        budget: &ReadBudget,
        decoded_limit: u64,
        datum: Option<&sim_scenery::RunwayDatum>,
    ) -> Result<Self, GroundError> {
        let maps: Vec<_> = selected
            .into_iter()
            .filter(|m| has_ground(m.verified().scope()))
            .collect();
        let mut packs = Vec::new();
        for map in &maps {
            let [w, s, e, n] = map.verified().manifest().bounds;
            let layer = |k| map.profile(k).ok_or(GroundError::Coverage);
            packs.push(Pack {
                bounds: GeoBbox::new(w, s, e, n).ok_or(GroundError::Coverage)?,
                layers: [layer(TERRAIN)?, layer(IMAGERY)?],
            });
        }
        let (plan, decoded_bytes) = allocate(&packs, decoded_limit, points)?;
        let mut scenery = CatalogScenery::new();
        for (kind, tiles) in [TERRAIN, IMAGERY].into_iter().zip(plan) {
            let mut groups = vec![Vec::new(); maps.len()];
            for (tile, owner) in tiles {
                groups
                    .get_mut(owner)
                    .ok_or(GroundError::Coverage)?
                    .push(tile);
            }
            for (map, ids) in maps.iter().zip(groups) {
                read_tiles_blocking(map, budget, &mut scenery, kind, ids.into_iter())?;
            }
        }
        validate_samples(&scenery, points)?;
        if let Some(datum) = datum {
            scenery = scenery.with_runway_datum(datum);
        }
        Ok(Ground {
            scenery: Arc::new(scenery),
            decoded_bytes,
        })
    }
}

fn validate_samples(catalog: &CatalogScenery, points: &[[f64; 2]]) -> Result<(), GroundError> {
    // Check the raw catalog before runway adjustments can mask a hole.
    for (index, &[lon, lat]) in points.iter().enumerate() {
        let geo = sim_geo::Geodetic::from_degrees(lat, lon, 0.);
        if !catalog.ground_height_m(&geo)?.is_some_and(f64::is_finite) {
            return Err(GroundError::MissingSample {
                index,
                kind: TERRAIN,
            });
        }
        if !catalog.imagery_luma_at(&geo).is_some_and(f64::is_finite) {
            return Err(GroundError::MissingSample {
                index,
                kind: IMAGERY,
            });
        }
    }
    Ok(())
}

fn has_ground(scope: MapScope) -> bool {
    matches!(
        scope,
        MapScope::Ground | MapScope::Scenery | MapScope::Detailed
    )
}

pub(in crate::preview) fn open_route_blocking(
    library: &Library,
    report: &Report,
    include_cities: bool,
) -> Result<Vec<OpenMap>, GroundError> {
    if !report.installed || !report.ground_gaps.is_empty() {
        return Err(GroundError::Coverage);
    }
    let mut maps = Vec::new();
    for r in &report.regions {
        if !include_cities && !has_ground(r.scope) {
            continue;
        }
        let map = library.open_blocking(crate::resources::APP, &r.region)?;
        if map.verified().id() != r.release_id || map.verified().scope() != r.scope {
            return Err(GroundError::Changed(r.region.clone()));
        }
        maps.push(map);
    }
    Ok(maps)
}

fn allocate(packs: &[Pack], limit: u64, focus: &[[f64; 2]]) -> Result<(Plan, u64), GroundError> {
    if packs.is_empty() {
        return Err(GroundError::Coverage);
    }
    let mut plan = Plan::default();
    let mut used = 0;
    let mut upgrades = BTreeMap::<u8, Vec<_>>::new();
    for (owner, pack) in packs.iter().enumerate() {
        for (layer, profile) in pack.layers.iter().enumerate() {
            if profile.max_zoom > 22 || profile.min_zoom > profile.max_zoom {
                return Err(GroundError::Coverage);
            }
            for z in profile.min_zoom..=profile.max_zoom {
                let w = Window::new(pack.bounds, z).ok_or(GroundError::Coverage)?;
                if z == profile.min_zoom {
                    let tiles = plan.get_mut(layer).ok_or(GroundError::Coverage)?;
                    if !admit(tiles, w, owner, &mut used, limit) {
                        return Err(GroundError::Capacity {
                            needed: used.saturating_add(TILE_BYTES).max(w.count() * TILE_BYTES),
                            limit,
                        });
                    }
                } else {
                    upgrades.entry(z).or_default().push((layer, w, owner));
                }
            }
        }
    }
    prioritize(&mut plan, packs, focus, &mut used, limit)?;
    for (z, levels) in upgrades {
        for (layer, w, owner) in levels {
            let tiles = plan.get_mut(layer).ok_or(GroundError::Coverage)?;
            let pack = packs.get(owner).ok_or(GroundError::Coverage)?;
            if pack.bounds == earth3d_core::tile_bounds(0, 0, 0) {
                // The root already covers the planet. Keep ancestors along
                // the route without decoding entire continents off camera.
                for &[lon, lat] in focus {
                    if limit - used < TILE_BYTES {
                        break;
                    }
                    let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, z);
                    if let Some(parent) = w.around(x, y, 0) {
                        admit(tiles, parent, owner, &mut used, limit);
                    }
                }
            } else {
                admit(tiles, w, owner, &mut used, limit);
            }
        }
    }
    Ok((plan, used))
}

const CRUISE: u8 = 10;
const APPROACH: u8 = 15;
const FINEST: u8 = 22;
const DEM: usize = 0;
const PHOTO: usize = 1;

// A 2 km planning chord can jump over several street-level tiles. Alternate
// the two ends so a small remaining allowance buys detail on both approaches.
// Six chords per end and eight subdivisions bound the extra search to 96 points.
fn terminal_samples(focus: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for (first, last) in focus
        .array_windows::<2>()
        .zip(focus.array_windows::<2>().rev())
        .take(6)
    {
        for step in 1..=8 {
            for [a, b] in [*first, [last[1], last[0]]] {
                let t = f64::from(step) / 8.;
                let delta = (b[0] - a[0] + 180.).rem_euclid(360.) - 180.;
                let lon = (a[0] + delta * t + 180.).rem_euclid(360.) - 180.;
                out.push([lon, a[1] + (b[1] - a[1]) * t]);
            }
        }
    }
    out
}

fn prioritize(
    plan: &mut Plan,
    packs: &[Pack],
    focus: &[[f64; 2]],
    used: &mut u64,
    limit: u64,
) -> Result<(), GroundError> {
    // Reserve endpoint imagery first, then follow the actual flight path.
    // Upgrading a country-sized rectangle first would crowd out both airports.
    let ends: Vec<_> = focus
        .first()
        .into_iter()
        .chain(focus.last())
        .copied()
        .collect();
    let terminals = terminal_samples(focus);
    enum Focus {
        Ring(u32),
        NearEdge,
    }
    use Focus::{NearEdge, Ring};
    for (layer, area, ceiling, points) in [
        (PHOTO, Ring(1), FINEST, ends.as_slice()),
        (DEM, Ring(0), FINEST, &ends),
        (PHOTO, Ring(0), CRUISE, focus),
        (PHOTO, NearEdge, CRUISE, focus),
        (DEM, Ring(0), CRUISE, focus),
        (PHOTO, Ring(0), APPROACH, &terminals),
        (DEM, Ring(1), FINEST, &ends),
        (PHOTO, Ring(2), FINEST, &ends),
        (PHOTO, Ring(0), FINEST, focus),
        (DEM, Ring(0), FINEST, focus),
        (PHOTO, NearEdge, APPROACH, &terminals),
        (PHOTO, Ring(1), FINEST, focus),
        (DEM, Ring(1), FINEST, focus),
        (PHOTO, Ring(2), FINEST, focus),
    ] {
        let tiles = plan.get_mut(layer).ok_or(GroundError::Coverage)?;
        for &[lon, lat] in points {
            if limit - *used < TILE_BYTES {
                break;
            }
            let candidate = packs
                .iter()
                .enumerate()
                .filter(|(_, p)| p.bounds.contains_point(lon, lat))
                .filter_map(|(i, p)| {
                    let profile = p.layers.get(layer)?;
                    let zoom = profile.max_zoom.min(ceiling);
                    (profile.min_zoom <= zoom).then_some((i, p.bounds, zoom))
                })
                .max_by_key(|(_, _, z)| *z);
            if let Some((owner, bounds, z)) = candidate {
                let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, z);
                let window = Window::new(bounds, z).ok_or(GroundError::Coverage)?;
                if let Ring(radius) = area {
                    if let Some(w) = window.around(x, y, radius) {
                        admit(tiles, w, owner, used, limit);
                    }
                } else {
                    // Prioritize nearby side tiles before loading a full ring.
                    let (u, v) = earth3d_core::lon_lat_to_tile_local(lon, lat, z, x, y, 1.);
                    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                        let separation = (u - 0.5) * f64::from(dx) + (v - 0.5) * f64::from(dy);
                        if separation >= 0.30
                            && let Some(w) = window.around(
                                x.saturating_add_signed(dx),
                                y.saturating_add_signed(dy),
                                0,
                            )
                        {
                            admit(tiles, w, owner, used, limit);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn admit(
    tiles: &mut BTreeMap<TileId, usize>,
    window: Window,
    owner: usize,
    used: &mut u64,
    limit: u64,
) -> bool {
    // Reject a pathological signed extent before enumerating its grid.
    if window.count() > limit / TILE_BYTES {
        return false;
    }
    let ids = || window.tiles().map(|(zoom, x, y)| TileId { zoom, x, y });
    let extra = ids().filter(|t| !tiles.contains_key(t)).count() as u64 * TILE_BYTES;
    if extra > limit - *used {
        return false;
    }
    for tile in ids() {
        tiles.entry(tile).or_insert(owner);
    }
    *used += extra;
    true
}

#[cfg(test)]
mod tests;
