use std::sync::Arc;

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
    pub(super) street_archive: Option<String>,
}

fn checked_range(url: &str, archive: &str, range: ByteRange) -> Option<u32> {
    if url != archive || !(1..=MAX_RANGE).contains(&range.length) {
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
        let size = checked_range(url, &self.archive, range)
            .or_else(|| checked_range(url, self.street_archive.as_deref()?, range))
            .ok_or_else(missing)?;
        let kind = url
            .strip_prefix("https://sim.earth3d")
            .and_then(|path| self.map.archive_for_path(path))
            .ok_or_else(missing)?;
        let map = Arc::clone(&self.map);
        let worker = tokio::runtime::Handle::try_current().map_err(SourceFetchError::temporary)?;
        let slot = self
            .budget
            .reserve(size)
            .await
            .ok_or_else(|| SourceFetchError::http_response(url, 413, OverBudget(size)))?;
        worker
            .spawn_blocking(move || {
                slot.read_blocking(|bytes| map.read_range_blocking(kind, range.offset, bytes))
            })
            .await
            .map_err(SourceFetchError::temporary)?
            .map(|(bytes, _reservation)| bytes)
            .map_err(|source| SourceFetchError::http_response(url, 416, source))
    }
}

#[cfg(test)]
mod tests;
