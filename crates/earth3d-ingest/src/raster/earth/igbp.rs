//! Keep categorical samples intact through reprojection. Process a bounded
//! latitude band at a time so the full 4 GiB Mercator grid is never resident.
use super::*;
use earth3d_core::ground::igbp::{Class, ZOOM};

#[cfg(test)]
mod tests;

const DIGEST: &str = "2f3d30048f1d02394a5564c05c7011ffd0b087a676796b7d1f149cbc6325d764";
const WIDTH: usize = 256 << ZOOM;
const BANDS: usize = 16;
const HEIGHT: usize = WIDTH / BANDS;

/// Compile the 2021 T1 mosaic into one complete IGBP level in XYZ row order.
/// Use a private scratch directory. The nearest source pixel owns each texel.
///
/// # Errors
/// Rejects unknown inputs, unsupported class codes, GDAL and I/O failures.
pub fn tiles_blocking(input: &Path, dir: &Path) -> Result<Vec<Vec<u8>>, IngestError> {
    let file = input.canonicalize().map_err(|e| io(input, e))?;
    let mut hash = Sha256::new();
    let mut reader = BufReader::new(File::open(&file).map_err(|e| io(&file, e))?);
    std::io::copy(&mut reader, &mut hash).map_err(|e| io(&file, e))?;
    if format!("{:x}", hash.finalize()) != DIGEST {
        return Err(invalid(input, format!("expected SHA-256 {DIGEST}")));
    }
    let mut tiles = Vec::new();
    let output = dir.join("classes.raw");
    for i in 0..BANDS {
        warp_band_blocking(&file, &output, i)?;
        let mut file = File::open(&output).map_err(|e| io(&output, e))?;
        if file.metadata().map_err(|e| io(&output, e))?.len() != (HEIGHT * WIDTH) as u64 {
            return Err(invalid(&output, "incomplete MODIS band"));
        }
        let mut row = vec![0u8; WIDTH * 256];
        for _ in 0..HEIGHT / 256 {
            file.read_exact(&mut row).map_err(|e| io(&output, e))?;
            tiles.extend(encode_row(&row, WIDTH, &output)?);
        }
    }
    Ok(tiles)
}

fn warp_band_blocking(input: &Path, output: &Path, index: usize) -> Result<(), IngestError> {
    let edge = 20_037_508.342_789_244;
    let at = |band: usize| (edge * (1. - 2. * band as f64 / BANDS as f64)).to_string();
    // Input overviews are not guaranteed to use categorical resampling.
    run_blocking(
        Command::new("gdalwarp")
            .args([
                "-q",
                "-overwrite",
                "-of",
                "ENVI",
                "-ot",
                "Byte",
                "-r",
                "near",
                "-ovr",
                "NONE",
                "-srcnodata",
                // GDAL would remap valid source zeros to class 1 to avoid
                // colliding with the destination sentinel.
                "0",
                "-dstnodata",
                "0",
                "-t_srs",
                "EPSG:3857",
                "-te",
                &at(BANDS),
                &at(index + 1),
                &at(0),
                &at(index),
                "-ts",
                &WIDTH.to_string(),
                &HEIGHT.to_string(),
            ])
            .arg(input)
            .arg(output),
    )
}

fn encode_row(row: &[u8], width: usize, path: &Path) -> Result<Vec<Vec<u8>>, IngestError> {
    if width == 0 || !width.is_multiple_of(256) || row.len() != width * 256 {
        return Err(invalid(path, "incomplete MODIS row"));
    }
    (0..width / 256)
        .into_par_iter()
        .map(|x| {
            let mut samples = Vec::with_capacity(256 * 256);
            for line in row.chunks_exact(width) {
                let tile = line
                    .get(x * 256..(x + 1) * 256)
                    .ok_or_else(|| invalid(path, "short MODIS row"))?;
                samples.extend_from_slice(tile);
            }
            if samples.iter().any(|v| *v > Class::Water as u8) {
                return Err(invalid(path, "unknown MODIS IGBP sample"));
            }
            let mut png = Vec::new();
            PngEncoder::new_with_quality(&mut png, CompressionType::Default, FilterType::NoFilter)
                .write_image(&samples, 256, 256, ExtendedColorType::L8)
                .map_err(|e| invalid(path, e.to_string()))?;
            Ok(png)
        })
        .collect()
}
