//! Inspect optional instance layers without fetching extra building tiles.
use super::*;
use fast_mvt::{MvtGeometry, MvtLazyReader, MvtValueRef};
use maplibre::io::source_client::{HttpClient, SourceFetchError};
use sim_maplibre::{RenderBody, globe_ned_between_geodetic};

const PREFIX: &str = "https://sim.earth3d/otw/";
pub(super) type Key = (u8, u32, u32);
pub(super) type Instance = [u8; 16];

#[derive(Clone)]
pub(super) struct Loader {
    pub(super) inner: SharedLoader,
    pub(super) prefix: String,
    pub(super) tiles: Vec<Arc<Tiles>>,
    pub(super) ground: Arc<CatalogScenery>,
}

#[async_trait::async_trait]
impl HttpClient for Loader {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceFetchError> {
        let Some(path) = url.strip_prefix(PREFIX) else {
            return self.inner.fetch(url).await;
        };
        let key = cities::coordinates(path).ok_or_else(|| SourceFetchError::not_found(url))?;
        let bytes = self.inner.fetch(&format!("{}{path}", self.prefix)).await?;
        if self
            .tiles
            .iter()
            .all(|t| t.cells.get(&key).is_none_or(|slot| slot.get().is_some()))
        {
            return Ok(bytes);
        }
        let tiles = self.tiles.clone();
        let ground = Arc::clone(&self.ground);
        let worker = tokio::runtime::Handle::try_current().map_err(SourceFetchError::temporary)?;
        worker
            .spawn_blocking(move || {
                if let Ok(reader) = MvtLazyReader::new(&bytes) {
                    for layer in tiles {
                        layer.collect(key, &ground, &reader);
                    }
                }
                bytes
            })
            .await
            .map_err(SourceFetchError::temporary)
    }
}

fn radius(k: &str, v: MvtValueRef<'_>) -> Option<f32> {
    if k != "radius_m" {
        return None;
    }
    let r = match v {
        MvtValueRef::Float(n) => n,
        MvtValueRef::Double(n) => n as f32,
        MvtValueRef::UInt(n) => n as f32,
        MvtValueRef::Int(n) | MvtValueRef::SInt(n) => n as f32,
        _ => return None,
    };
    (0.25..=20.).contains(&r).then_some(r)
}

impl Tiles {
    pub(super) fn collect(&self, key: Key, ground: &CatalogScenery, mvt: &MvtLazyReader<'_>) {
        if let Some(slot) = self.cells.get(&key) {
            slot.get_or_init(|| self.decode(key, ground, mvt).unwrap_or_default());
        }
    }

    fn decode(
        &self,
        key: Key,
        ground: &CatalogScenery,
        mvt: &MvtLazyReader<'_>,
    ) -> Option<Vec<Instance>> {
        let layer = mvt
            .layers()
            .find(|l| l.name() == self.kind.name())?
            .decode()
            .ok()?;
        let extent = f64::from(layer.extent());
        if extent == 0. {
            return None;
        }
        if self.kind == Kind::Windows {
            return self.walls(key, ground, &layer, extent);
        }
        let count = layer.feature_count();
        // A bad optional layer must not exhaust the renderer or reject buildings.
        self.remaining
            .try_update(
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
                |n| n.checked_sub(count),
            )
            .ok()?;
        let mut instances = Vec::with_capacity(count);
        for feature in layer.features().flatten() {
            if feature.geom_type_value() != Some(1) || feature.geometry_commands().len() != 3 {
                continue;
            }
            let Ok(MvtGeometry::Point(point)) = feature.geometry() else {
                continue;
            };
            let value = match self.kind {
                Kind::Lamps => f32::from(
                    feature
                        .properties()
                        .any(|p| matches!(p, Ok(("class", MvtValueRef::String("arterial"))))),
                ),
                Kind::Windows => return None,
                Kind::Trees => {
                    let Some(radius) = feature
                        .properties()
                        .flatten()
                        .find_map(|(k, v)| radius(k, v))
                    else {
                        continue;
                    };
                    radius
                }
            };
            if let Some(instance) = self.place(key, [point.x(), point.y()], extent, ground, value) {
                instances.push(instance);
            }
        }
        Some(instances)
    }

    fn place(
        &self,
        key: Key,
        xy: [i32; 2],
        extent: f64,
        ground: &CatalogScenery,
        value: f32,
    ) -> Option<Instance> {
        let mut point = geodetic(key, xy, extent)?;
        // Both heights are MSL on the render sphere. A missing DEM is not sea level.
        point.height_m = ground.orthometric_ground_height_m(&point).ok()??.0
            + match self.kind {
                Kind::Trees | Kind::Windows => 0.,
                Kind::Lamps => 7.,
            };
        let ned = globe_ned_between_geodetic(RenderBody::EARTH, &self.origin, 0., &point, 0.)?;
        if !ned.is_finite() {
            return None;
        }
        let data = [ned.y as f32, ned.x as f32, -ned.z as f32, value];
        data.map(f32::to_le_bytes).as_flattened().try_into().ok()
    }
}

pub(super) fn geodetic((z, x, y): Key, [i, j]: [i32; 2], extent: f64) -> Option<Geodetic> {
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
    Some(Geodetic::from_degrees(lat, lon, 0.))
}
