//! Stylized markings relative to the displaced landing thresholds.
//! Never infer pavement or lights from this decorative paint.
use super::*;
use sim_geo::{Geodetic, LocalFrame, ecef_to_geodetic, geodetic_to_ecef};
use sim_scenery::{CatalogVerticalDatum, LandingRunwayGeometry};

pub(super) fn append(field: &AirportRecord, features: &mut Vec<Value>) {
    let datum = CatalogVerticalDatum::OrthometricMslEgm96;
    for end in field.runways.iter().flat_map(|r| &r.ends) {
        if let Some(strip) = field.landing_runway(end.designator.as_str(), datum.into())
            && !strip.surface.is_unpaved()
            && strip.width_m >= 18.
            && strip.landing_length_m - strip.reciprocal_displaced_m >= 900.
        {
            paint(&strip, features);
        }
    }
}

fn paint(strip: &LandingRunwayGeometry, features: &mut Vec<Value>) {
    let threshold = Geodetic::from(strip.threshold);
    let origin = geodetic_to_ecef(&threshold);
    let local = LocalFrame::at(&threshold);
    let (sin, cos) = strip.true_bearing_rad.sin_cos();
    let forward = local.north() * cos + local.east() * sin;
    let right = local.east() * cos - local.north() * sin;
    let point = |x: f64, y: f64| {
        let p = ecef_to_geodetic(origin + forward * y + right * x);
        [
            (p.lon_deg() * 1e6).round() / 1e6,
            (p.lat_deg() * 1e6).round() / 1e6,
        ]
    };
    let w = strip.width_m.min(60.);
    let mut rectangles = Vec::new();
    for side in [-1., 1.] {
        let mut bar = |offset: f64, width: f64, from: f64, to: f64| {
            let x = offset * side - width / 2.;
            rectangles.push([[
                point(x, from),
                point(x + width, from),
                point(x + width, to),
                point(x, to),
                point(x, from),
            ]]);
        };
        for i in 0..5 {
            bar(w * (0.075 + 0.085 * f64::from(i)), 0.052 * w, 7., 38.);
        }
        bar(w * 0.27, w * 0.12, 290., 338.);
        bar(w * 0.24, w * 0.05, 145., 169.);
        bar(w * 0.32, w * 0.05, 145., 169.);
    }
    features.push(json!({"type":"Feature","properties":{"kind":"paint"},
        "geometry":{"type":"MultiPolygon","coordinates":rectangles}}));
}
