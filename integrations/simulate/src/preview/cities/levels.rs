//! Dense blocks often fit a narrow read pool at a finer zoom. Inspect the
//! existing root directory once, keeping large leaf hierarchies lazy.
use super::*;
use earth3d_core::ArtifactKind;
use pmtiles::{PmtError, PmtResult, TileCoord, TileId};

use std::{collections::BTreeMap, ops::Range};
type Sizes = [u64; 23];

pub(in crate::preview) struct FootprintLevels(Sizes);

impl FootprintLevels {
    // Single-region previews open on a worker before the view has a device.
    // As with release verification, finish all directory I/O before rendering.
    pub(in crate::preview) fn inspect_blocking(
        region: &Region,
    ) -> Result<Option<Self>, PreviewError> {
        let kind = ArtifactKind::Pmtiles;
        let budget = ReadBudget::for_tier(CockpitDeviceTier::Handheld);
        let (sizes, _) = inspect_blocking(&region.map, &budget, kind).map_err(|source| {
            PreviewError::Directory {
                region: region.map.verified().manifest().region_id.clone(),
                kind,
                source,
            }
        })?;
        Ok(sizes.map(|mut sizes| {
            for (z, n) in sizes.iter_mut().enumerate() {
                if !region.map.has_vector_layer(kind, "buildings", z as u8) {
                    *n = u64::MAX;
                }
            }
            Self(sizes)
        }))
    }
}

impl Region {
    pub(in crate::preview) fn otw_zoom(
        &self,
        dem: u8,
        tier: CockpitDeviceTier,
        budget: &ReadBudget,
    ) -> Result<Option<u8>, PreviewError> {
        let pinned = self.pinned_zoom(dem);
        if let (Some(target), Some(levels)) = (pinned, &self.otw_levels) {
            let limit = u64::from(budget.capacity_bytes()).min(transport::MAX_RANGE);
            // Allow two neighbouring tiles to share the pool during a turn.
            // A single indivisible tile may still use the entire allowance.
            return prefer_small(&levels.0, target, limit, limit / 2)
                .map(Some)
                .ok_or_else(|| PreviewError::RangeLimit {
                    region: self.map.verified().manifest().region_id.clone(),
                    limit,
                });
        }
        // Without a pinned source or a complete root directory, every level
        // must fit the transport. Preserve the conservative archive check.
        self.select_format(&NativeOptions {
            tier,
            preferred: BuildingFormat::Mvt,
            budget: budget.clone(),
        })?;
        Ok(pinned)
    }
}

#[derive(Default)]
pub(super) struct Levels {
    vector: Sizes,
    mesh: Sizes,
    payloads: BTreeMap<(String, bool), Range<u64>>,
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
            let (actual, payload) = inspect_blocking(&r.map, budget, kind).map_err(|source| {
                PreviewError::Directory {
                    region: r.map.verified().manifest().region_id.clone(),
                    kind,
                    source,
                }
            })?;
            self.payloads.insert(
                (r.release_id().to_owned(), kind == ArtifactKind::MeshPmtiles),
                payload,
            );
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
        self.pinned_level(format, target, budget, None)
    }

    pub(in crate::preview) fn pinned_level(
        &self,
        format: BuildingFormat,
        target: u8,
        budget: &ReadBudget,
        limit: Option<SceneryBudget>,
    ) -> Option<u8> {
        let sizes = match format {
            BuildingFormat::Mvt => &self.levels.vector,
            BuildingFormat::Mlt => &self.levels.mesh,
        };
        let cap = u64::from(budget.capacity_bytes()).min(transport::MAX_RANGE);
        match limit {
            None => choose(sizes, target, cap),
            Some(b) => prefer_small(
                sizes,
                target,
                cap,
                transport::pacing::allowance(b) / transport::pacing::expansion(format),
            ),
        }
    }

    pub(super) fn payload(
        &self,
        r: &Region,
        format: BuildingFormat,
    ) -> Result<Range<u64>, PreviewError> {
        self.levels
            .payloads
            .get(&(r.release_id().to_owned(), format == BuildingFormat::Mlt))
            .cloned()
            .ok_or(PreviewError::Levels)
    }
}

fn prefer_small(sizes: &Sizes, target: u8, cap: u64, desired: u64) -> Option<u8> {
    // Never relax the range cap. If no tile layout fits the estimated
    // expansion target, use the smallest eligible peak and pace its reads.
    let start = choose(sizes, target, cap)?;
    let smallest = sizes
        .iter()
        .skip(usize::from(start))
        .copied()
        .filter(|&n| n > 0)
        .min()?;
    choose(sizes, start, desired.max(smallest).min(cap))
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
) -> PmtResult<(Option<Sizes>, Range<u64>)> {
    let directory = transport::reader_blocking(map, budget, kind)?;
    let header = directory.get_header();
    let offset = header.data_offset();
    let payload = offset
        ..offset
            .checked_add(header.data_length())
            .ok_or(PmtError::InvalidEntry)?;
    if header.leaf_length() != 0 {
        return Ok((None, payload));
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
    Ok((Some(sizes), payload))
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
