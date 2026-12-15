//! Build-time sampling of the USGS 1/3 arc-second bare-earth DEM in CONUS.
//! Runtime clients only need the ordinary Terrarium decoder.

use super::IngestError;
use earth3d_core::tile_bounds;
use std::process::Command;

/// National Map release directory, with the northwest corner naming each degree.
pub const ROOT: &str = "https://prd-tnm.s3.amazonaws.com/StagedProducts/Elevation/13/TIFF/current";

type Xyz = (u8, u32, u32);

fn sources((z, x, y): Xyz) -> Vec<String> {
    let b = tile_bounds(z, x, y);
    let mut urls = vec![];
    for south in b.min_lat.floor() as i32..b.max_lat.ceil() as i32 {
        for west in b.min_lon.floor() as i32..b.max_lon.ceil() as i32 {
            let id = format!("n{:02}w{:03}", south + 1, -west);
            urls.push(format!("/vsicurl/{ROOT}/{id}/USGS_13_{id}.tif"));
        }
    }
    urls
}

fn extent((z, x, y): Xyz) -> [String; 4] {
    let edge = std::f64::consts::PI * 6_378_137.;
    let step = 2. * edge / f64::from(1u32 << z);
    let west = f64::from(x) * step - edge;
    let north = edge - f64::from(y) * step;
    [west, north - step, west + step, north].map(|v| v.to_string())
}

fn invalid((z, x, y): Xyz, reason: impl Into<String>) -> IngestError {
    IngestError::Raster {
        url: format!("{ROOT} (XYZ {z}/{x}/{y})"),
        reason: reason.into(),
    }
}

/// Warp a single CONUS z12 or z13 tile into the simulator's orthometric datum.
/// GDAL reads ranges of the source GeoTIFFs and streams row-major pixel centers.
///
/// # Errors
/// Returns an error on unsupported coordinates, unavailable GDAL or transformation
/// grids, failed upstream reads, missing coverage or invalid elevation samples.
pub fn tile_blocking(xyz: Xyz) -> Result<Vec<u8>, IngestError> {
    let (z, x, y) = xyz;
    if !matches!(z, 12 | 13) || x >= 1 << z || y >= 1 << z {
        return Err(invalid(xyz, "expected a z12 or z13 tile"));
    }
    let b = tile_bounds(z, x, y);
    if b.min_lon < -126. || b.max_lon > -65. || b.min_lat < 23. || b.max_lat > 51. {
        return Err(invalid(xyz, "outside the contiguous US"));
    }
    // Never silently accept an identity vertical operation if grids are absent.
    let output = Command::new("gdalwarp")
        .env("GDAL_DISABLE_READDIR_ON_OPEN", "EMPTY_DIR")
        .env("CPL_VSIL_CURL_ALLOWED_EXTENSIONS", ".tif")
        .env("GDAL_HTTP_TIMEOUT", "45")
        .env("PROJ_NETWORK", "OFF")
        .args([
            "-q",
            "-of",
            "XYZ",
            "-ot",
            "Float32",
            "-s_srs",
            "EPSG:4269+5703",
            "-t_srs",
            "EPSG:3857+5773",
            "-vshift",
            "-to",
            "ALLOW_BALLPARK=NO",
            "-r",
            "average",
            "-te",
        ])
        .args(extent(xyz))
        .args(["-ts", "256", "256", "-dstnodata", "-999999"])
        .args(sources(xyz))
        .arg("/vsistdout/")
        .output()
        .map_err(|source| IngestError::Io {
            path: "gdalwarp".into(),
            source,
        })?;
    if !output.status.success() {
        return Err(invalid(
            xyz,
            format!(
                "gdalwarp {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    let text = std::str::from_utf8(&output.stdout).map_err(|e| invalid(xyz, e.to_string()))?;
    encode(xyz, text)
}

fn encode(xyz: Xyz, text: &str) -> Result<Vec<u8>, IngestError> {
    let mut rgb = image::RgbImage::new(256, 256);
    let mut rows = text.lines();
    for (i, pixel) in rgb.pixels_mut().enumerate() {
        let mut fields = rows.next().unwrap_or_default().split_ascii_whitespace();
        let h = fields
            .nth(2)
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| (-11500.0..=9500.0).contains(v) && fields.next().is_none())
            .ok_or_else(|| invalid(xyz, format!("invalid elevation at pixel {i}, check 3DEP coverage and local NAVD88/EGM96 grids")))?;
        let [_, r, g, b] = (((h + 32768.) * 256.).round() as u32).to_be_bytes();
        *pixel = image::Rgb([r, g, b]);
    }
    if rows.next().is_some() {
        return Err(invalid(xyz, "excess elevation samples"));
    }
    let mut out = std::io::Cursor::new(vec![]);
    rgb.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| invalid(xyz, e.to_string()))?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests;
