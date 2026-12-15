//! Compile global surface polygons into a compact, random-access mask.
//! Project once and keep only scanline crossings. A dense global intermediate
//! would require 64 GiB even before building imagery or relief.
use super::*;
use earth3d_core::ground::{COVER_ZOOM, Cover};
use serde::Deserialize;
#[cfg(test)]
mod tests;

const EDGE: usize = 256 << COVER_ZOOM;
const GRID: usize = 2 * EDGE;
const SOURCES: [(Cover, &str, &str); 3] = [
    (
        Cover::Land,
        "land",
        "e547d749445eaa0964aba76738090ec88f5e63c4585122170f98c67a7ea922dc",
    ),
    (
        Cover::Glacier,
        "glaciated_areas",
        "de6ff396ab7eee8cbe2146030cc29278ef67c468e5675c748b1372e241ecbbff",
    ),
    (
        Cover::Lake,
        "lakes",
        "0803a06f9c3cb4671d89b68c48b142aad9366ba40f665245e12a913fbc61722a",
    ),
];

#[derive(Deserialize)]
struct Shapes {
    features: Vec<Feature>,
}
#[derive(Deserialize)]
struct Feature {
    geometry: Polygon,
}
#[derive(Deserialize)]
struct Polygon {
    coordinates: Vec<Vec<[f64; 2]>>,
}

fn shapes_blocking(dir: &Path, name: &str, digest: &str) -> Result<Shapes, IngestError> {
    let source = dir.join(format!("ne_10m_{name}.zip"));
    let path = source.canonicalize().map_err(|e| io(&source, e))?;
    let mut hash = Sha256::new();
    let mut reader = BufReader::new(File::open(&path).map_err(|e| io(&path, e))?);
    std::io::copy(&mut reader, &mut hash).map_err(|e| io(&path, e))?;
    if format!("{:x}", hash.finalize()) != digest {
        return Err(invalid(&path, format!("expected SHA-256 {digest}")));
    }
    let mut archive = std::ffi::OsString::from("/vsizip/");
    archive.push(&path);
    let output = Command::new("ogr2ogr")
        .env("PROJ_NETWORK", "OFF")
        .args(["-f", "GeoJSON", "-explodecollections", "/vsistdout/"])
        .arg(archive)
        .output()
        .map_err(|e| io(Path::new("ogr2ogr"), e))?;
    if !output.status.success() {
        return Err(invalid(&path, String::from_utf8_lossy(&output.stderr)));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| invalid(&path, e.to_string()))
}

// Half-open edges at pixel centres ensure shared vertices are counted once.
// All rings of a polygon share an ID so even-odd pairing cuts out its holes.
fn edge(rows: &mut [Vec<(usize, u32)>], id: usize, a: (f64, f64), b: (f64, f64)) {
    let ((x, y), (u, v)) = if a.1 <= b.1 { (a, b) } else { (b, a) };
    let centre = |n: f64| (n - 0.5).ceil().clamp(0., rows.len() as f64) as usize;
    let start = centre(y);
    let end = centre(v);
    if start == end {
        return;
    }
    let slope = (u - x) / (v - y);
    let width = rows.len() as f64;
    for (j, line) in rows.iter_mut().skip(start).take(end - start).enumerate() {
        let at = x + ((start + j) as f64 + 0.5 - y) * slope;
        line.push((id, (at - 0.5).ceil().clamp(0., width) as u32));
    }
}

fn paint(line: &mut [(usize, u32)], classes: &[Cover], pixels: &mut [u8]) -> Option<()> {
    line.sort_unstable();
    let (pairs, rest) = line.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    for &[(id, x), (other, y)] in pairs {
        if id != other {
            return None;
        }
        let class = *classes.get(id)?;
        let span = pixels.get_mut(x as usize..y as usize)?;
        if class == Cover::Land {
            span.fill(class as u8);
        } else {
            // Simplifications differ between datasets. Preserve the marine
            // boundary even where an ice sheet extends beyond the land polygon.
            for p in span.iter_mut().filter(|p| **p != Cover::Ocean as u8) {
                *p = class as u8;
            }
        }
    }
    Some(())
}

