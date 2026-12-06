//! `.3tz` ZIP archive and sorted `@3dtilesIndex1@` index writer.

use std::fs;
use std::io::Write;
use std::path::Path;

use md5::{Digest, Md5};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::PackError;

pub(super) fn write_3tz_archive(
    tileset_bytes: &[u8],
    glbs: &[(String, Vec<u8>)],
    tz_path: &Path,
) -> Result<(), PackError> {
    if let Some(parent) = tz_path.parent() {
        fs::create_dir_all(parent).map_err(|source| PackError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let mut entries: Vec<(&str, &[u8])> = Vec::with_capacity(1 + glbs.len());
    entries.push(("tileset.json", tileset_bytes));
    for (rel, bytes) in glbs {
        entries.push((rel.as_str(), bytes.as_slice()));
    }

    let dummy_index = vec![0_u8; entries.len().saturating_mul(24)];
    let pass1_bytes = write_zip_bytes(&dummy_index, &entries, tz_path)?;
    let index_bytes = compute_3tz_index(&pass1_bytes, &entries, tz_path)?;
    let final_bytes = write_zip_bytes(&index_bytes, &entries, tz_path)?;

    let part_path = tz_path.with_extension("3tz.part");
    fs::write(&part_path, &final_bytes).map_err(|source| PackError::Io {
        path: part_path.clone(),
        source,
    })?;
    fs::rename(&part_path, tz_path).map_err(|source| PackError::Io {
        path: tz_path.to_path_buf(),
        source,
    })?;
    Ok(())
}

fn write_zip_bytes(
    index_bytes: &[u8],
    entries: &[(&str, &[u8])],
    tz_path: &Path,
) -> Result<Vec<u8>, PackError> {
    let cursor = std::io::Cursor::new(Vec::new());
    let mut zw = ZipWriter::new(cursor);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    zw.start_file("@3dtilesIndex1@", opts)
        .map_err(|err| PackError::Zip {
            path: tz_path.to_path_buf(),
            reason: err.to_string(),
        })?;
    zw.write_all(index_bytes).map_err(|source| PackError::Io {
        path: tz_path.to_path_buf(),
        source,
    })?;

    for &(name, data) in entries {
        zw.start_file(name, opts).map_err(|err| PackError::Zip {
            path: tz_path.to_path_buf(),
            reason: err.to_string(),
        })?;
        zw.write_all(data).map_err(|source| PackError::Io {
            path: tz_path.to_path_buf(),
            source,
        })?;
    }
    let finished = zw.finish().map_err(|err| PackError::Zip {
        path: tz_path.to_path_buf(),
        reason: err.to_string(),
    })?;
    Ok(finished.into_inner())
}

fn compute_3tz_index(
    zip_bytes: &[u8],
    entries: &[(&str, &[u8])],
    tz_path: &Path,
) -> Result<Vec<u8>, PackError> {
    let mut archive =
        ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|err| PackError::Zip {
            path: tz_path.to_path_buf(),
            reason: err.to_string(),
        })?;
    let mut rows: Vec<([u8; 16], u64)> = Vec::with_capacity(entries.len());
    for (idx, &(name, _)) in entries.iter().enumerate() {
        let zf = archive
            .by_index(idx.wrapping_add(1))
            .map_err(|err| PackError::Zip {
                path: tz_path.to_path_buf(),
                reason: err.to_string(),
            })?;
        let offset = zf.header_start();
        let hash: [u8; 16] = Md5::digest(name.as_bytes()).into();
        rows.push((hash, offset));
    }
    rows.sort_by_key(|a| a.0);

    let mut table = Vec::with_capacity(rows.len().saturating_mul(24));
    for (hash, offset) in rows {
        table.extend_from_slice(&hash);
        table.extend_from_slice(&offset.to_le_bytes());
    }
    Ok(table)
}
