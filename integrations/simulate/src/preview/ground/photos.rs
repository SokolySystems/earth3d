//! Fill the remaining airport budget with already-installed orthoimagery.
//! Match each XYZ once even when terminal and en-route packs overlap.
use super::*;
use sim_geo::{Geodetic, ecef_to_geodetic, geodetic_to_ecef};
use sim_scenery::AirportRecord;
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

struct Photo {
    bounds: GeoBbox,
    profile: ArchiveProfile,
    owner: usize,
}

impl Ground {
    pub(in crate::preview) fn airport_photos_blocking(
        &mut self,
        maps: &[OpenMap],
        field: &AirportRecord,
        budget: &ReadBudget,
        limit: u64,
    ) -> Result<(), GroundError> {
        let count = limit.saturating_sub(self.decoded_bytes) / TILE_BYTES;
        if count == 0 || maps.is_empty() {
            return Ok(());
        }
        let mut sources = Vec::new();
        for (owner, map) in maps.iter().enumerate() {
            if let Some(profile) = map.profile(IMAGERY) {
                let [w, s, e, n] = map.verified().manifest().bounds;
                let bounds = GeoBbox::new(w, s, e, n).ok_or(GroundError::Coverage)?;
                sources.push(Photo {
                    bounds,
                    profile,
                    owner,
                });
            }
        }
        if sources.is_empty() {
            return Ok(());
        }
        let tiles = select(&mut sources, &focus(field), count)?;
        let bytes = tiles.len() as u64 * TILE_BYTES;
        for (owner, map) in maps.iter().enumerate() {
            let ids = tiles
                .iter()
                .filter_map(|(tile, &i)| (i == owner).then_some(*tile));
            read_tiles_blocking(map, budget, Arc::make_mut(&mut self.scenery), IMAGERY, ids)?;
        }
        self.decoded_bytes += bytes;
        Ok(())
    }
}

// Cover the approach as well as the thresholds. Interpolating in the
// local chord plane keeps samples together at the antimeridian.
fn focus(field: &AirportRecord) -> Vec<[f64; 2]> {
    let mut points = vec![[field.lon_deg, field.lat_deg]];
    let mut approaches = Vec::new();
    for runway in &field.runways {
        let [a, b] = &runway.ends;
        for (end, other) in [(a, b), (b, a)] {
            points.push([end.lon_deg, end.lat_deg]);
            let xyz = |p: &sim_scenery::RunwayEndRecord| {
                geodetic_to_ecef(&Geodetic::from_degrees(p.lat_deg, p.lon_deg, 0.))
            };
            let origin = xyz(end);
            if let Some(direction) = (origin - xyz(other)).try_normalize() {
                for d in [1500., 750., 2250.] {
                    let geo = ecef_to_geodetic(origin + d * direction);
                    approaches.push([geo.lon_deg(), geo.lat_deg()]);
                }
            }
        }
    }
    points.extend(approaches);
    points
}

fn select(
    sources: &mut [Photo],
    points: &[[f64; 2]],
    count: u64,
) -> Result<BTreeMap<TileId, usize>, GroundError> {
    sources.sort_by_key(|s| std::cmp::Reverse(s.profile.max_zoom));
    let mut tiles = BTreeMap::new();
    // A continuous backdrop at the field and both ends survives overscaling
    // and oblique views before spending the remaining slots on short-range detail.
    for (target, radius) in [
        (10, 1),
        (12, 0),
        (13, 0),
        (15, 0),
        (14, 0),
        (13, 1),
        (15, 1),
        (14, 1),
        (12, 1),
        (15, 2),
        (14, 2),
        (13, 2),
        (11, 1),
    ] {
        for &[lon, lat] in points {
            for s in sources.iter() {
                let z = target.min(s.profile.max_zoom);
                // A one-tile ring around z10 costs as much as one at z15
                // but can extend tens of kilometres beyond the active field.
                if z <= 6 || z < s.profile.min_zoom || (z < target && target != 10) {
                    continue;
                }
                let w = Window::new(s.bounds, z).ok_or(GroundError::Coverage)?;
                let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, z);
                let Some(region) = w.around(x, y, radius) else {
                    continue;
                };
                let mut ring: Vec<_> = region.tiles().collect();
                if target == 10 {
                    clip_backdrop(&mut ring, lon, lat, z, x, y);
                }
                ring.sort_by_key(|&(_, u, v)| x.abs_diff(u) + y.abs_diff(v));
                for (zoom, x, y) in ring {
                    if tiles.len() as u64 >= count {
                        return Ok(tiles);
                    }
                    tiles.entry(TileId { zoom, x, y }).or_insert(s.owner);
                }
            }
        }
    }
    Ok(tiles)
}

// Keep a 5 km backdrop near tile boundaries without loading every neighbour.
fn clip_backdrop(ring: &mut Vec<(u8, u32, u32)>, lon: f64, lat: f64, z: u8, x: u32, y: u32) {
    let (u, v) = earth3d_core::lon_lat_to_tile_local(lon, lat, z, x, y, 1.);
    let tile_m =
        std::f64::consts::TAU * sim_geo::WGS84_A * lat.to_radians().cos() / f64::from(1u32 << z);
    let near = |centre: u32, frac: f64, test: u32| {
        (f64::from(centre) + frac - f64::from(test) - 0.5).abs() <= 0.5 + 5000. / tile_m
    };
    ring.retain(|&(_, tx, ty)| near(x, u, tx) && near(y, v, ty));
}
