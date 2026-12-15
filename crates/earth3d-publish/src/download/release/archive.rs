//! Enforce the local MapLibre archive profile before making a release visible.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use earth3d_core::vector_layer::TileLevelStats;
use flate2::read::GzDecoder;
use serde::Deserialize;

use super::{ArtifactKind, ArtifactRecord, PublishError, json, reject};

const MAX_DESCRIPTION: u64 = 1024 * 1024;

/// Selection hints read from a verified PMTiles file. Always enforce the
/// transport limit independently of the publisher's declared tile size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArchiveProfile {
    /// Coarsest source zoom.
    pub min_zoom: u8,
    /// Finest source zoom.
    pub max_zoom: u8,
    /// Largest compressed tile payload, if declared.
    pub max_tile_bytes: Option<u64>,
    /// MLT layer tag, absent on vector tiles or unversioned meshes.
    pub mlt_layer_tag: Option<u64>,
}

pub(super) struct Description {
    pub profile: ArchiveProfile,
    pub skyline: bool,
    pub tile_levels: Option<Vec<TileLevelStats>>,
    pub payload: std::ops::Range<u64>,
    pub layers: Vec<Layer>,
}

#[derive(serde::Deserialize)]
pub(super) struct Layer {
    pub id: String,
    pub minzoom: u8,
    pub maxzoom: u8,
}

pub(super) fn check_blocking(dir: &Path, art: &ArtifactRecord) -> Result<(), PublishError> {
    let path = dir.join(&art.path);
    let mut file = File::open(&path).map_err(|source| PublishError::Io {
        path: path.clone(),
        source,
    })?;
    check_reader_blocking(&mut file, &path, art).map(|_| ())
}

pub(super) fn check_reader_blocking(
    file: &mut File,
    path: &Path,
    art: &ArtifactRecord,
) -> Result<Option<Description>, PublishError> {
    if art.kind == ArtifactKind::Landmark {
        super::landmarks::check_blocking(file, path, art)?;
        return Ok(None);
    }
    check_pmtiles_blocking(file, path, art).map(Some)
}

