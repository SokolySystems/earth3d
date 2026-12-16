pub(crate) mod pacing;
use earth3d_core::ArtifactKind;
use pmtiles::{BackendResponse, PmTilesReader, PmtError, PmtResult, SyncBackend};
use std::{io, sync::Arc};

use earth3d_publish::library::OpenMap;
use maplibre::io::source_client::{ByteRange, HttpClient, SourceFetchError};

use crate::ReadBudget;
use sim_maplibre::CatalogTileLoader;

#[derive(Debug, thiserror::Error)]
#[error("the archive read budget cannot admit a {0}-byte range")]
struct OverBudget(u32);

pub(crate) const MAX_RANGE: u64 = 8 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Offline {
    pub(super) budget: ReadBudget,
    pub(super) catalog: CatalogTileLoader,
    pub(super) map: Arc<OpenMap>,
    pub(super) archive: String,
    pub(super) gate: Option<pacing::Sender>,
    pub(super) street_archive: Option<String>,
}

fn checked_range(url: &str, archive: &str, range: ByteRange) -> Option<u32> {
    if url != archive {
        return None;
    }
    range_size(range)
}

fn range_size(range: ByteRange) -> Option<u32> {
    if !(1..=MAX_RANGE).contains(&range.length) {
        return None;
    }
    range.offset.checked_add(range.length)?;
    u32::try_from(range.length).ok()
}

#[async_trait::async_trait]
impl HttpClient for Offline {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceFetchError> {
        self.catalog.fetch(url).await
    }

    async fn fetch_range(&self, url: &str, range: ByteRange) -> Result<Vec<u8>, SourceFetchError> {
        let missing = || SourceFetchError::not_found(url);
        checked_range(url, &self.archive, range)
            .or_else(|| checked_range(url, self.street_archive.as_deref()?, range))
            .ok_or_else(missing)?;
        let kind = url
            .strip_prefix("https://sim.earth3d")
            .and_then(|path| self.map.archive_for_path(path))
            .ok_or_else(missing)?;
        if let Some(sender) = &self.gate {
            let format = match kind {
                ArtifactKind::MeshPmtiles => crate::BuildingFormat::Mlt,
                ArtifactKind::Pmtiles => crate::BuildingFormat::Mvt,
                _ => return Err(missing()),
            };
            let payload = self.map.tile_payload(kind).ok_or_else(missing)?;
            let grant = sender
                .gate(format, payload)
                .licensed(self.map.verified(), kind)
                .admit(range, url, self.budget.capacity_bytes())
                .await?;
            if let Some(payload) = grant.slot.as_ref().and_then(|s| s.data()) {
                // MapLibre owns the returned Vec. Bound the copy separately
                // from cached storage, even when the archive is already hot.
                let size = payload.len() as u32;
                let _permit =
                    self.budget.reserve(size).await.ok_or_else(|| {
                        SourceFetchError::http_response(url, 413, OverBudget(size))
                    })?;
                return Ok(payload.to_vec());
            }
            let (bytes, _permit) = if let Some(batch) = &grant.batch {
                let slice = batch
                    .slice(url, range, |whole| self.read(url, kind, whole, true))
                    .await?;
                (slice, None)
            } else {
                let (data, permit) = self.read(url, kind, range, false).await?;
                (data, Some(permit))
            };
            if let Some(slot) = grant.slot {
                slot.fill(&bytes);
            }
            return Ok(bytes);
        }
        self.read(url, kind, range, false)
            .await
            .map(|(bytes, _)| bytes)
    }
}

impl Offline {
    async fn read(
        &self,
        url: &str,
        kind: ArtifactKind,
        range: ByteRange,
        batched: bool,
    ) -> Result<(Vec<u8>, crate::budget::Reservation), SourceFetchError> {
        let size = range_size(range).ok_or_else(|| SourceFetchError::not_found(url))?;
        let size = if batched { size * 2 } else { size };
        let map = Arc::clone(&self.map);
        let worker = tokio::runtime::Handle::try_current().map_err(SourceFetchError::temporary)?;
        let slot = self
            .budget
            .reserve(size)
            .await
            .ok_or_else(|| SourceFetchError::http_response(url, 413, OverBudget(size)))?;
        worker
            .spawn_blocking(move || {
                let read = |bytes: &mut [u8]| map.read_range_blocking(kind, range.offset, bytes);
                if batched {
                    slot.read_batch_blocking(read)
                } else {
                    slot.read_blocking(read)
                }
            })
            .await
            .map_err(SourceFetchError::temporary)?
            .map_err(|source| SourceFetchError::http_response(url, 416, source))
            .inspect(|_| {
                #[cfg(test)]
                self.budget.record_range(url, range.offset, range.length);
            })
    }
}

pub(crate) struct Local<'a> {
    map: &'a OpenMap,
    budget: &'a ReadBudget,
    kind: ArtifactKind,
    size: u64,
}

impl SyncBackend for Local<'_> {
    fn read(&self, offset: u64, length: usize) -> PmtResult<BackendResponse> {
        let available = self
            .size
            .checked_sub(offset)
            .ok_or(PmtError::InvalidEntry)?;
        let length = available.min(length as u64);
        if length == 0 {
            return Ok(BackendResponse::new(Vec::new().into()));
        }
        if length > crate::transport::MAX_RANGE {
            return Err(PmtError::InvalidEntry);
        }
        let slot = pollster::block_on(self.budget.reserve(length as u32)).ok_or_else(|| {
            io::Error::other(format!("archive read exceeds budget: {length} bytes"))
        })?;
        let (bytes, _permit) = slot
            .read_blocking(|buf| self.map.read_range_blocking(self.kind, offset, buf))
            .map_err(io::Error::other)?;
        Ok(BackendResponse::new(bytes.into()))
    }
}

pub(crate) fn reader_blocking<'a>(
    map: &'a OpenMap,
    budget: &'a ReadBudget,
    kind: ArtifactKind,
) -> PmtResult<PmTilesReader<Local<'a>>> {
    PmTilesReader::try_from_source(Local::new(map, budget, kind)?)
}

impl<'a> Local<'a> {
    fn new(map: &'a OpenMap, budget: &'a ReadBudget, kind: ArtifactKind) -> PmtResult<Self> {
        let size = map
            .verified()
            .manifest()
            .artifacts
            .iter()
            .find(|a| a.kind == kind)
            .ok_or(PmtError::InvalidEntry)?
            .size_bytes;
        Ok(Self {
            map,
            budget,
            kind,
            size,
        })
    }
}

#[cfg(test)]
mod tests;
