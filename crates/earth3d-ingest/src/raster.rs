//! Terrarium DEM elevation sampler and open-orthophoto roof colour sampler.

pub mod earth;
pub mod three_dep;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use earth3d_core::{FootprintPolygon, GeoBbox, lon_lat_to_tile_local, lon_lat_to_tile_xy};
use image::{DynamicImage, GenericImageView, Pixel};

use crate::error::IngestError;
use crate::http_cache::HttpCache;

/// Public XYZ base for Terrarium elevation tiles.
pub const TERRARIUM_URL: &str = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium";

type TileCacheMap = HashMap<(u8, u32, u32), Option<Arc<DynamicImage>>>;
type LayerTileCacheMap = HashMap<(usize, u8, u32, u32), Option<Arc<DynamicImage>>>;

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

    /// Lowest and highest terrain elevation (meters) under `footprint`, sampled at its centroid
    /// and at up to six points spread along its outline.
    ///
    /// Every building is seated on the lowest sample, whatever its source, so neighbours from
    /// different sources stand on the same ground.
    pub fn footprint_elevation_range_m(&self, footprint: &FootprintPolygon) -> Option<(f32, f32)> {
        let center = footprint.centroid()?;
        let step = (footprint.exterior.len() / 6).max(1);
        let outline = footprint.exterior.iter().step_by(step).take(6);
        std::iter::once(&center)
            .chain(outline)
            .filter_map(|pt| self.sample_elevation_m(pt.lon, pt.lat))
            .fold(None, |range, e| {
                let (lo, hi) = range.unwrap_or((e, e));
                Some((lo.min(e), hi.max(e)))
            })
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

/// One XYZ imagery layer a roof sampler reads.
#[derive(Clone, Debug)]
pub struct RoofImageryLayer {
    /// Tile URL with `{z}`, `{x}`, `{y}` placeholders.
    pub url_template: String,
    /// Sampling zoom.
    pub zoom: u8,
    /// Area served, `None` for everywhere.
    pub bounds: Option<GeoBbox>,
}

/// Samples building roof RGB colours from open orthophoto XYZ layers (most detailed first).
#[derive(Clone)]
pub struct AerialRoofSampler {
    cache: HttpCache,
    layers: Vec<RoofImageryLayer>,
    tiles: Arc<Mutex<LayerTileCacheMap>>,
}

impl AerialRoofSampler {
    /// Creates a sampler over `layers`, tried in order until one returns a pixel.
    #[must_use]
    pub fn new(cache: HttpCache, layers: Vec<RoofImageryLayer>) -> Self {
        Self {
            cache,
            layers,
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
        self.layers.iter().enumerate().find_map(|(idx, layer)| {
            if layer
                .bounds
                .is_some_and(|b| !b.contains_point(lon_deg, lat_deg))
            {
                return None;
            }
            self.sample_layer_point(idx, layer, lon_deg, lat_deg)
        })
    }

    fn sample_layer_point(
        &self,
        idx: usize,
        layer: &RoofImageryLayer,
        lon_deg: f64,
        lat_deg: f64,
    ) -> Option<[u8; 3]> {
        let zoom = layer.zoom;
        let (tx, ty) = lon_lat_to_tile_xy(lon_deg, lat_deg, zoom);
        let img = self.load_tile(idx, layer, tx, ty)?;
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return None;
        }
        let (px, py) = lon_lat_to_tile_local(lon_deg, lat_deg, zoom, tx, ty, f64::from(w));
        let x = (px as u32).min(w.saturating_sub(1));
        let y = (py as u32).min(h.saturating_sub(1));
        Some(img.get_pixel(x, y).to_rgb().0)
    }

    fn load_tile(
        &self,
        idx: usize,
        layer: &RoofImageryLayer,
        tx: u32,
        ty: u32,
    ) -> Option<Arc<DynamicImage>> {
        let key = (idx, layer.zoom, tx, ty);
        if let Ok(guard) = self.tiles.lock()
            && let Some(cached) = guard.get(&key)
        {
            return cached.clone();
        }
        let url = xyz_url(&layer.url_template, layer.zoom, tx, ty);
        let decoded = decode_cached_image(&self.cache, &url).ok().map(Arc::new);
        if let Ok(mut guard) = self.tiles.lock() {
            guard.insert(key, decoded.clone());
        }
        decoded
    }
}

fn xyz_url(template: &str, zoom: u8, tx: u32, ty: u32) -> String {
    template
        .replace("{z}", &zoom.to_string())
        .replace("{x}", &tx.to_string())
        .replace("{y}", &ty.to_string())
}

/// Whether the XYZ `url_template` (`{z}`, `{x}`, `{y}`) serves a decodable image tile at
/// `zoom` for any of `points`; registry coverage boxes are coarse, so builds confirm imagery
/// really exists at full resolution before advertising or sampling it.
pub fn xyz_tile_available(
    cache: &HttpCache,
    url_template: &str,
    points: &[(f64, f64)],
    zoom: u8,
) -> bool {
    points.iter().any(|&(lon, lat)| {
        let (tx, ty) = lon_lat_to_tile_xy(lon, lat, zoom);
        decode_cached_image(cache, &xyz_url(url_template, zoom, tx, ty)).is_ok()
    })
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

/// Validate a 256 px tile for an offline pack. Preserve Terrarium and JPEG
/// bytes exactly. USGS also serves transparent PNGs at the coast; flatten
/// their unavailable pixels onto a neutral background for visual use only.
///
/// # Errors
/// Returns an error on missing data, unexpected dimensions, codec or corrupt payload.
pub fn ground_image_blocking(
    cache: &HttpCache,
    template: &str,
    xyz: (u8, u32, u32),
    elevation: bool,
) -> Result<Vec<u8>, IngestError> {
    let url = xyz_url(template, xyz.0, xyz.1, xyz.2);
    let data = cache.get_bytes(&url)?;
    validate_ground(data, url, elevation)
}

fn validate_ground(data: Vec<u8>, url: String, elevation: bool) -> Result<Vec<u8>, IngestError> {
    let invalid = |reason: String| IngestError::Raster {
        url: url.clone(),
        reason,
    };
    let expected = match image::guess_format(&data) {
        Ok(image::ImageFormat::Png) => image::ImageFormat::Png,
        Ok(image::ImageFormat::Jpeg) if !elevation => image::ImageFormat::Jpeg,
        _ => return Err(invalid("unsupported ground tile encoding".into())),
    };
    if data.len() > 512 * 1024 {
        return Err(invalid("tile exceeds 512 KiB".into()));
    }
    let reader = || image::ImageReader::with_format(std::io::Cursor::new(&data), expected);
    if reader()
        .into_dimensions()
        .map_err(|e| invalid(e.to_string()))?
        != (256, 256)
    {
        return Err(invalid("expected 256 by 256 pixels".to_owned()));
    }
    let decoded = reader().decode().map_err(|e| invalid(e.to_string()))?;
    if elevation && decoded.color().channel_count() < 3 {
        return Err(invalid("Terrarium requires RGB".to_owned()));
    }
    if !elevation && expected == image::ImageFormat::Png {
        let mut rgb = image::RgbImage::from_pixel(256, 256, image::Rgb([74, 93, 106]));
        let rgba = decoded.into_rgba8();
        if rgba.pixels().all(|pixel| pixel.0[3] == 0) {
            return Err(invalid("imagery is entirely empty".into()));
        }
        for (dst, src) in rgb.pixels_mut().zip(rgba.pixels()) {
            let mut pixel = dst.to_rgba();
            pixel.blend(src);
            *dst = pixel.to_rgb();
        }
        let mut encoded = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut encoded, 90)
            .encode_image(&rgb)
            .map_err(|e| invalid(e.to_string()))?;
        return Ok(encoded);
    }
    Ok(data)
}

#[cfg(test)]
mod tests;
