//! Compile a fixed pair of world rasters into complete Web Mercator pyramids.
//! GDAL is confined to the builder. Its largest raw level stays on disk.
pub mod cover;
pub mod igbp;
use crate::error::IngestError;
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::{
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType, PngEncoder},
    },
};
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
    process::Command,
};

/// Input identity determines both the georeferencing and the data interpretation.
#[derive(Clone, Copy)]
pub enum Layer {
    /// NOAA ETOPO 2022 surface GeoTIFF (60 arc seconds, EGM2008).
    Elevation,
    /// NASA Blue Marble Next Generation June 2004 base JPEG (2 km).
    Color,
}

impl Layer {
    fn digest(self) -> &'static str {
        match self {
            Self::Elevation => "9d27d4b8ea8e76977e2988bca667d7c8fa68b927355feffcddd6b4875a7fd08e",
            Self::Color => "282608580a290723655bfbe917e69ea2f93f4da068dfa96ff4a152b1c6ec36be",
        }
    }

    fn stride(self) -> usize {
        match self {
            Self::Elevation => 2,
            Self::Color => 3,
        }
    }
}

fn io(path: &Path, source: std::io::Error) -> IngestError {
    IngestError::Io {
        path: path.into(),
        source,
    }
}

fn invalid(path: &Path, reason: impl Into<String>) -> IngestError {
    IngestError::Raster {
        url: path.display().to_string(),
        reason: reason.into(),
    }
}

fn run_blocking(cmd: &mut Command) -> Result<(), IngestError> {
    let program = cmd.get_program().to_owned();
    let path = Path::new(&program);
    let result = cmd
        .env("PROJ_NETWORK", "OFF")
        .env("GDAL_PAM_ENABLED", "NO")
        .env("GDAL_DISABLE_READDIR_ON_OPEN", "TRUE")
        .output()
        .map_err(|e| io(path, e))?;
    if !result.status.success() {
        return Err(invalid(
            path,
            format!(
                "{}: {}",
                result.status,
                String::from_utf8_lossy(&result.stderr).trim()
            ),
        ));
    }
    Ok(())
}

fn warp_blocking(input: &Path, dir: &Path, layer: Layer, max: u8) -> Result<(), IngestError> {
    let file = input.canonicalize().map_err(|e| io(input, e))?;
    let mut hash = Sha256::new();
    let mut reader = BufReader::new(File::open(&file).map_err(|e| io(input, e))?);
    std::io::copy(&mut reader, &mut hash).map_err(|e| io(input, e))?;
    if format!("{:x}", hash.finalize()) != layer.digest() {
        return Err(invalid(
            input,
            format!("expected SHA-256 {}", layer.digest()),
        ));
    }
    let mut warp = Command::new("gdalwarp");
    let edge = "20037508.342789244";
    let west = format!("-{edge}");
    let size = (256u32 << max).to_string();
    warp.args([
        "-q",
        "-of",
        "ENVI",
        "-co",
        "INTERLEAVE=BIP",
        "-r",
        "bilinear",
        "-te",
        &west,
        &west,
        edge,
        edge,
        "-ts",
        &size,
        &size,
    ]);
    match layer {
        Layer::Elevation => {
            // A visual sea surface must not expose the seafloor. UInt16 floors
            // negative heights at zero. Reserve a distinct sentinel for missing data.
            warp.args([
                "-ot",
                "UInt16",
                "-t_srs",
                "EPSG:3857+5773",
                "-to",
                "ALLOW_BALLPARK=NO",
                "-vshift",
                "-dstnodata",
                "65535",
            ])
            .arg(file);
        }
        Layer::Color => {
            let vrt = dir.join("source.vrt");
            run_blocking(
                Command::new("gdal_translate")
                    .args([
                        "-q",
                        "-of",
                        "VRT",
                        "-a_srs",
                        "EPSG:4326",
                        "-a_ullr",
                        "-180",
                        "90",
                        "180",
                        "-90",
                    ])
                    .arg(file)
                    .arg(&vrt),
            )?;
            warp.args(["-t_srs", "EPSG:3857"]).arg(vrt);
        }
    }
    run_blocking(warp.arg(dir.join(format!("{max}.raw"))))
}

