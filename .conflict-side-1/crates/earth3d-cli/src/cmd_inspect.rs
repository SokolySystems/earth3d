//! Artifact inspection and cryptographic/format validation subcommand.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use earth3d_core::TilesetJson;
use earth3d_pack::MlGroundTruthRow;
use earth3d_publish::verify_dist_manifest;
use flate2::read::GzDecoder;
use zip::ZipArchive;

use crate::error::CliError;

/// Inspects PMTiles, `.3tz`, `manifest.json`, and/or ML ground truth JSONL.
pub fn run_inspect(
    pmtiles_path: Option<&Path>,
    tz_path: Option<&Path>,
    manifest_path: Option<&Path>,
    ml_path: Option<&Path>,
) -> Result<(), CliError> {
    if pmtiles_path.is_none() && tz_path.is_none() && manifest_path.is_none() && ml_path.is_none() {
        return Err(CliError::Arg(
            "provide at least one of --pmtiles, --tz, --manifest, or --ml".to_string(),
        ));
    }
    if let Some(p) = pmtiles_path {
        inspect_pmtiles(p)?;
    }
    if let Some(p) = tz_path {
        inspect_3tz(p)?;
    }
    if let Some(p) = manifest_path {
        inspect_manifest(p)?;
    }
    if let Some(p) = ml_path {
        inspect_ml(p)?;
    }
    Ok(())
}

