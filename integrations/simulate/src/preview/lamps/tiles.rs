//! Inspect just the curb layer as the OTW building loader hands the same
//! decompressed bytes to MapLibre. Never fetch additional tiles for lighting.
use super::*;
use fast_mvt::{MvtGeometry, MvtLazyReader, MvtValueRef};
use maplibre::io::{
    pmtiles::PmtilesUrl,
    source_client::{HttpClient, SourceFetchError},
};
use sim_maplibre::{RenderBody, globe_ned_between_geodetic};

const PREFIX: &str = "https://sim.earth3d/otw/";
pub(super) type Key = (u8, u32, u32);
pub(super) type Instance = [u8; 16];

#[derive(Clone)]
pub(super) struct Loader {
    pub(super) inner: SharedLoader,
    pub(super) archive: String,
    pub(super) tiles: Arc<Tiles>,
    pub(super) ground: Arc<CatalogScenery>,
}

#[async_trait::async_trait]
impl HttpClient for Loader {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceFetchError> {
        let Some(path) = url.strip_prefix(PREFIX) else {
            return self.inner.fetch(url).await;
        };
        let tile = format!("pmtiles://{}/{path}", self.archive);
        let Some(PmtilesUrl::Tile { archive, z, x, y }) = PmtilesUrl::parse(&tile) else {
            return Err(SourceFetchError::not_found(url));
        };
        if archive != self.archive {
            return Err(SourceFetchError::not_found(url));
        }
        let bytes = self.inner.fetch(&tile).await?;
        let key = (z, x, y);
        if self
            .tiles
            .cells
            .get(&key)
            .is_none_or(|slot| slot.get().is_some())
        {
            return Ok(bytes);
        }
        let tiles = Arc::clone(&self.tiles);
        let ground = Arc::clone(&self.ground);
        let worker = tokio::runtime::Handle::try_current().map_err(SourceFetchError::temporary)?;
        worker
            .spawn_blocking(move || {
                tiles.collect(key, &ground, &bytes);
                bytes
            })
            .await
            .map_err(SourceFetchError::temporary)
    }
}

impl Tiles {
    pub(super) fn collect(&self, key: Key, ground: &CatalogScenery, bytes: &[u8]) {
        if let Some(slot) = self.cells.get(&key) {
            slot.get_or_init(|| self.decode(key, ground, bytes).unwrap_or_default());
        }
    }

    fn decode(&self, key: Key, ground: &CatalogScenery, bytes: &[u8]) -> Option<Vec<Instance>> {
        let mvt = MvtLazyReader::new(bytes).ok()?;
        let lights = mvt
            .layers()
            .find(|l| l.name() == "street_lights")?
            .decode()
            .ok()?;
        let extent = f64::from(lights.extent());
        if extent == 0. {
            return None;
        }
        let count = lights.feature_count();
        // A bad optional layer must not exhaust the renderer or reject buildings.
        self.remaining
            .try_update(
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
                |n| n.checked_sub(count),
            )
            .ok()?;
        let mut instances = Vec::with_capacity(count);
        for feature in lights.features().flatten() {
            if feature.geom_type_value() != Some(1) || feature.geometry_commands().len() != 3 {
                continue;
            }
            let Ok(MvtGeometry::Point(point)) = feature.geometry() else {
                continue;
            };
            let major = feature
                .properties()
                .any(|p| matches!(p, Ok(("class", MvtValueRef::String("arterial")))));
            if let Some(instance) = self.place(key, [point.x(), point.y()], extent, ground, major) {
                instances.push(instance);
            }
        }
        Some(instances)
    }

    fn place(
        &self,
        (z, x, y): Key,
        [i, j]: [i32; 2],
        extent: f64,
        ground: &CatalogScenery,
        major: bool,
    ) -> Option<Instance> {
        let px = f64::from(i) / extent;
        let py = f64::from(j) / extent;
        if !(0.0..=1.).contains(&px) || !(0.0..=1.).contains(&py) {
            return None;
        }
        let n = f64::from(1_u32.checked_shl(z.into())?);
        let lon = (f64::from(x) + px) * 360. / n - 180.;
        let lat = (std::f64::consts::PI * (1. - 2. * (f64::from(y) + py) / n))
            .sinh()
            .atan()
            .to_degrees();
        let mut point = Geodetic::from_degrees(lat, lon, 0.);
        // Both heights are MSL on the render sphere. A missing DEM is not sea level.
        point.height_m = ground.orthometric_ground_height_m(&point).ok()??.0 + 7.;
        let ned = globe_ned_between_geodetic(RenderBody::EARTH, &self.origin, 0., &point, 0.)?;
        if !ned.is_finite() {
            return None;
        }
        let data = [ned.y as f32, ned.x as f32, -ned.z as f32, f32::from(major)];
        data.map(f32::to_le_bytes).as_flattened().try_into().ok()
    }
}
