//! Dense blocks often fit a narrow read pool at a finer zoom. Inspect the
//! signed level summaries or a flat root directory. Keep leaf lookups lazy.
use super::*;
use earth3d_core::ArtifactKind;
use pmtiles::{PmtError, PmtResult, TileCoord, TileId};

type Sizes = [u64; 23];

impl Region {
    /// Allow upload pacing to favor smaller mesh tiles even when MapLibre
    /// stops drawing distant blocks in pitched views. Off by default.
    /// Set before mounting. The global read limit always takes precedence.
    pub fn set_near_mesh_detail(&mut self, enabled: bool) {
        if let Some(levels) = &mut self.levels {
            levels.near_mesh_detail = enabled;
        }
    }

    // A legacy vector archive can lack level information even when its
    // companion mesh has signed edge owners. Inspect them independently.
    pub(in crate::preview) fn inspect_levels_blocking(&mut self) -> Result<(), PreviewError> {
        let budget = ReadBudget::for_tier(CockpitDeviceTier::Handheld);
        let mut levels = Box::<Levels>::default();
        let vector =
            include_archive_blocking(&mut levels.vector, self, &budget, ArtifactKind::Pmtiles)?;
        // Optional mesh directory failures must not block a valid footprint view.
        if self.mesh.is_some()
            && include_archive_blocking(&mut levels.mesh, self, &budget, ArtifactKind::MeshPmtiles)
                .is_err()
        {
            self.mesh = None;
        }
        self.levels = vector.then_some(levels);
        Ok(())
    }

    pub(in crate::preview) fn regional_zoom(
        &self,
        format: BuildingFormat,
        target: u8,
        budget: &ReadBudget,
        limit: Option<SceneryBudget>,
    ) -> u8 {
        let (Some(levels), Some(limit)) = (&self.levels, limit) else {
            return target;
        };
        let kind = match format {
            BuildingFormat::Mvt => ArtifactKind::Pmtiles,
            BuildingFormat::Mlt => ArtifactKind::MeshPmtiles,
        };
        let lights = |z| self.map.has_vector_layer(kind, "street_lights", z);
        levels
            .select(format, target, budget, Some(limit))
            .filter(|&z| z >= target && (!lights(target) || lights(z)))
            .unwrap_or(target)
    }