fn encode_mask(pixels: &[u8]) -> image::ImageResult<Vec<u8>> {
    let mut bytes = Vec::new();
    PngEncoder::new_with_quality(&mut bytes, CompressionType::Default, FilterType::NoFilter)
        .write_image(pixels, 256, 256, ExtendedColorType::L8)?;
    Ok(bytes)
}

fn pack(north: &[u8], south: &[u8], line: &mut [u8]) {
    // Preserve the four classes for consumers that need the unfiltered mask.
    let pairs = north
        .as_chunks::<2>()
        .0
        .iter()
        .zip(south.as_chunks::<2>().0);
    for ((&[nw, ne], &[sw, se]), value) in pairs.zip(line) {
        *value = nw | (ne << 2) | (sw << 4) | (se << 6);
    }
}

fn strip(
    rows: &mut [Vec<(usize, u32)>],
    classes: &[Cover],
    flat: &[Vec<u8>],
    dir: &Path,
) -> Result<Vec<Vec<u8>>, IngestError> {
    let mut pixels = vec![Cover::Ocean as u8; EDGE * 256];
    let mut north = vec![0u8; GRID];
    let mut south = vec![0u8; GRID];
    for ([a, b], line) in rows
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(pixels.as_chunks_mut::<EDGE>().0)
    {
        for (crossings, span) in [(a, &mut north), (b, &mut south)] {
            span.fill(Cover::Ocean as u8);
            paint(crossings, classes, span)
                .ok_or_else(|| invalid(dir, "unpaired polygon crossing"))?;
        }
        pack(&north, &south, line);
    }
    (0..EDGE / 256)
        .map(|x| {
            let mut tile = Vec::with_capacity(256 * 256);
            for line in pixels.as_chunks::<EDGE>().0 {
                tile.extend_from_slice(
                    line.get(x * 256..x * 256 + 256)
                        .ok_or_else(|| invalid(dir, "short mask row"))?,
                );
            }
            if let Some(&value) = tile.first()
                && value == (value & 3) * 85
                && tile.iter().all(|&p| p == value)
                && let Some(bytes) = flat.get(usize::from(value & 3))
            {
                return Ok(bytes.clone());
            }
            encode_mask(&tile).map_err(|e| invalid(dir, e.to_string()))
        })
        .collect()
}

/// Read the Natural Earth 1:10m land, glaciated areas and lakes ZIP archives.
/// Produces one complete level in row order, including uniform ocean tiles.
///
/// # Errors
/// Rejects unknown files, failed GDAL conversion and incomplete polygon rings.
pub fn masks_blocking(dir: &Path) -> Result<Vec<Vec<u8>>, IngestError> {
    let mut rows = vec![Vec::new(); GRID];
    let mut classes = Vec::new();
    let project =
        |[x, y]: [f64; 2]| earth3d_core::lon_lat_to_tile_local(x, y, 0, 0, 0, GRID as f64);
    for (class, name, digest) in SOURCES {
        for feature in shapes_blocking(dir, name, digest)?.features {
            let id = classes.len();
            classes.push(class);
            for ring in feature.geometry.coordinates {
                if ring.len() < 4 || ring.first() != ring.last() {
                    return Err(invalid(dir, "open surface polygon"));
                }
                for &[a, b] in ring.array_windows() {
                    edge(&mut rows, id, project(a), project(b));
                }
            }
        }
    }
    let flat = (0..=Cover::Glacier as u8)
        .map(|v| encode_mask(&vec![v * 85; 256 * 256]))
        .collect::<image::ImageResult<Vec<_>>>()
        .map_err(|e| invalid(dir, e.to_string()))?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(rayon::current_num_threads().min(4))
        .build()
        .map_err(|e| invalid(dir, e.to_string()))?;
    let strips = pool.install(|| {
        rows.par_chunks_mut(512)
            .map(|lines| strip(lines, &classes, &flat, dir))
            .collect::<Result<Vec<_>, _>>()
    })?;
    Ok(strips.into_iter().flatten().collect())
}
