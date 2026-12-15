//! Dense blocks often fit a narrow read pool at a finer zoom. Inspect the
//! existing root directory once, keeping large leaf hierarchies lazy.
use super::*;
use earth3d_core::ArtifactKind;
use pmtiles::{PmtError, PmtResult, TileCoord, TileId};

type Sizes = [u64; 23];

#[derive(Default)]
pub(super) struct Levels {
    vector: Sizes,
    mesh: Sizes,
}

impl Levels {
    pub(super) fn include_blocking(
        &mut self,
        r: &Region,
        budget: &ReadBudget,
    ) -> Result<(), PreviewError> {
        for (kind, sizes) in [
            (ArtifactKind::Pmtiles, &mut self.vector),
            (ArtifactKind::MeshPmtiles, &mut self.mesh),
        ] {
            let Some(profile) = r.map.profile(kind) else {
                continue;
            };
            let actual = inspect_blocking(&r.map, budget, kind).map_err(|source| {
                PreviewError::Directory {
                    region: r.map.verified().manifest().region_id.clone(),
                    kind,
                    source,
                }
            })?;
            for (z, peak) in sizes.iter_mut().enumerate() {
                let supported = match kind {
                    ArtifactKind::Pmtiles => r.map.has_vector_layer(kind, "buildings", z as u8),
                    _ => (profile.min_zoom..=profile.max_zoom).contains(&(z as u8)),
                };
                let size = actual
                    .as_ref()
                    .and_then(|a| a.get(z).copied())
                    .or(profile.max_tile_bytes);
                let required = size.filter(|&n| supported && n > 0).unwrap_or(u64::MAX);
                *peak = (*peak).max(required);
            }
        }
        Ok(())
    }
}

impl RouteCities {
    pub(in crate::preview) fn level(
        &self,
        format: BuildingFormat,
        target: u8,
        budget: &ReadBudget,
    ) -> Option<u8> {
        let sizes = match format {
            BuildingFormat::Mvt => &self.levels.vector,
            BuildingFormat::Mlt => &self.levels.mesh,
        };
        choose(
            sizes,
            target,
            u64::from(budget.capacity_bytes()).min(transport::MAX_RANGE),
        )
    }
}

fn choose(sizes: &Sizes, target: u8, limit: u64) -> Option<u8> {
    // Preserve the unfiltered skyline. Do not retreat to a zoom that
    // omits low buildings and lamps to satisfy a smaller range allowance.
    let top = sizes.iter().rposition(|&n| n != u64::MAX && n > 0)?;
    let start = usize::from(target).min(top);
    sizes
        .iter()
        .enumerate()
        .skip(start)
        .find(|&(_, n)| (1..=limit).contains(n))
        .map(|(z, _)| z as u8)
}

fn inspect_blocking(
    map: &OpenMap,
    budget: &ReadBudget,
    kind: ArtifactKind,
) -> PmtResult<Option<Sizes>> {
    let directory = transport::reader_blocking(map, budget, kind)?;
    if directory.get_header().leaf_length() != 0 {
        return Ok(None);
    }
    let mut sizes = Sizes::default();
    for entry in directory.entries() {
        let entry = entry?;
        record(
            &mut sizes,
            entry.tile_id(),
            entry.run_length(),
            entry.length(),
        )?;
    }
    Ok(Some(sizes))
}

fn record(sizes: &mut Sizes, start: u64, run: u32, length: u32) -> PmtResult<()> {
    let end = start
        .checked_add(u64::from(run.checked_sub(1).ok_or(PmtError::InvalidEntry)?))
        .ok_or(PmtError::InvalidEntry)?;
    let zoom = |id| TileId::new(id).map(|t| usize::from(TileCoord::from(t).z()));
    let range = zoom(start)?..=zoom(end)?;
    for max in sizes.get_mut(range).ok_or(PmtError::InvalidEntry)? {
        *max = (*max).max(u64::from(length));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
