//! A separate point layer inside each MLT tile keeps lamps independent of a
//! building's anchor. A street crossing an empty tile must still be visible.

use super::*;
use crate::pmtiles_out::{STREET_MIN_ZOOM, VECTOR_EXTENT, owned_point, street_layer, tag};
use earth3d_core::VectorLayerInfo;

type Lamp = (Point<i32>, RoadClass);

pub(super) fn append(
    tiles: &mut BTreeMap<MeshTileKey, Vec<u8>>,
    lights: &[(LonLat, RoadClass)],
    cfg: &MeshTilesConfig,
) -> Result<Vec<VectorLayerInfo>, PackError> {
    if lights.is_empty() {
        return Ok(Vec::new());
    }
    let first = cfg.min_zoom.max(STREET_MIN_ZOOM).min(cfg.zoom);
    let info = street_layer((first, cfg.zoom), lights.len());
    for zoom in first..=cfg.zoom {
        if zoom > 30 {
            return Err(PackError::MeshTile {
                x: 0,
                y: 0,
                reason: format!("unsupported street zoom {zoom}"),
            });
        }
        let mut bins = BTreeMap::<(u32, u32), Vec<Lamp>>::new();
        for &(point, class) in lights {
            if let Some((key, (x, y))) = owned_point(point, zoom) {
                bins.entry(key).or_default().push((Point::new(x, y), class));
            }
        }
        for ((x, y), lamps) in bins {
            let layer = encode(&info.id, lamps).map_err(|e| mlt_error((x, y), &e))?;
            // MLT layers are self-delimiting. Concatenate before gzip to share
            // both the archive directory entry and the decoder input buffer.
            tiles.entry((zoom, x, y)).or_default().extend(layer);
        }
    }
    Ok(vec![info])
}

fn encode(name: &str, lamps: Vec<Lamp>) -> Result<Vec<u8>, mlt_core::MltError> {
    let mut layer = TileLayer::builder(name, VECTOR_EXTENT)?;
    let road = layer.add_property("class", PropKind::Str)?;
    for (point, class) in lamps {
        let mut feature = layer.feature(Geometry::Point(point));
        feature.property(road, PropValue::Str(Some(tag(&class).into())))?;
        feature.finish()?;
    }
    let config = EncoderConfig::from_profile(Profile::Native(Network::Cellular4G))
        .with_wire_version(WireVersion::V02);
    layer.finish().encode(config)
}

#[cfg(test)]
mod tests;
