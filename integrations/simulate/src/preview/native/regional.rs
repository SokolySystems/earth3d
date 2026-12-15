//! Scope the tile coordinates around the PMTiles lookup so view priority
//! survives asynchronous header, directory and payload requests.
use super::*;
use crate::preview::cities::coordinates;
use maplibre::io::source_client::{HttpClient, SourceFetchError};

const PREFIX: &str = "https://sim.earth3d/native/";
pub(super) const BUILDINGS: &str = "https://sim.earth3d/native/buildings/{z}/{x}/{y}";
pub(super) const STREETS: &str = "https://sim.earth3d/native/streets/{z}/{x}/{y}";

#[derive(Clone)]
struct Regional {
    buildings: String,
    streets: Option<String>,
    catalog: CatalogTileLoader,
    tiles: SharedLoader,
}

pub(super) fn loader(offline: transport::Offline) -> SharedLoader {
    SharedLoader::new(Regional {
        buildings: offline.archive.clone(),
        streets: offline.street_archive.clone(),
        catalog: offline.catalog.clone(),
        tiles: SharedLoader::new(offline),
    })
}

#[async_trait::async_trait]
impl HttpClient for Regional {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceFetchError> {
        let Some(target) = url.strip_prefix(PREFIX) else {
            return self.catalog.fetch(url).await;
        };
        let missing = || SourceFetchError::not_found(url);
        let (layer, path) = target.split_once('/').ok_or_else(missing)?;
        let xyz = coordinates(path).ok_or_else(missing)?;
        let archive = match layer {
            "buildings" => &self.buildings,
            "streets" => self.streets.as_ref().ok_or_else(missing)?,
            _ => return Err(missing()),
        };
        let tile = format!("pmtiles://{archive}/{path}");
        transport::pacing::TILE
            .scope(xyz, self.tiles.fetch(&tile))
            .await
    }
}
