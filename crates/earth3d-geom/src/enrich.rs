//! Terrain elevation (DEM) ground-pinning, slope skirts, and aerial roof color enrichment.

use earth3d_core::BuildingRecord;
use earth3d_ingest::{AerialRoofSampler, TerrariumDemSampler};
use rayon::prelude::*;

/// Configuration flags controlling DEM and aerial imagery enrichment.
#[derive(Clone, Copy, Debug)]
pub struct EnrichOptions {
    /// Sample ground elevation and slope-aware skirt depth from Terrarium DEM.
    pub enable_dem: bool,
    /// Sample roof RGB colors from USGS aerial imagery when no explicit roof color tag exists.
    pub enable_imagery: bool,
}

impl Default for EnrichOptions {
    fn default() -> Self {
        Self {
            enable_dem: true,
            enable_imagery: true,
        }
    }
}

/// Enriches `buildings` in parallel with DEM ground elevations, slope skirts, and aerial `roof_rgb`.
pub fn enrich_buildings(
    buildings: &mut [BuildingRecord],
    dem: Option<&TerrariumDemSampler>,
    aerial: Option<&AerialRoofSampler>,
    options: EnrichOptions,
) {
    if options.enable_dem
        && let Some(dem_sampler) = dem
    {
        let pts: Vec<(f64, f64)> = buildings
            .iter()
            .filter_map(|b| b.footprint.centroid().map(|c| (c.lon, c.lat)))
            .collect();
        dem_sampler.prefetch_points(&pts);
        buildings.par_iter_mut().for_each(|rec| {
            apply_dem_to_building(rec, dem_sampler);
        });
    }

    if options.enable_imagery
        && let Some(aerial_sampler) = aerial
    {
        buildings.par_iter_mut().for_each(|rec| {
            let is_default_gray = rec.roof_rgb == [128, 128, 132];
            if is_default_gray
                && !rec.is_part
                && let Some(rgb) = aerial_sampler.sample_roof_rgb(&rec.footprint)
            {
                rec.roof_rgb = rgb;
            }
        });
    }
}

fn apply_dem_to_building(rec: &mut BuildingRecord, dem: &TerrariumDemSampler) {
    let Some(center) = rec.footprint.centroid() else {
        return;
    };
    let mut min_elev = f32::INFINITY;
    let mut max_elev = f32::NEG_INFINITY;
    let mut sampled_any = false;

    if let Some(e) = dem.sample_elevation_m(center.lon, center.lat) {
        min_elev = min_elev.min(e);
        max_elev = max_elev.max(e);
        sampled_any = true;
    }
    let step = (rec.footprint.exterior.len() / 6).max(1);
    for pt in rec.footprint.exterior.iter().step_by(step).take(6) {
        if let Some(e) = dem.sample_elevation_m(pt.lon, pt.lat) {
            min_elev = min_elev.min(e);
            max_elev = max_elev.max(e);
            sampled_any = true;
        }
    }
    if !sampled_any {
        return;
    }

    if rec.ground_elev_m.abs() < 0.01 {
        rec.ground_elev_m = min_elev;
    }
    let slope_span = (max_elev - min_elev).max(0.0);
    rec.skirt_depth_m = (slope_span + 3.0).clamp(3.0, 10.0);
}
