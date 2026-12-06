//! Data-driven camera presets: one rule set for every region, labelled from data names.

mod clearance;
mod landmarks;
mod street;

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use super::{CameraPreset, PresetFeatures};
use crate::building::{BuildingRecord, GeoBbox, LonLat};
use clearance::{ensure_clear, open_ground_near};
use landmarks::{longest_bridge, waterfront};
use street::street_view;

const M_PER_DEG_LAT: f64 = 110_574.0;
const M_PER_DEG_LON_EQ: f64 = 111_320.0;
/// Default horizontal unit vector from target to camera (south-south-west), facing NNE.
const VIEW_FROM: (f64, f64) = (-0.5, -0.866);
const DENSITY_GRID: usize = 8;

fn preset(id: &str, label: &str, target: [f64; 3], camera: [f64; 3]) -> CameraPreset {
    CameraPreset {
        id: id.to_string(),
        label: label.to_string(),
        target,
        camera,
    }
}

/// Local metres east/north of `to` relative to `from`.
pub(super) fn delta_m(from: LonLat, to: LonLat) -> (f64, f64) {
    let cos_lat = libm::cos(from.lat.to_radians()).max(0.05);
    (
        (to.lon - from.lon) * M_PER_DEG_LON_EQ * cos_lat,
        (to.lat - from.lat) * M_PER_DEG_LAT,
    )
}

/// Camera placed `dist_m` from `at` along unit direction `dir` (east, north).
pub(super) fn look_at(
    (id, label): (&str, &str),
    at: LonLat,
    target_h: f64,
    dir: (f64, f64),
    dist_m: f64,
    eye_h: f64,
) -> CameraPreset {
    let cos_lat = libm::cos(at.lat.to_radians()).max(0.05);
    let lon = at.lon + dir.0 * dist_m / (M_PER_DEG_LON_EQ * cos_lat);
    let lat = at.lat + dir.1 * dist_m / M_PER_DEG_LAT;
    preset(id, label, [at.lon, at.lat, target_h], [lon, lat, eye_h])
}

pub(super) fn median_ground_m(buildings: &[BuildingRecord]) -> f64 {
    let mut g: Vec<f32> = buildings.iter().map(|b| b.ground_elev_m).collect();
    if g.is_empty() {
        return 0.0;
    }
    g.sort_by(f32::total_cmp);
    g.get(g.len() / 2).map_or(0.0, |v| f64::from(*v))
}

/// Centre of the grid cell holding the most building centroids.
fn densest_cell(bbox: GeoBbox, buildings: &[BuildingRecord]) -> Option<LonLat> {
    let mut counts = [0_u32; DENSITY_GRID * DENSITY_GRID];
    let span_lon = (bbox.max_lon - bbox.min_lon).max(1e-9);
    let span_lat = (bbox.max_lat - bbox.min_lat).max(1e-9);
    let cells = DENSITY_GRID as f64;
    for c in buildings.iter().filter_map(|b| b.footprint.centroid()) {
        let fx = libm::floor((c.lon - bbox.min_lon) / span_lon * cells);
        let fy = libm::floor((c.lat - bbox.min_lat) / span_lat * cells);
        if !(0.0..cells).contains(&fx) || !(0.0..cells).contains(&fy) {
            continue;
        }
        let idx = (fy as usize) * DENSITY_GRID + fx as usize;
        if let Some(slot) = counts.get_mut(idx) {
            *slot = slot.wrapping_add(1);
        }
    }
    let (best, &n) = counts.iter().enumerate().max_by_key(|(_, n)| **n)?;
    if n == 0 {
        return None;
    }
    let (cx, cy) = ((best % DENSITY_GRID) as f64, (best / DENSITY_GRID) as f64);
    Some(LonLat {
        lon: bbox.min_lon + (cx + 0.5) / cells * span_lon,
        lat: bbox.min_lat + (cy + 0.5) / cells * span_lat,
    })
}

fn tallest_preset(buildings: &[BuildingRecord]) -> Option<CameraPreset> {
    let b = buildings
        .iter()
        .filter(|b| b.height_m > 0.0)
        .max_by(|a, b| a.height_m.total_cmp(&b.height_m))?;
    let at = b.footprint.centroid()?;
    let (h, base) = (f64::from(b.height_m), f64::from(b.ground_elev_m));
    let label: String = alloc::format!("Tallest Building ({:.0} m)", b.height_m);
    Some(look_at(
        ("tallest", &label),
        at,
        base + h * 0.55,
        VIEW_FROM,
        (h * 2.2).max(250.0),
        base + h * 1.1 + 60.0,
    ))
}

/// Presets in order: overview, tallest building, densest blocks, street level, longest bridge,
/// waterfront — each only when the data supports it, with every eye moved clear of buildings.
#[must_use]
pub fn auto_camera_presets(
    bbox: GeoBbox,
    buildings: &[BuildingRecord],
    features: PresetFeatures<'_>,
) -> Vec<CameraPreset> {
    let ground = median_ground_m(buildings);
    let extent = bbox.width_m().max(bbox.height_m()).max(300.0);
    let mut out = vec![look_at(
        ("overview", "Overview"),
        bbox.center(),
        ground + 20.0,
        VIEW_FROM,
        extent * 0.8,
        ground + extent * 0.55,
    )];
    out.extend(tallest_preset(buildings));
    let dense_at = densest_cell(bbox, buildings);
    if let Some(at) = dense_at {
        let dense = ("dense", "Densest Blocks");
        out.push(look_at(
            dense,
            at,
            ground + 15.0,
            VIEW_FROM,
            450.0,
            ground + 220.0,
        ));
    }
    let focus = dense_at.unwrap_or_else(|| bbox.center());
    let street = street_view(focus, features.streets, buildings, ground).or_else(|| {
        dense_at.map(|at| {
            let at = open_ground_near(at, buildings).unwrap_or(at);
            look_at(
                ("street", "Street Level"),
                at,
                ground + 8.0,
                VIEW_FROM,
                140.0,
                ground + 28.0,
            )
        })
    });
    out.extend(street);
    out.extend(longest_bridge(
        bbox,
        features.bridges,
        features.waters,
        ground,
    ));
    out.extend(waterfront(bbox, features.waters, ground));
    out.into_iter()
        .map(|p| ensure_clear(p, buildings))
        .collect()
}
