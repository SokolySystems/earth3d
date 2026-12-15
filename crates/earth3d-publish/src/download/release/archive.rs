//! Enforce the local MapLibre archive profile before making a release visible.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use flate2::read::GzDecoder;

use super::{ArtifactKind, ArtifactRecord, PublishError, json, reject};

const MAX_DESCRIPTION: u64 = 1024 * 1024;

pub(super) fn check_blocking(dir: &Path, art: &ArtifactRecord) -> Result<(), PublishError> {
    let path = dir.join(&art.path);
    let mut file = File::open(&path).map_err(|source| PublishError::Io {
        path: path.clone(),
        source,
    })?;
    check_reader_blocking(&mut file, &path, art)
}

pub(super) fn check_reader_blocking(
    file: &mut File,
    path: &Path,
    art: &ArtifactRecord,
) -> Result<(), PublishError> {
    let io = |source| PublishError::Io {
        path: path.to_owned(),
        source,
    };
    let invalid = || reject(format!("unsupported PMTiles profile for {}", art.path));
    let (encoding, format) = match art.kind {
        ArtifactKind::Pmtiles => ([2, 2, 1], "pbf"),
        // PMTiles v3 lacks a dedicated MLT tile type. Check the metadata as well.
        ArtifactKind::MeshPmtiles => ([2, 2, 0], "mlt"),
        _ => return Err(invalid()),
    };
    let mut header = [0; 127];
    file.read_exact(&mut header).map_err(io)?;
    if !header.starts_with(b"PMTiles\x03") || header.get(97..100) != Some(&encoding) {
        return Err(invalid());
    }
    let field = |range: std::ops::Range<usize>| {
        let bytes = header.get(range).ok_or_else(invalid)?;
        Ok::<_, PublishError>(u64::from_le_bytes(bytes.try_into().map_err(|_| invalid())?))
    };
    let offset = field(24..32)?;
    let length = field(32..40)?;
    if offset < 127
        || length > MAX_DESCRIPTION
        || offset
            .checked_add(length)
            .is_none_or(|end| end > art.size_bytes)
    {
        return Err(invalid());
    }
    file.seek(SeekFrom::Start(offset)).map_err(io)?;
    let mut decoded = Vec::new();
    GzDecoder::new(file.take(length))
        .take(MAX_DESCRIPTION + 1)
        .read_to_end(&mut decoded)
        .map_err(io)?;
    if decoded.len() as u64 > MAX_DESCRIPTION {
        return Err(invalid());
    }
    let metadata: serde_json::Value = json(&decoded)?;
    if metadata.get("format").and_then(serde_json::Value::as_str) != Some(format) {
        return Err(invalid());
    }
    Ok(())
}