/// Encode in ascending zoom, row and column order. Pass an empty, private
/// scratch directory for one layer. Only source files of known identity are accepted.
///
/// # Errors
///
/// Fails on unknown inputs, missing GDAL or datum grids, incomplete coverage,
/// invalid elevation samples and image encoding errors.
pub fn pyramid_blocking(
    input: &Path,
    dir: &Path,
    layer: Layer,
    max: u8,
) -> Result<Vec<Vec<u8>>, IngestError> {
    if !(1..=6).contains(&max) {
        return Err(invalid(input, "base zoom must be 1 through 6"));
    }
    warp_blocking(input, dir, layer, max)?;
    let mut tiles = Vec::new();
    for z in 0..=max {
        let path = dir.join(format!("{z}.raw"));
        if z != max {
            let size = (256u32 << z).to_string();
            run_blocking(
                Command::new("gdal_translate")
                    .args([
                        "-q",
                        "-of",
                        "ENVI",
                        "-co",
                        "INTERLEAVE=BIP",
                        "-r",
                        "average",
                        "-outsize",
                        &size,
                        &size,
                    ])
                    .arg(dir.join(format!("{max}.raw")))
                    .arg(&path),
            )?;
        }
        tiles.extend(level_blocking(&path, layer, z)?);
    }
    Ok(tiles)
}

fn level_blocking(path: &Path, layer: Layer, z: u8) -> Result<Vec<Vec<u8>>, IngestError> {
    let n = 1usize << z;
    let file = File::open(path).map_err(|e| io(path, e))?;
    let expected = (n * 256).pow(2) * layer.stride();
    if file.metadata().map_err(|e| io(path, e))?.len() != expected as u64 {
        return Err(invalid(path, "incomplete raw world raster"));
    }
    strips_blocking(path, file, layer, n)
}

fn strips_blocking(
    path: &Path,
    mut file: impl Read,
    layer: Layer,
    n: usize,
) -> Result<Vec<Vec<u8>>, IngestError> {
    let stride = layer.stride();
    let row_bytes = 256 * n * stride;
    let mut row = vec![0u8; 256 * row_bytes];
    let mut tiles = Vec::with_capacity(n * n);
    for _ in 0..n {
        file.read_exact(&mut row).map_err(|e| io(path, e))?;
        let strip = (0..n)
            .into_par_iter()
            .map(|x| {
                let mut pixels = Vec::with_capacity(256 * 256 * 3);
                let start = 256 * x * stride;
                for line in row.chunks_exact(row_bytes) {
                    let part = line
                        .get(start..start + 256 * stride)
                        .ok_or_else(|| invalid(path, "short row"))?;
                    match layer {
                        Layer::Color => pixels.extend_from_slice(part),
                        Layer::Elevation => {
                            for &pair in part.as_chunks::<2>().0 {
                                let height = u16::from_ne_bytes(pair);
                                if height > 9500 {
                                    return Err(invalid(path, "missing or invalid EGM96 height"));
                                }
                                let [r, g] = (height + 32768).to_be_bytes();
                                pixels.extend_from_slice(&[r, g, 0]);
                            }
                        }
                    }
                }
                encode(layer, &pixels).map_err(|e| invalid(path, e.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        tiles.extend(strip);
    }
    Ok(tiles)
}

fn encode(layer: Layer, rgb: &[u8]) -> image::ImageResult<Vec<u8>> {
    let mut out = Vec::new();
    match layer {
        Layer::Elevation => {
            PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive)
                .write_image(rgb, 256, 256, ExtendedColorType::Rgb8)?
        }
        Layer::Color => JpegEncoder::new_with_quality(&mut out, 87).write_image(
            rgb,
            256,
            256,
            ExtendedColorType::Rgb8,
        )?,
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
