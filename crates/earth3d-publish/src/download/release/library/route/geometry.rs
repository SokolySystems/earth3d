//! Densify WGS84 geodesics, then clip short chords against the actual signed
//! footprint. Corridor proximity selects packs, but never fills centreline gaps.

use geographiclib_rs::{DirectGeodesic, Geodesic, InverseGeodesic};

use super::{Gap, Options, PublishError, Waypoint, reject};
use earth3d_core::RegionManifest;

const STEP_M: f64 = 2_000.;
const MAX_CHORDS: usize = 50_000;
type Point = [f64; 2];

struct Chord {
    start: Point,
    end: Point,
    offset: f64,
    length: f64,
    low: bool,
}

pub(super) struct Track {
    chords: Vec<Chord>,
    pub length: f64,
    covered: std::collections::BTreeMap<String, Vec<Gap>>,
    policy: Options,
}

fn valid([lon, lat]: Point) -> bool {
    (-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat)
}

fn wrap(angle: f64) -> f64 {
    (angle + 180.).rem_euclid(360.) - 180.
}

/// Local WGS84 samples in longitude, latitude order, at most 2 km apart.
/// Use for flight lookahead without storing coordinates in subscription reports.
///
/// # Errors
///
/// Invalid coordinates, degenerate plans or tracks beyond the chord budget.
pub fn centreline(waypoints: &[Waypoint]) -> Result<Vec<[f64; 2]>, PublishError> {
    let track = Track::new(waypoints, Options::default())?;
    Ok(track
        .chords
        .first()
        .map(|c| c.start)
        .into_iter()
        .chain(track.chords.iter().map(|c| c.end))
        .collect())
}

pub(crate) fn checked_ring(manifest: &RegionManifest) -> Result<Vec<Point>, PublishError> {
    let [w, s, e, n] = manifest.bounds;
    let ring = manifest.footprint_ring();
    if !valid([w, s])
        || !valid([e, n])
        || e <= w
        || n <= s
        || e - w > 180.
        || (!manifest.footprint.is_empty() && manifest.footprint.len() < 4)
        || ring.first() != ring.last()
        || ring.iter().any(|&p| !valid(p))
    {
        return Err(reject(format!(
            "invalid regional footprint for {}",
            manifest.region_id
        )));
    }
    Ok(ring)
}

/// Local map sample. Distances use the same ellipsoid chords as route gaps.
#[derive(Debug, Clone, Copy)]
pub struct Sample {
    /// Longitude and latitude in degrees.
    pub position: [f64; 2],
    /// Cumulative distance from the first fix.
    pub distance_m: f64,
}

/// Densify a private route for drawing the exact reported gap intervals.
/// Keep these coordinates on the client, outside catalog and release metadata.
///
/// # Errors
///
/// Rejects invalid, degenerate or excessive tracks.
pub fn samples(route: &[Waypoint]) -> Result<Vec<Sample>, PublishError> {
    let track = Track::new(route, Options::default())?;
    Ok(track
        .chords
        .first()
        .map(|c| Sample {
            position: c.start,
            distance_m: 0.,
        })
        .into_iter()
        .chain(track.chords.iter().map(|c| Sample {
            position: c.end,
            distance_m: c.offset + c.length,
        }))
        .collect())
}

impl Track {
    pub fn new(route: &[Waypoint], policy: Options) -> Result<Self, PublishError> {
        let mut track = Self {
            chords: Vec::new(),
            length: 0.,
            covered: Default::default(),
            policy,
        };
        let ellipsoid = Geodesic::wgs84();
        if route
            .iter()
            .any(|p| !valid([p.lon_deg, p.lat_deg]) || p.altitude_m.is_some_and(|h| !h.is_finite()))
        {
            return Err(reject("invalid flight plan coordinate or altitude"));
        }
        for [from, to] in route.array_windows() {
            track.append(&ellipsoid, *from, *to)?;
        }
        if track.chords.is_empty() {
            return Err(reject("need two distinct flight plan positions"));
        }
        Ok(track)
    }

    fn append(&mut self, earth: &Geodesic, a: Waypoint, b: Waypoint) -> Result<(), PublishError> {
        let (length, az, _, _): (f64, f64, f64, f64) =
            earth.inverse(a.lat_deg, a.lon_deg, b.lat_deg, b.lon_deg);
        if length < 1e-4 {
            return Ok(());
        }
        let count = (length / STEP_M).ceil() as usize;
        if self.chords.len().saturating_add(count) > MAX_CHORDS {
            return Err(reject("flight plan exceeds geometry budget"));
        }
        let mut start = [a.lon_deg, a.lat_deg];
        let step = length / count as f64;
        for i in 1..=count {
            let end = if i == count {
                [b.lon_deg, b.lat_deg]
            } else {
                let (lat, lon): (f64, f64) =
                    earth.direct(a.lat_deg, a.lon_deg, az, i as f64 * step);
                [lon, lat]
            };
            let t = (i as f64 - 0.5) / count as f64;
            let low = a
                .altitude_m
                .zip(b.altitude_m)
                .is_some_and(|(x, y)| x * (1. - t) + y * t <= self.policy.low_altitude_m);
            self.chords.push(Chord {
                start,
                end,
                offset: self.length,
                length: step,
                low,
            });
            start = end;
            self.length += step;
        }
        Ok(())
    }