    pub(in crate::preview) fn otw_zoom(
        &self,
        dem: u8,
        tier: CockpitDeviceTier,
        budget: &ReadBudget,
    ) -> Result<Option<u8>, PreviewError> {
        let pinned = self.pinned_zoom(dem);
        if let (Some(target), Some(levels)) = (pinned, &self.levels) {
            let limit = u64::from(budget.capacity_bytes()).min(transport::MAX_RANGE);
            // Allow two neighbouring tiles to share the pool during a turn.
            // A single indivisible tile may still use the entire allowance.
            return prefer_small(&levels.vector, target, limit, limit / 2)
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
pub(in crate::preview) struct Levels {
    vector: Sizes,
    mesh: Sizes,
    near_mesh_detail: bool,
}

impl Levels {
    pub(in crate::preview) fn include_blocking(
        &mut self,
        r: &mut Region,
        budget: &ReadBudget,
    ) -> Result<(), PreviewError> {
        for (kind, sizes) in [
            (ArtifactKind::Pmtiles, &mut self.vector),
            (ArtifactKind::MeshPmtiles, &mut self.mesh),
        ] {
            include_archive_blocking(sizes, r, budget, kind)?;
        }
        Ok(())
    }
}

fn include_archive_blocking(
    sizes: &mut Sizes,
    r: &mut Region,
    budget: &ReadBudget,
    kind: ArtifactKind,
) -> Result<bool, PreviewError> {
    let Some(profile) = r.map.profile(kind) else {
        return Ok(false);
    };
    let actual = inspect_blocking(&r.map, budget, kind, &mut r.mesh_bounds).map_err(|source| {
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
    Ok(actual.is_some())
}

impl RouteCities {
    /// Apply the same optional near-field tradeoff as [`Region::set_near_mesh_detail`]
    /// to the shared level of all cities before mounting.
    pub fn set_near_mesh_detail(&mut self, enabled: bool) {
        self.levels.near_mesh_detail = enabled;
    }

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
        self.levels.select(format, target, budget, limit)
    }
}

impl Levels {
    fn select(
        &self,
        format: BuildingFormat,
        target: u8,
        budget: &ReadBudget,
        limit: Option<SceneryBudget>,
    ) -> Option<u8> {
        let sizes = match format {
            BuildingFormat::Mvt => &self.vector,
            BuildingFormat::Mlt => &self.mesh,
        };
        let cap = u64::from(budget.capacity_bytes()).min(transport::MAX_RANGE);
        // Pinned z16 can leave entire distant blocks below the source
        // minimum in a pitched view. Keep the first transport-safe level
        // available even when the archive itself starts above z15.
        let first = choose(sizes, target, cap)?;
        let sizes = if format == BuildingFormat::Mlt && !self.near_mesh_detail {
            sizes.get(..=usize::from(first.max(15)))?
        } else {
            sizes.as_slice()
        };
        match limit {
            None => Some(first),
            Some(b) => prefer_small(
                sizes,
                target,
                cap,
                transport::pacing::allowance(b) / transport::pacing::expansion(format),
            ),
        }
    }
}

fn prefer_small(sizes: &[u64], target: u8, cap: u64, desired: u64) -> Option<u8> {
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

fn choose(sizes: &[u64], target: u8, limit: u64) -> Option<u8> {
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
    mesh_bounds: &mut [f64; 4],
) -> PmtResult<Option<Sizes>> {
    let [w, s, e, n] = map.verified().manifest().bounds;
    let edge = if kind == ArtifactKind::MeshPmtiles && map.has_mesh_skyline() {
        GeoBbox::new(w, s, e, n)
            .and_then(|b| Window::new(b, earth3d_core::vector_layer::SKYLINE_ZOOM))
    } else {
        None
    };
    let mut sizes = Sizes::default();
    if let Some(levels) = map.tile_levels(kind) {
        for level in levels {
            let slot = sizes
                .get_mut(usize::from(level.zoom))
                .ok_or(PmtError::InvalidEntry)?;
            *slot = level.max_tile_bytes;
            if edge.is_some() {
                include_extent(mesh_bounds, [w, s, e, n], level);
            }
        }
        return Ok(Some(sizes));
    }
    let directory = transport::reader_blocking(map, budget, kind)?;
    if directory.get_header().leaf_length() != 0 {
        return Ok(None);
    }
    for entry in directory.entries() {
        let entry = entry?;
        if let Some(window) = edge
            && entry.run_length() == 1
        {
            let owner = TileCoord::from(TileId::new(entry.tile_id())?);
            include_owner(mesh_bounds, window, owner);
        }
        record(
            &mut sizes,
            entry.tile_id(),
            entry.run_length(),
            entry.length(),
        )?;
    }
    Ok(Some(sizes))
}

// An envelope can include distant outliers on either axis. Intersect it
// with the original selection plus one parent cell, independently of any
// expansion applied at another zoom. Never enumerate the enclosed cells.
fn include_extent(
    bounds: &mut [f64; 4],
    [w, s, e, n]: [f64; 4],
    level: &earth3d_core::vector_layer::TileLevelStats,
) {
    use earth3d_core::{
        lon_lat_to_tile_xy,
        vector_layer::{DETAIL_ZOOM, SKYLINE_ZOOM},
    };
    if !(SKYLINE_ZOOM..=DETAIL_ZOOM).contains(&level.zoom) {
        return;
    }
    let shift = level.zoom - SKYLINE_ZOOM;
    let (west, north) = lon_lat_to_tile_xy(w, n, SKYLINE_ZOOM);
    let (east, south) = lon_lat_to_tile_xy(e, s, SKYLINE_ZOOM);
    let x0 = level.min_x.max(west.saturating_sub(1) << shift);
    let y0 = level.min_y.max(north.saturating_sub(1) << shift);
    let x1 = level.max_x.min(((east + 2) << shift) - 1);
    let y1 = level.max_y.min(((south + 2) << shift) - 1);
    if x0 <= x1 && y0 <= y1 {
        include_center(bounds, level.zoom, x0, y0);
        include_center(bounds, level.zoom, x1, y1);
    }
}

// A whole building intersecting a region can have its midpoint just
// beyond the selected rectangle. Only extend the renderer lookup window
// to signed neighbouring owners. Never expand a run into arbitrary work.
fn include_owner(bounds: &mut [f64; 4], window: Window, owner: TileCoord) {
    use earth3d_core::vector_layer::{DETAIL_ZOOM, SKYLINE_ZOOM};
    if !(SKYLINE_ZOOM..=DETAIL_ZOOM).contains(&owner.z()) {
        return;
    }
    let shift = owner.z() - SKYLINE_ZOOM;
    let x = owner.x() >> shift;
    let y = owner.y() >> shift;
    if window.around(x, y, 1).is_none() {
        return;
    }
    include_center(bounds, owner.z(), owner.x(), owner.y());
}

fn include_center(bounds: &mut [f64; 4], zoom: u8, x: u32, y: u32) {
    let b = earth3d_core::tile_bounds(zoom, x, y);
    let lon = (b.min_lon + b.max_lon) * 0.5;
    let lat = (b.min_lat + b.max_lat) * 0.5;
    *bounds = union(*bounds, [lon, lat, lon, lat]);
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
