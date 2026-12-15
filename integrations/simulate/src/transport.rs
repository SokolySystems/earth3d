use std::sync::Arc;

use earth3d_publish::library::OpenMap;
use maplibre::io::source_client::{ByteRange, HttpClient, SourceFetchError};

use sim_maplibre::CatalogTileLoader;

// Bound allocations before the archive reader checks the file's actual extent.
const MAX_RANGE: u64 = 8 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Offline {
    pub(super) catalog: CatalogTileLoader,
    pub(super) map: Arc<OpenMap>,
    pub(super) archive: String,
}

fn checked_range(url: &str, archive: &str, range: ByteRange) -> Option<usize> {
    if url != archive || !(1..=MAX_RANGE).contains(&range.length) {
        return None;
    }
    range.offset.checked_add(range.length)?;
    usize::try_from(range.length).ok()
}

#[async_trait::async_trait]
impl HttpClient for Offline {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceFetchError> {
        self.catalog.fetch(url).await
    }

    async fn fetch_range(&self, url: &str, range: ByteRange) -> Result<Vec<u8>, SourceFetchError> {
        let missing = || SourceFetchError::not_found(url);
        let size = checked_range(url, &self.archive, range).ok_or_else(missing)?;
        let kind = url
            .strip_prefix("https://sim.earth3d")
            .and_then(|path| self.map.archive_for_path(path))
            .ok_or_else(missing)?;
        let map = Arc::clone(&self.map);
        let worker = tokio::runtime::Handle::try_current().map_err(SourceFetchError::temporary)?;
        worker
            .spawn_blocking(move || {
                let mut bytes = vec![0; size];
                map.read_range_blocking(kind, range.offset, &mut bytes)
                    .map(|()| bytes)
            })
            .await
            .map_err(SourceFetchError::temporary)?
            .map_err(|source| SourceFetchError::http_response(url, 416, source))
    }
}

#[cfg(test)]
mod tests;