    /// Some(true) requests approach detail. A pack can cover several
    /// non-contiguous intervals of a circuit.
    pub fn include(&mut self, manifest: &RegionManifest) -> Result<Option<bool>, PublishError> {
        let [w, _, e, _] = manifest.bounds;
        let ring = checked_ring(manifest)?;
        let mut hit = None;
        let mut covered = Vec::new();
        for (i, chord) in self.chords.iter().enumerate() {
            let departure = if i == 0 { self.policy.departure_m } else { 0. };
            let arrival = if i + 1 == self.chords.len() {
                self.policy.arrival_m
            } else {
                0.
            };
            let reach = self.policy.corridor_m.max(departure).max(arrival);
            if !chord.near(manifest.bounds, reach) {
                continue;
            }
            let d = chord.clip(&ring, (w + e) * 0.5, &mut covered);
            let endpoint = (i == 0 && d.start <= departure)
                || (i + 1 == self.chords.len() && d.end <= arrival);
            if d.nearest <= self.policy.corridor_m || endpoint {
                hit = Some(hit.unwrap_or(false) || endpoint || chord.low);
            }
        }
        if hit.is_some() {
            self.covered.insert(manifest.region_id.clone(), covered);
        }
        Ok(hit)
    }

    pub fn gaps(
        &self,
        regions: &[super::Region],
        include: impl Fn(super::MapScope) -> bool,
    ) -> Vec<Gap> {
        let mut spans: Vec<_> = regions
            .iter()
            .filter(|r| include(r.scope))
            .filter_map(|r| self.covered.get(&r.region))
            .flatten()
            .collect();
        spans.sort_by(|a, b| a.start_m.total_cmp(&b.start_m));
        let mut cursor: f64 = 0.;
        let mut gaps = Vec::new();
        for span in spans {
            if span.start_m > cursor + 1e-4 {
                gaps.push(Gap {
                    start_m: cursor,
                    end_m: span.start_m,
                });
            }
            cursor = cursor.max(span.end_m);
        }
        if self.length > cursor + 1e-4 {
            gaps.push(Gap {
                start_m: cursor,
                end_m: self.length,
            });
        }
        gaps
    }
}

struct Distance {
    start: f64,
    end: f64,
    nearest: f64,
}

impl Chord {
    fn near(&self, [w, s, e, n]: [f64; 4], reach: f64) -> bool {
        let [lon, lat] = self.start;
        let margin = (reach + self.length) / 110_000.;
        if lat + margin < s || lat - margin > n {
            return false;
        }
        let cos = (lat.abs() + margin).min(90.).to_radians().cos();
        (wrap(lon - (w + e) * 0.5).abs() - (e - w) * 0.5) * cos <= margin
    }

    // Local ellipsoid scales turn the chord into [0,length] on the x axis.
    // Shift the entire ring together so the date line cannot split a polygon.
    fn projection(&self, center: f64) -> impl Fn(Point) -> Point {
        let [lon, lat] = self.start;
        let phi = ((lat + self.end[1]) * 0.5).to_radians();
        let eccentricity = 0.006_694_379_990_14;
        let d = 1. - eccentricity * phi.sin().powi(2);
        let east = 6_378_137. * phi.cos() / d.sqrt();
        let north = 6_378_137. * (1. - eccentricity) / d.powf(1.5);
        let x = wrap(self.end[0] - lon).to_radians() * east;
        let y = (self.end[1] - lat).to_radians() * north;
        let scale = self.length / (x * x + y * y);
        let base = wrap(center - lon);
        move |[u, v]| {
            let dx = (u - center + base).to_radians() * east;
            let dy = (v - lat).to_radians() * north;
            [(dx * x + dy * y) * scale, (dy * x - dx * y) * scale]
        }
    }

    fn clip(&self, ring: &[Point], center: f64, spans: &mut Vec<Gap>) -> Distance {
        let mut dist = Distance {
            start: f64::INFINITY,
            end: f64::INFINITY,
            nearest: f64::INFINITY,
        };
        let project = self.projection(center);
        let mut crossings = Vec::new();
        let mut cover = |a: f64, b: f64| {
            if a <= 0. && b >= 0. {
                dist.start = 0.;
            }
            if a <= self.length && b >= self.length {
                dist.end = 0.;
            }
            let (start, end) = (a.max(0.), b.min(self.length));
            if start <= end {
                dist.nearest = 0.;
                spans.push(Gap {
                    start_m: self.offset + start,
                    end_m: self.offset + end,
                });
            }
        };
        for [a, b] in ring.array_windows() {
            let [x, y] = project(*a);
            let [u, v] = project(*b);
            if (y > 0.) != (v > 0.) {
                crossings.push(x + (u - x) * y / (y - v));
            }
            if y == 0. && v == 0. {
                cover(x.min(u), x.max(u));
            }
        }
        crossings.sort_by(f64::total_cmp);
        for [a, b] in crossings.as_chunks::<2>().0 {
            cover(*a, *b);
        }
        for [a, b] in ring.array_windows() {
            let [x, y] = project(*a);
            let [u, v] = project(*b);
            let (dx, dy) = (u - x, v - y);
            let distance = |target: f64| {
                let t = (((target - x) * dx - y * dy) / (dx * dx + dy * dy).max(f64::MIN_POSITIVE))
                    .clamp(0., 1.);
                (x + t * dx - target).hypot(y + t * dy)
            };
            dist.start = dist.start.min(distance(0.));
            dist.end = dist.end.min(distance(self.length));
            dist.nearest = dist.nearest.min((x - x.clamp(0., self.length)).hypot(y));
        }
        dist.nearest = dist.nearest.min(dist.start).min(dist.end);
        dist
    }
}
