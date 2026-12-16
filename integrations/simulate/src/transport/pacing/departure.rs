//! Preflight reads from one installed departure pack. Leave tile selection,
//! decode, upload and eviction to the ordinary flight path.
use super::{Controller, cache::Cache, stream};
use crate::{ReadBudget, transport::Local};
use earth3d_core::{ArtifactKind, vector_layer::SKYLINE_ZOOM};
use earth3d_publish::{download::release::Usage, library::OpenMap};
use pmtiles::{BackendResponse, PmTilesReader, PmtError, PmtResult, SyncBackend, TileCoord};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Compressed skyline tiles from a signed local region. Move this value
/// from a loading worker into one view before its first submission.
/// Dropping it releases the buffers. There is no persistent or peer cache.
#[derive(Default)]
pub struct Departure {
    cache: Cache,
    reads: u64,
    tiles: usize,
}

impl Departure {
    /// Bytes read from the installed PMTiles file, including directories.
    #[must_use]
    pub fn read_bytes(&self) -> u64 {
        self.reads
    }

    /// Retained compressed bytes, excluding metadata and duplicate ranges.
    #[must_use]
    pub fn cached_bytes(&self) -> u64 {
        self.cache.charged()
    }

    /// Distinct compressed ranges retained for the initial view.
    #[must_use]
    pub fn tiles(&self) -> usize {
        self.tiles
    }

    pub(crate) fn prepare_blocking(
        map: &OpenMap,
        archive: &str,
        budget: &ReadBudget,
        eyes: stream::Eyes<'_>,
        [w, s, e, n]: [f64; 4],
        maximum: u32,
    ) -> PmtResult<Self> {
        let kind = ArtifactKind::MeshPmtiles;
        if maximum == 0
            || !map.has_mesh_skyline()
            || ![Usage::Cache, Usage::Offline]
                .into_iter()
                .all(|usage| map.verified().allows(kind, usage))
        {
            return Ok(Self::default());
        }
        // Match the route loader's mesh extent, including neighbouring
        // owners. An unrelated departure must not even open the directory.
        let Some(window) = earth3d_core::GeoBbox::new(w, s, e, n)
            .and_then(|b| earth3d_core::ground::Window::new(b, SKYLINE_ZOOM))
        else {
            return Ok(Self::default());
        };
        let cells = stream::departure(eyes, window);
        if cells.is_empty() {
            return Ok(Self::default());
        }
        let local = Local::new(map, budget, kind)?;
        let meter = Meter::default();
        let mut result = Self::default();
        result.cache.resize(maximum);
        let backend = Capped {
            local,
            meter: &meter,
            maximum: u64::from(maximum),
        };
        let reader = match PmTilesReader::try_from_source(backend) {
            Err(e) if limited(&e) => {
                result.reads = meter.spent.load(Relaxed);
                return Ok(result);
            }
            other => other?,
        };
        let payload = map.tile_payload(kind).ok_or(PmtError::InvalidEntry)?;
        for (x, y) in cells {
            let coord = TileCoord::new(SKYLINE_ZOOM, x, y)?;
            let bytes = match reader.get_tile(coord) {
                Err(e) if limited(&e) => continue,
                Ok(None) => continue,
                Ok(Some(bytes)) => bytes,
                Err(e) => return Err(e),
            };
            // A successful synchronous lookup finishes with the exact
            // compressed range. Never index a header or a leaf as a tile.
            let offset = meter.offset.load(Relaxed);
            if !payload.contains(&offset)
                || bytes.len() as u64 > payload.end - offset
                || meter.length.load(Relaxed) != bytes.len() as u64
            {
                return Err(PmtError::InvalidEntry);
            }
            if result
                .cache
                .stage(map.verified().id(), archive, offset, &bytes)
            {
                result.tiles = result.tiles.wrapping_add(1);
            }
        }
        result.reads = meter.spent.load(Relaxed);
        Ok(result)
    }
}

impl Controller {
    pub(crate) fn install_departure(&mut self, departure: Departure, shared: Option<u32>) -> bool {
        let limit = shared.map_or(self.cache.limit(), u64::from);
        if self.submitted
            || !self.multilevel
            || self.cache.charged() != 0
            || departure.tiles == 0
            || departure.cached_bytes() > limit
        {
            return false;
        }
        self.cache = departure.cache;
        self.resize_cache(limit as u32);
        true
    }
}

// The PMTiles reader owns its backend and can traverse leaf directories.
// Only this worker issues lookups, one at a time. Meter every range even
// when a sparse lookup returns nothing.
#[derive(Default)]
struct Meter {
    spent: AtomicU64,
    offset: AtomicU64,
    length: AtomicU64,
}

struct Capped<'a> {
    local: Local<'a>,
    meter: &'a Meter,
    maximum: u64,
}

#[derive(Debug, thiserror::Error)]
#[error("range exceeds the local preflight allowance")]
struct Limit;

fn limited(e: &PmtError) -> bool {
    matches!(e, PmtError::Reading(source) if source.get_ref().is_some_and(|inner| inner.is::<Limit>()))
}

impl SyncBackend for Capped<'_> {
    fn read(&self, offset: u64, length: usize) -> PmtResult<BackendResponse> {
        let length = (length as u64).min(self.local.size.saturating_sub(offset));
        let spent = self.meter.spent.load(Relaxed);
        if length > self.maximum.saturating_sub(spent)
            || length
                > u64::from(self.local.budget.capacity_bytes()).min(crate::transport::MAX_RANGE)
        {
            return Err(std::io::Error::other(Limit).into());
        }
        let response = self.local.read(offset, length as usize)?;
        self.meter.spent.store(spent + length, Relaxed);
        self.meter.offset.store(offset, Relaxed);
        self.meter.length.store(length, Relaxed);
        Ok(response)
    }
}

#[cfg(test)]
mod tests;
