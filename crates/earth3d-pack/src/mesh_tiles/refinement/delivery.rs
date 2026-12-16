//! Bit packing can hide repeated integer sequences from gzip. Compare the
//! complete parent payloads, including lamps, under the decoder's byte limit.
use super::*;
use crate::pmtiles_out::gzip_tile;
use mlt_core::{Decoder, Parser};

pub(super) fn compress(
    key @ (_, x, y): MeshTileKey,
    meshes: TileBuildings<'_>,
    lamps: Vec<u8>,
    cfg: &MeshTilesConfig,
    owners: Option<&mut ownership::Owners>,
    skyline: Option<MeshTileBudget>,
) -> Result<(Vec<u8>, usize), PackError> {
    if meshes.is_empty() {
        return Ok((gzip_tile(key, &lamps)?, lamps.len()));
    }
    let expected = owners.map(|table| {
        let counts = meshes
            .iter()
            .map(|(id, _, m)| (*id, m.triangles.len()))
            .collect();
        (table, counts)
    });
    let source = mesh_layer((x, y), meshes, cfg)?;
    let mut raw = source
        .encode(mesh_config())
        .map_err(|err| mlt_error((x, y), &err))?;
    let verified = expected
        .map(|(table, counts)| table.verify(key, counts, &raw, cfg))
        .transpose()?;
    let mesh_len = raw.len();
    raw.extend_from_slice(&lamps);
    let stored = gzip_tile(key, &raw)?;
    if let (Some(limit), Some(original)) = (skyline, verified)
        && let Ok(mut candidate) = source.encode(mesh_config().with_fastpfor(false))
        && let Some(max_mesh) = limit.raw_bytes.checked_sub(lamps.len())
        && candidate.len() <= max_mesh
        && raw.get(..mesh_len) != Some(candidate.as_slice())
        && decode_mesh(&candidate).as_ref() == Some(&original)
    {
        candidate.extend(lamps);
        let compressed = gzip_tile(key, &candidate)?;
        if compressed.len() < stored.len() {
            return Ok((compressed, candidate.len()));
        }
    }
    Ok((stored, raw.len()))
}

// The child mask depends on the original wire geometry. Keep its vertex
// and triangle order, per-face materials, window seeds and feature IDs exact.
fn decode_mesh(raw: &[u8]) -> Option<TileLayer> {
    let mut layers = Parser::default().parse_layers(raw).ok()?;
    let layer = layers.pop()?;
    if !layers.is_empty() {
        return None;
    }
    layer.into_tile(&mut Decoder::default()).ok()?
}

#[cfg(test)]
mod tests;