fn check_pmtiles_blocking(
    file: &mut File,
    path: &Path,
    art: &ArtifactRecord,
) -> Result<Description, PublishError> {
    let io = |source| PublishError::Io {
        path: path.to_owned(),
        source,
    };
    let invalid = || reject(format!("unsupported PMTiles profile for {}", art.path));
    let (encoding, format) = match art.kind {
        ArtifactKind::Pmtiles => ([2, 2, 1], "pbf"),
        // PMTiles v3 lacks a dedicated MLT tile type. Check the metadata as well.
        ArtifactKind::MeshPmtiles => ([2, 2, 0], "mlt"),
        ArtifactKind::TerrainPmtiles | ArtifactKind::CoverPmtiles | ArtifactKind::IgbpPmtiles => {
            ([2, 1, 2], "png")
        }
        ArtifactKind::ImageryPmtiles => ([2, 1, 3], "jpg"),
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
    let section = |start: u64, length: u64| {
        let end = start.checked_add(length).ok_or_else(invalid)?;
        if start < 127 || end > art.size_bytes {
            return Err(invalid());
        }
        Ok(start..end)
    };
    let payload = section(field(56..64)?, field(64..72)?)?;
    let description = section(field(24..32)?, field(32..40)?)?;
    let length = description.end - description.start;
    if length > MAX_DESCRIPTION {
        return Err(invalid());
    }
    file.seek(SeekFrom::Start(description.start)).map_err(io)?;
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
    validated_description(art.kind, &header, &metadata, payload).ok_or_else(invalid)
}

fn validated_description(
    kind: ArtifactKind,
    header: &[u8],
    metadata: &serde_json::Value,
    payload: std::ops::Range<u64>,
) -> Option<Description> {
    let hints = metadata.get("earth3d");
    let declared = |name: &str| hints?.get(name)?.as_u64();
    let profile = ArchiveProfile {
        min_zoom: *header.get(100)?,
        max_zoom: *header.get(101)?,
        max_tile_bytes: declared("max_tile_bytes"),
        mlt_layer_tag: declared("mlt_layer_tag"),
    };
    if !matches_raster(kind, hints, profile) {
        return None;
    }
    let (skyline, layers) = validated_layers(metadata, kind, profile)?;
    let tile_levels = match hints.and_then(|h| h.get("tile_levels")) {
        Some(raw) if matches!(kind, ArtifactKind::Pmtiles | ArtifactKind::MeshPmtiles) => {
            Some(validated_levels(raw, profile, skyline)?)
        }
        _ => None,
    };
    Some(Description {
        tile_levels,
        skyline,
        profile,
        layers,
        payload,
    })
}

fn validated_levels(
    raw: &serde_json::Value,
    profile: ArchiveProfile,
    skyline: bool,
) -> Option<Vec<TileLevelStats>> {
    let rows = raw.as_array()?;
    if rows.is_empty() || rows.len() > 32 || (skyline && rows.len() != 2) {
        return None;
    }
    let mut levels = Vec::with_capacity(rows.len());
    let mut previous = None;
    let mut peak = 0;
    for row in rows {
        let level = TileLevelStats::deserialize(row).ok()?;
        let side = 1_u32.checked_shl(level.zoom.into())?;
        if !(profile.min_zoom..=profile.max_zoom).contains(&level.zoom)
            || previous.is_some_and(|z| z >= level.zoom)
            || level.min_x > level.max_x
            || level.min_y > level.max_y
            || level.max_x >= side
            || level.max_y >= side
            || level.max_tile_bytes == 0
            || level.max_tile_bytes > u64::from(u32::MAX)
        {
            return None;
        }
        previous = Some(level.zoom);
        peak = peak.max(level.max_tile_bytes);
        levels.push(level);
    }
    (profile.max_tile_bytes == Some(peak)).then_some(levels)
}

fn validated_layers(
    metadata: &serde_json::Value,
    kind: ArtifactKind,
    profile: ArchiveProfile,
) -> Option<(bool, Vec<Layer>)> {
    let encoding = metadata
        .get("earth3d")
        .and_then(|v| v.get("encoding"))
        .and_then(serde_json::Value::as_str);
    // Only the midpoint profile can mix zooms. First-corner packs still
    // require strict validation and can render at one complete level.
    let skyline = encoding == Some(earth3d_core::vector_layer::SKYLINE_ENCODING);
    let paired = skyline || encoding == Some("mlt-skyline-v1");
    let layers = vector_layers(metadata, paired)?;
    if paired && !valid_skyline(kind, profile, &layers) {
        return None;
    }
    Some((skyline, layers))
}

fn vector_layers(metadata: &serde_json::Value, strict: bool) -> Option<Vec<Layer>> {
    let Some(raw) = metadata.get("vector_layers") else {
        return Some(Vec::new());
    };
    if strict {
        raw.as_array()?
            .iter()
            .map(|v| Layer::deserialize(v).ok())
            .collect()
    } else {
        Some(
            raw.as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| Layer::deserialize(v).ok())
                .collect(),
        )
    }
}

fn valid_skyline(kind: ArtifactKind, profile: ArchiveProfile, layers: &[Layer]) -> bool {
    use earth3d_core::vector_layer::{DETAIL_ZOOM, SKYLINE_ZOOM};
    kind == ArtifactKind::MeshPmtiles
        && profile.min_zoom == SKYLINE_ZOOM
        && profile.max_zoom == DETAIL_ZOOM
        && profile.mlt_layer_tag == Some(2)
        && profile.max_tile_bytes.is_some_and(|n| {
            (1..=earth3d_core::vector_layer::SKYLINE_MAX_BYTES as u64).contains(&n)
        })
        && layers
            .iter()
            .filter(|l| l.id == "street_lights")
            .all(|l| l.minzoom == SKYLINE_ZOOM && l.maxzoom == DETAIL_ZOOM)
}

// Terrain and surface masks share the PMTiles PNG type but have incompatible samples.
fn matches_raster(
    kind: ArtifactKind,
    hints: Option<&serde_json::Value>,
    profile: ArchiveProfile,
) -> bool {
    let encoding = hints
        .and_then(|v| v.get("encoding"))
        .and_then(serde_json::Value::as_str);
    match kind {
        ArtifactKind::TerrainPmtiles => encoding == Some("terrarium"),
        ArtifactKind::CoverPmtiles => {
            encoding == Some(earth3d_core::ground::COVER_ENCODING)
                && profile.min_zoom == earth3d_core::ground::COVER_ZOOM
                && profile.max_zoom == profile.min_zoom
        }
        ArtifactKind::IgbpPmtiles => {
            encoding == Some(earth3d_core::ground::igbp::ENCODING)
                && profile.min_zoom == earth3d_core::ground::igbp::ZOOM
                && profile.max_zoom == profile.min_zoom
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests;
