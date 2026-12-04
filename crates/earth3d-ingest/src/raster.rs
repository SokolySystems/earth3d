//! Terrarium DEM elevation sampler and USGS National Map aerial roof color sampler.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use earth3d_core::{FootprintPolygon, lon_lat_to_tile_local, lon_lat_to_tile_xy};
use image::{DynamicImage, GenericImageView, Pixel};

use crate::error::IngestError;
use crate::http_cache::HttpCache;

const TERRARIUM_URL: &str = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium";
const USGS_IMAGERY_URL: &str =
    "https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer/tile";
const NYC_ORTHO_2024_URL: &str = "https://tiles.arcgis.com/tiles/yG5s3afENB5iO9fj/arcgis/rest/services/NYC_Orthos_2024/MapServer/tile";
const NYC_ORTHO_ZOOM: u8 = 17;

type TileCacheMap = HashMap<(u8, u32, u32), Option<Arc<DynamicImage>>>;

/// Samples ground elevation in meters from AWS/Mapzen Terrarium PNG elevation tiles.
#[derive(Clone)]
pub struct TerrariumDemSampler {
    cache: HttpCache,
    zoom: u8,
    tiles: Arc<Mutex<TileCacheMap>>,
}

impl TerrariumDemSampler {
    /// Creates a DEM sampler at tile zoom level `zoom` (recommended `12` or `13`).
    #[must_use]
    pub fn new(cache: HttpCache, zoom: u8) -> Self {
        Self {
            cache,
            zoom,
            tiles: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Samples elevation (meters) at `(lon_deg, lat_deg)` using bilinear interpolation.
    pub fn sample_elevation_m(&self, lon_deg: f64, lat_deg: f64) -> Option<f32> {
        let (tx, ty) = lon_lat_to_tile_xy(lon_deg, lat_deg, self.zoom);
        let img = self.load_tile(tx, ty)?;
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return None;
        }
        let (px, py) = lon_lat_to_tile_local(lon_deg, lat_deg, self.zoom, tx, ty, f64::from(w));
        let x0 = (px.floor() as u32).min(w.saturating_sub(1));
        let y0 = (py.floor() as u32).min(h.saturating_sub(1));
        let x1 = (x0.saturating_add(1)).min(w.saturating_sub(1));
        let y1 = (y0.saturating_add(1)).min(h.saturating_sub(1));
        let fx = (px - f64::from(x0)).clamp(0.0, 1.0);
        let fy = (py - f64::from(y0)).clamp(0.0, 1.0);

        let e00 = decode_terrarium_pixel(&img, x0, y0);
        let e10 = decode_terrarium_pixel(&img, x1, y0);
        let e01 = decode_terrarium_pixel(&img, x0, y1);
        let e11 = decode_terrarium_pixel(&img, x1, y1);
        let top = e00 + (e10 - e00) * fx;
        let bot = e01 + (e11 - e01) * fx;
        Some((top + (bot - top) * fy) as f32)
    }

    /// Pre-warms DEM tiles covering a list of `(lon_deg, lat_deg)` points.
    pub fn prefetch_points(&self, pts: &[(f64, f64)]) {
        for &(lon, lat) in pts {
            let (tx, ty) = lon_lat_to_tile_xy(lon, lat, self.zoom);
            let _ = self.load_tile(tx, ty);
        }
    }

    fn load_tile(&self, tx: u32, ty: u32) -> Option<Arc<DynamicImage>> {
        let key = (self.zoom, tx, ty);
        if let Ok(guard) = self.tiles.lock()
            && let Some(cached) = guard.get(&key)
        {
            return cached.clone();
        }
        let url = format!("{TERRARIUM_URL}/{}/{tx}/{ty}.png", self.zoom);
        let decoded = decode_cached_image(&self.cache, &url).ok().map(Arc::new);
        if let Ok(mut guard) = self.tiles.lock() {
            guard.insert(key, decoded.clone());
        }
        decoded
    }
}

/// Samples realistic building roof RGB colors from USGS National Map aerial imagery tiles.
#[derive(Clone)]
pub struct AerialRoofSampler {
    cache: HttpCache,
    zoom: u8,
    tiles: Arc<Mutex<TileCacheMap>>,
}

impl AerialRoofSampler {
    /// Creates an aerial roof color sampler at `zoom` (recommended `15`).
    #[must_use]
    pub fn new(cache: HttpCache, zoom: u8) -> Self {
        Self {
            cache,
            zoom,
            tiles: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Samples a representative roof RGB `[R, G, B]` inside `poly`, discarding deep shadow pixels.
    pub fn sample_roof_rgb(&self, poly: &FootprintPolygon) -> Option<[u8; 3]> {
        let center = poly.centroid()?;
        let mut samples = Vec::with_capacity(5);
        if let Some(rgb) = self.sample_point(center.lon, center.lat) {
            samples.push(rgb);
        }
        for pt in poly
            .exterior
            .iter()
            .step_by((poly.exterior.len() / 4).max(1))
            .take(4)
        {
            let mid_lon = 0.7 * center.lon + 0.3 * pt.lon;
            let mid_lat = 0.7 * center.lat + 0.3 * pt.lat;
            if let Some(rgb) = self.sample_point(mid_lon, mid_lat) {
                samples.push(rgb);
            }
        }
        if samples.is_empty() {
            return None;
        }
        samples.sort_by_key(|c| {
            u16::from(c[0])
                .wrapping_add(u16::from(c[1]))
                .wrapping_add(u16::from(c[2]))
        });
        // Pick upper-middle sample to avoid dark shadow bias from tall skyscrapers
        let pick_idx = (samples.len() * 2) / 3;
        samples.get(pick_idx).or_else(|| samples.first()).copied()
    }

    fn sample_point(&self, lon_deg: f64, lat_deg: f64) -> Option<[u8; 3]> {
        if is_inside_nyc(lon_deg, lat_deg)
            && let Some(rgb) = self.sample_url_point(lon_deg, lat_deg, NYC_ORTHO_ZOOM, true)
        {
            return Some(rgb);
        }
        self.sample_url_point(lon_deg, lat_deg, self.zoom, false)
    }

    fn sample_url_point(
        &self,
        lon_deg: f64,
        lat_deg: f64,
        zoom: u8,
        is_nyc: bool,
    ) -> Option<[u8; 3]> {
        let (tx, ty) = lon_lat_to_tile_xy(lon_deg, lat_deg, zoom);
        let img = self.load_tile(zoom, tx, ty, is_nyc)?;
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return None;
        }
        let (px, py) = lon_lat_to_tile_local(lon_deg, lat_deg, zoom, tx, ty, f64::from(w));
        let x = (px as u32).min(w.saturating_sub(1));
        let y = (py as u32).min(h.saturating_sub(1));
        Some(img.get_pixel(x, y).to_rgb().0)
    }

    fn load_tile(&self, zoom: u8, tx: u32, ty: u32, is_nyc: bool) -> Option<Arc<DynamicImage>> {
        let key = (zoom, tx, ty);
        if let Ok(guard) = self.tiles.lock()
            && let Some(cached) = guard.get(&key)
        {
            return cached.clone();
        }
        let url = if is_nyc {
            format!("{NYC_ORTHO_2024_URL}/{zoom}/{ty}/{tx}")
        } else {
            // ArcGIS MapServer tile order is /{z}/{y}/{x}
            format!("{USGS_IMAGERY_URL}/{zoom}/{ty}/{tx}")
        };
        let decoded = decode_cached_image(&self.cache, &url).ok().map(Arc::new);
        if let Ok(mut guard) = self.tiles.lock() {
            guard.insert(key, decoded.clone());
        }
        decoded
    }
}

fn is_inside_nyc(lon: f64, lat: f64) -> bool {
    (-74.26..=-73.70).contains(&lon) && (40.49..=40.92).contains(&lat)
}

fn decode_terrarium_pixel(img: &DynamicImage, x: u32, y: u32) -> f64 {
    let rgb = img.get_pixel(x, y).to_rgb();
    f64::from(rgb.0[0]) * 256.0 + f64::from(rgb.0[1]) + f64::from(rgb.0[2]) / 256.0 - 32_768.0
}

fn decode_cached_image(cache: &HttpCache, url: &str) -> Result<DynamicImage, IngestError> {
    let bytes = cache.get_bytes(url)?;
    image::load_from_memory(&bytes).map_err(|err| IngestError::Raster {
        url: url.to_string(),
        reason: err.to_string(),
    })
}
