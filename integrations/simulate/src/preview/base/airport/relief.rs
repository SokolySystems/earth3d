//! A local visual DEM derived from the immutable base and the host's runway datum.
//! Never feed a generated tile back into the simulation or the next tile.
use super::*;
use crate::preview::ground::TILE_BYTES;
use glam::DVec2;
use sim_geo::{Geodetic, WGS84_A};
use sim_scenery::{
    ElevationSource, RunwayDatum, RunwaySurfaceKind, TerrariumTile, TileId, project_to_tile,
    tile_point_to_geodetic,
};
use std::f64::consts::TAU;

#[cfg(test)]
mod tests;

// Bound CPU and GPU work even when the host grants a very large cache.
const MAX_TILES: u64 = 16;
const SIDE: u32 = 256;
// Feather the coarse elevation error both sideways and beyond each end.
// A narrow shoulder alone can leave a ridge hiding the simulated airport.
const TAPER_M: f64 = 1_000.;
const EXTEND_M: f64 = 1_500.;

pub(super) fn grade(
    ground: &mut Ground,
    field: &AirportRecord,
    spare: u64,
    datum: Option<&RunwayDatum>,
) -> Result<(), GroundError> {
    let count = (spare / TILE_BYTES).min(MAX_TILES);
    if count == 0 {
        return Ok(());
    }
    let Some(patch) = Patch::plan(field, count) else {
        return Ok(());
    };
    let local;
    let datum = match datum {
        Some(d) => d,
        None => {
            local = RunwayDatum::builtin();
            &local
        }
    };
    let epoch = datum.generation();
    let mut tiles = Vec::new();
    for id in patch.ids {
        let tile = raster(id, &ground.scenery, &patch.frame, &patch.strips, datum)?;
        tiles.push((id, tile));
    }
    // A changing host profile cannot supply a coherent patch in this pass.
    if epoch != datum.generation() {
        return Ok(());
    }
    let bytes = tiles.len() as u64 * TILE_BYTES;
    let catalog = Arc::make_mut(&mut ground.scenery);
    for (id, tile) in tiles {
        catalog.insert_elevation(id, tile)?;
    }
    ground.decoded_bytes = ground.decoded_bytes.saturating_add(bytes);
    Ok(())
}

// A local Mercator plane measures distances only for the broad transition.
// Simulate evaluates the actual pavement and its shoulders in WGS84.
struct Frame {
    origin: DVec2,
    scale: f64,
}

impl Frame {
    fn local(&self, world: DVec2) -> DVec2 {
        let d = world - self.origin;
        DVec2::new(d.x - d.x.round(), d.y) * self.scale
    }

    fn strip(&self, runway: &sim_scenery::RunwayRecord) -> Option<Strip> {
        let [a, b] = &runway.ends;
        let start = self.local(world(a.lat_deg, a.lon_deg)?);
        let delta = self.local(world(b.lat_deg, b.lon_deg)?) - start;
        let h = f64::from(a.elevation_msl_m);
        let rise = f64::from(b.elevation_msl_m) - h;
        let half = f64::from(runway.width_m) * 0.5;
        (delta.length_squared() > 1. && h.is_finite() && rise.is_finite() && half.is_finite())
            .then_some(Strip {
                start,
                delta,
                axis: delta.normalize(),
                inverse: delta / delta.length_squared(),
                h,
                rise,
                half: half.clamp(0., 200.),
            })
    }
}

fn world(lat: f64, lon: f64) -> Option<DVec2> {
    let c = project_to_tile(&Geodetic::from_degrees(lat, lon, 0.), 0)?;
    Some(DVec2::new(c.u, c.v))
}

struct Strip {
    start: DVec2,
    delta: DVec2,
    axis: DVec2,
    inverse: DVec2,
    h: f64,
    rise: f64,
    half: f64,
}

struct Patch {
    frame: Frame,
    strips: Vec<Strip>,
    ids: Vec<TileId>,
}

impl Patch {
    fn plan(field: &AirportRecord, count: u64) -> Option<Self> {
        let frame = Frame {
            origin: world(field.lat_deg, field.lon_deg)?,
            scale: TAU * WGS84_A * field.lat_deg.to_radians().cos(),
        };
        let strips = field
            .runways
            .iter()
            .filter(|r| r.surface != RunwaySurfaceKind::Water)
            .map(|r| frame.strip(r))
            .collect::<Option<Vec<_>>>()?;
        if strips.is_empty() {
            return None;
        }
        // Distant terrain drapes request an ancestor. Leaving only the
        // fine patch creates a wall at the transition back to global relief.
        let (outer_lo, outer_hi) = frame.bounds(&strips, EXTEND_M, TAPER_M + 48.);
        let (lo, hi) = frame.bounds(&strips, 0., 400.);
        let ids = (11..=15).rev().find_map(|z| {
            // Keep the sample spacing narrow enough to represent the shoulders.
            let step = frame.scale / f64::from((1u32 << z) * SIDE);
            if !(5.0..=20.0).contains(&step) {
                return None;
            }
            let mut detail = rectangle(lo, hi, z, count)?;
            let spare = count - detail.len() as u64;
            detail.extend(rectangle(outer_lo, outer_hi, 10, spare)?);
            // An intermediate level narrows sampling differences when a
            // drape switches from the distant terrain to the field.
            if z > 12
                && let Some(middle) = rectangle(outer_lo, outer_hi, 12, count - detail.len() as u64)
            {
                detail.extend(middle);
            }
            Some(detail)
        })?;
        Some(Self { frame, strips, ids })
    }
}

