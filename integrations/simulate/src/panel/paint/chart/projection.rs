//! North-up local overview. Longitude is unwrapped around a common meridian
//! so a short date-line route fits the same view as an inland route.

use super::{FRAME, ResourcePanel};
use earth3d_publish::library::route::{Gap, Sample};

pub(super) struct Projection {
    lon: f64,
    lat: f64,
    x_scale: f64,
    y_scale: f64,
}

fn wrap(angle: f64) -> f64 {
    (angle + 180.).rem_euclid(360.) - 180.
}

impl Projection {
    pub fn for_panel(panel: &ResourcePanel) -> Option<Self> {
        if panel.focus
            && let Some((_, entry)) = panel.entries.get(panel.selected)
            && !entry.footprint.is_empty()
        {
            return Self::fit(entry.footprint.iter().copied());
        }
        if let Some(view) = &panel.coverage {
            return Self::fit(view.samples.iter().map(|s| s.position));
        }
        Self::fit(
            panel
                .entries
                .iter()
                .flat_map(|(_, e)| e.footprint.iter().copied()),
        )
    }

    pub(super) fn fit(mut points: impl Iterator<Item = [f64; 2]>) -> Option<Self> {
        let [origin, latitude] = points.next()?;
        let (mut west, mut east, mut south, mut north) = (0_f64, 0_f64, latitude, latitude);
        for [x, y] in points {
            let lon = wrap(x - origin);
            west = west.min(lon);
            east = east.max(lon);
            south = south.min(y);
            north = north.max(y);
        }
        let lat = (north + south) * 0.5;
        let cos = lat.to_radians().cos().max(0.01);
        let [_, _, w, h] = FRAME;
        let scale = (f64::from(w - 112.) / ((east - west) * cos).max(0.001))
            .min(f64::from(h - 54.) / (north - south).max(0.001));
        Some(Self {
            lon: wrap(origin + (west + east) * 0.5),
            lat,
            x_scale: cos * scale,
            y_scale: scale,
        })
    }

    pub fn xy(&self, [lon, lat]: [f64; 2]) -> [f32; 2] {
        let [x, y, w, h] = FRAME;
        [
            x + w * 0.5 + (wrap(lon - self.lon) * self.x_scale) as f32,
            y + h * 0.5 - ((lat - self.lat) * self.y_scale) as f32,
        ]
    }

    pub fn degrees(&self, x: f32, y: f32) -> [f64; 2] {
        let [left, top, w, h] = FRAME;
        [
            wrap(self.lon + f64::from(x - left - w * 0.5) / self.x_scale),
            self.lat - f64::from(y - top - h * 0.5) / self.y_scale,
        ]
    }

    pub fn crosses_seam(&self, a: [f32; 2], b: [f32; 2]) -> bool {
        f64::from((a[0] - b[0]).abs()) > 180. * self.x_scale
    }
}

pub(super) struct Span {
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub missing: bool,
}

// Keep the original distance scale even for long flights with decimated
// display paths. Every gap edge uses its containing 2 km geodesic chord.
fn point(samples: &[Sample], m: f64) -> Option<[f64; 2]> {
    let at = samples.partition_point(|s| s.distance_m < m);
    let Some(b) = samples.get(at) else {
        return samples.last().map(|s| s.position);
    };
    if b.distance_m == m || at == 0 {
        return Some(b.position);
    }
    let a = samples.get(at - 1)?;
    let t = (m - a.distance_m) / (b.distance_m - a.distance_m);
    let [x, y] = a.position;
    Some([
        wrap(x + wrap(b.position[0] - x) * t),
        y + (b.position[1] - y) * t,
    ])
}

pub(super) fn spans(samples: &[Sample], gaps: &[Gap]) -> Option<Vec<Span>> {
    let end = samples.last()?.distance_m;
    // Reserve command-buffer space for polygons and labels. An over-complex
    // route keeps the numeric report and never paints over an omitted gap.
    if gaps.len() > 240 {
        return None;
    }
    let stride = samples.len().div_ceil(640).max(1);
    let mut breaks: Vec<f64> = samples
        .iter()
        .step_by(stride)
        .map(|p| p.distance_m)
        .collect();
    breaks.extend(gaps.iter().flat_map(|g| [g.start_m, g.end_m]));
    breaks.push(end);
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    let mut out = Vec::new();
    for &[a, b] in breaks.array_windows() {
        let i = gaps.partition_point(|g| g.end_m <= a);
        out.push(Span {
            a: point(samples, a)?,
            b: point(samples, b)?,
            missing: gaps.get(i).is_some_and(|g| g.start_m < b),
        });
    }
    Some(out)
}