fn inspect_pmtiles(path: &Path) -> Result<(), CliError> {
    let mut file = File::open(path).map_err(|source| CliError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hdr = [0_u8; 127];
    file.read_exact(&mut hdr).map_err(|source| CliError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if hdr.get(..7) != Some(b"PMTiles".as_slice()) || hdr.get(7).copied() != Some(3) {
        return Err(CliError::Inspect(format!(
            "not a PMTiles v3 file: {}",
            path.display()
        )));
    }
    let meta_off = read_u64_le(&hdr, 24)?;
    let meta_len = read_u64_le(&hdr, 32)?;
    let n_addressed = read_u64_le(&hdr, 72)?;
    let tile_type = hdr.get(99).copied().unwrap_or(0);
    let min_zoom = hdr.get(100).copied().unwrap_or(0);
    let max_zoom = hdr.get(101).copied().unwrap_or(0);
    let min_lon = f64::from(read_i32_le(&hdr, 102)?) * 1e-7;
    let min_lat = f64::from(read_i32_le(&hdr, 106)?) * 1e-7;
    let max_lon = f64::from(read_i32_le(&hdr, 110)?) * 1e-7;
    let max_lat = f64::from(read_i32_le(&hdr, 114)?) * 1e-7;

    let mut meta = String::new();
    if meta_len > 0 && meta_len <= 4 * 1024 * 1024 {
        file.seek(SeekFrom::Start(meta_off))
            .map_err(|source| CliError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        let mut compressed = vec![0_u8; meta_len as usize];
        file.read_exact(&mut compressed)
            .map_err(|source| CliError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        let mut gz = GzDecoder::new(&compressed[..]);
        drop(gz.read_to_string(&mut meta));
        if meta.is_empty() {
            meta = String::from_utf8_lossy(&compressed).to_string();
        }
    }
    println!(
        "PMTiles v3: {} | tiles={n_addressed} zoom={min_zoom}..={max_zoom} bounds=[{min_lon:.4},{min_lat:.4},{max_lon:.4},{max_lat:.4}] tile_type={tile_type}",
        path.display(),
    );
    if !meta.is_empty() {
        println!("  metadata: {meta}");
    }
    Ok(())
}

fn read_u64_le(buf: &[u8], off: usize) -> Result<u64, CliError> {
    let slice = buf
        .get(off..off.wrapping_add(8))
        .ok_or_else(|| CliError::Inspect("PMTiles header truncated".to_string()))?;
    let arr: [u8; 8] = slice
        .try_into()
        .map_err(|_| CliError::Inspect("PMTiles header u64 error".to_string()))?;
    Ok(u64::from_le_bytes(arr))
}

fn read_i32_le(buf: &[u8], off: usize) -> Result<i32, CliError> {
    let slice = buf
        .get(off..off.wrapping_add(4))
        .ok_or_else(|| CliError::Inspect("PMTiles header truncated".to_string()))?;
    let arr: [u8; 4] = slice
        .try_into()
        .map_err(|_| CliError::Inspect("PMTiles header i32 error".to_string()))?;
    Ok(i32::from_le_bytes(arr))
}

fn inspect_3tz(path: &Path) -> Result<(), CliError> {
    let file = File::open(path).map_err(|source| CliError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut archive = ZipArchive::new(file)
        .map_err(|err| CliError::Inspect(format!("ZIP open failed: {err}")))?;
    let index_len = {
        let idx = archive
            .by_name("@3dtilesIndex1@")
            .map_err(|err| CliError::Inspect(format!("missing @3dtilesIndex1@: {err}")))?;
        idx.size()
    };
    let mut tileset_bytes = Vec::new();
    archive
        .by_name("tileset.json")
        .map_err(|err| CliError::Inspect(format!("missing tileset.json: {err}")))?
        .read_to_end(&mut tileset_bytes)
        .map_err(|source| CliError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    let tileset: TilesetJson =
        serde_json::from_slice(&tileset_bytes).map_err(|err| CliError::Inspect(err.to_string()))?;

    let mut glb_count = 0_usize;
    let mut total_verts = 0_usize;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|err| CliError::Inspect(err.to_string()))?;
        if entry.name().ends_with(".glb") {
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf).map_err(|source| CliError::Io {
                path: path.to_path_buf(),
                source,
            })?;
            let gltf = gltf::Gltf::from_slice_without_validation(&buf)
                .map_err(|err| CliError::Inspect(format!("invalid GLB {}: {err}", entry.name())))?;
            if !gltf.extensions_used().any(|e| e == "KHR_mesh_quantization") {
                return Err(CliError::Inspect(format!(
                    "GLB {} missing KHR_mesh_quantization",
                    entry.name()
                )));
            }
            for acc in gltf.accessors() {
                if acc.data_type() == gltf::accessor::DataType::I16 {
                    total_verts = total_verts.saturating_add(acc.count());
                }
            }
            glb_count = glb_count.wrapping_add(1);
        }
    }
    println!(
        "3TZ: {} | version={} index_entries={} glbs={} total_quantized_verts={} root_err={:.1}m",
        path.display(),
        tileset.asset.version,
        index_len / 24,
        glb_count,
        total_verts,
        tileset.geometric_error
    );
    Ok(())
}

fn inspect_manifest(path: &Path) -> Result<(), CliError> {
    let dist_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let manifest = verify_dist_manifest(dist_dir)?;
    println!(
        "Manifest OK: region={} schema=v{} buildings={} parts={} airport_clipped={} max_height={:.1}m",
        manifest.region_id,
        manifest.schema_version,
        manifest.stats.building_count,
        manifest.stats.building_part_count,
        manifest.stats.airport_clipped_count,
        manifest.stats.max_height_m
    );
    for art in &manifest.artifacts {
        println!(
            "  artifact {:?}: {} ({} bytes, sha256={})",
            art.kind, art.path, art.size_bytes, art.sha256_hex
        );
    }
    Ok(())
}

fn inspect_ml(path: &Path) -> Result<(), CliError> {
    let file = File::open(path).map_err(|source| CliError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let reader = BufReader::new(file);
    let mut count = 0_usize;
    let mut nonzero_elev = 0_usize;
    let mut roof_colors = std::collections::HashSet::new();
    let mut tier_counts: BTreeMap<u8, usize> = BTreeMap::new();
    let mut top: Vec<(f32, String, u8)> = Vec::new();

    for line_res in reader.lines() {
        let line = line_res.map_err(|source| CliError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if line.trim().is_empty() {
            continue;
        }
        let row: MlGroundTruthRow =
            serde_json::from_str(&line).map_err(|err| CliError::Inspect(err.to_string()))?;
        count = count.wrapping_add(1);
        if row.ground_elev_m.abs() > 0.01 {
            nonzero_elev = nonzero_elev.wrapping_add(1);
        }
        roof_colors.insert(row.roof_rgb);
        let tc = tier_counts.entry(row.tier).or_insert(0);
        *tc = tc.saturating_add(1);
        top.push((row.height_m, row.building_id, row.tier));
    }
    top.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!(
        "ML Ground Truth: {} | rows={count} nonzero_elev={nonzero_elev} distinct_roof_rgb={} tiers={tier_counts:?}",
        path.display(),
        roof_colors.len()
    );
    for (h, id, tier) in top.iter().take(5) {
        println!("  tallest: {h:.1}m (tier={tier}, id={id})");
    }
    Ok(())
}