impl Frame {
    fn bounds(&self, strips: &[Strip], extension: f64, padding: f64) -> (DVec2, DVec2) {
        let mut lo = DVec2::splat(f64::INFINITY);
        let mut hi = -lo;
        for s in strips {
            let extra = s.axis * extension;
            let end = s.start + s.delta + extra;
            let pad = DVec2::splat(s.half + padding);
            lo = lo.min((s.start - extra).min(end) - pad);
            hi = hi.max((s.start - extra).max(end) + pad);
        }
        (self.origin + lo / self.scale, self.origin + hi / self.scale)
    }
}

fn rectangle(lo: DVec2, hi: DVec2, zoom: u8, count: u64) -> Option<Vec<TileId>> {
    let n = 1i32 << zoom;
    let a = (lo * f64::from(n)).floor().as_ivec2();
    let b = (hi * f64::from(n)).floor().as_ivec2();
    if a.y < 0 || b.y >= n || a.x > b.x || a.y > b.y {
        return None;
    }
    let width = i64::from(b.x) - i64::from(a.x) + 1;
    let height = i64::from(b.y - a.y) + 1;
    if (width * height) as u64 > count {
        return None;
    }
    Some(
        (a.y..=b.y)
            .flat_map(|y| {
                (a.x..=b.x).map(move |x| TileId {
                    zoom,
                    x: x.rem_euclid(n) as u32,
                    y: y as u32,
                })
            })
            .collect(),
    )
}

// The parent is at most z6. At z10 or finer its texel centres fall on
// multiples of eight child pixels, so interpolate between those knots.
fn row(catalog: &CatalogScenery, id: TileId, y: u32) -> Result<Vec<f64>, GroundError> {
    let mut samples = Vec::with_capacity(33);
    for x in (0..=SIDE).step_by(8) {
        let geo = tile_point_to_geodetic(id, f64::from(x) / 256., f64::from(y) / 256.)
            .ok_or(GroundError::Coverage)?;
        let h = catalog
            .ground_height_m(&geo)?
            .filter(|v| v.is_finite())
            .ok_or(GroundError::Coverage)?;
        samples.push(h);
    }
    Ok(samples)
}

fn raster(
    id: TileId,
    catalog: &CatalogScenery,
    frame: &Frame,
    strips: &[Strip],
    datum: &RunwayDatum,
) -> Result<TerrariumTile, GroundError> {
    let mut values = Vec::with_capacity(256 * 256);
    let mut top = row(catalog, id, 0)?;
    let n = f64::from(1u32 << id.zoom);
    let start = DVec2::new(f64::from(id.x), f64::from(id.y));
    for y in (0..SIDE).step_by(8) {
        let bottom = row(catalog, id, y + 8)?;
        for dy in 0..8 {
            let t = (f64::from(dy) + 0.5) / 8.;
            let v = (f64::from(y + dy) + 0.5) / 256.;
            for (i, ([a, b], [c, d])) in top.array_windows().zip(bottom.array_windows()).enumerate()
            {
                let left = a + (c - a) * t;
                let right = b + (d - b) * t;
                for dx in 0..8 {
                    let u = (i as f64 * 8. + f64::from(dx) + 0.5) / 256.;
                    let base = left + (right - left) * (f64::from(dx) + 0.5) / 8.;
                    let p = frame.local((start + DVec2::new(u, v)) / n);
                    let (h, near) = transition(p, base, strips);
                    let z = if near {
                        let geo = tile_point_to_geodetic(id, u, v).ok_or(GroundError::Coverage)?;
                        datum.blend(&geo, h)
                    } else {
                        h
                    };
                    values.push(z);
                }
            }
        }
        top = bottom;
    }
    Ok(TerrariumTile::from_heights(SIDE, SIDE, values)?)
}

fn transition(p: DVec2, base: f64, strips: &[Strip]) -> (f64, bool) {
    let mut near = false;
    let mut total = 0.;
    let mut target = 0.;
    let mut strength = 0f64;
    for strip in strips {
        let rel = p - strip.start;
        let t = rel.dot(strip.inverse).clamp(0., 1.);
        let end = rel - t * strip.delta;
        let axis = strip.axis;
        let along = end.dot(axis).clamp(-EXTEND_M, EXTEND_M);
        let distance = (end - axis * along).length() - strip.half;
        if distance >= TAPER_M {
            continue;
        }
        near |= distance < 125. && along.abs() < 150.;
        let u = (1. - distance / TAPER_M).min(1.);
        let w = u * u * (3. - 2. * u);
        strength = strength.max(w);
        total += w;
        target += w * (strip.h + t * strip.rise);
    }
    if total == 0. {
        return (base, false);
    }
    (base + (target / total - base) * strength, near)
}
