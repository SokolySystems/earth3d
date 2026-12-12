use earth3d_core::RoofShape;
use mlt_core::{Decoder, HeightMode, MValue, MValueScope, Parser, PropValue};

use super::*;
use crate::pmtiles_out::tests::building;

fn gabled() -> BuildingRecord {
    BuildingRecord {
        roof_shape: RoofShape::Gabled,
        roof_height_m: 6.0,
        height_m: 18.0,
        ..building()
    }
}

fn decoded(bytes: &[u8]) -> TileLayer {
    let mut layers = Parser::default().parse_layers(bytes).expect("layers");
    assert_eq!(layers.len(), 1);
    layers
        .remove(0)
        .into_tile(&mut Decoder::default())
        .expect("decode")
        .expect("a v2 layer")
}

#[test]
fn a_building_is_read_back_as_a_grounded_mesh_with_its_roof_and_walls() {
    let cfg = MeshTilesConfig::new("test".to_string(), "Test".to_string());
    let tiles = encode_mesh_tiles(&[gabled()], &cfg).expect("tiles");
    assert_eq!(tiles.len(), 1);
    let (&(x, y), bytes) = tiles.iter().next().expect("tile");
    // The tile of the footprint's first corner at zoom 15.
    let (wx, wy) = world_units(-73.986, 40.748, cfg.zoom, cfg.extent);
    let extent = f64::from(cfg.extent);
    assert_eq!(
        (f64::from(x), f64::from(y)),
        ((wx / extent).floor(), (wy / extent).floor())
    );

    let layer = decoded(bytes);
    assert_eq!(layer.name(), MESH_LAYER);
    assert!(layer.is_meshes());
    let axis = layer.z_axis().expect("z axis");
    assert_eq!(axis.mode, HeightMode::RelativeToGround);
    assert_eq!(layer.features().len(), 1);
    let feature = &layer.features()[0];
    assert_eq!(feature.id(), Some(1));

    let column = |name: &str| {
        let at = layer
            .property_names()
            .iter()
            .position(|n| n == name)
            .expect("column");
        feature.properties()[at].clone()
    };
    assert_eq!(column("height"), PropValue::F32(Some(18.0)));
    assert_eq!(column("roof_rgb"), PropValue::Str(Some("#8c9196".into())));

    // Heights are centimetres above the building's own ground: the skirt reaches 3 m under
    // it, so walls meet sloping terrain, and the ridge reaches the building's height.
    let z = feature.z();
    assert_eq!(z.iter().min(), Some(&-300));
    assert_eq!(z.iter().max(), Some(&1800));
    let triangles = feature.triangles().expect("triangles");
    assert!(triangles.iter().flatten().all(|&i| (i as usize) < z.len()));

    // The footprint is some 84 m by 111 m; at this zoom a unit is about a decimetre.
    let Geometry::MultiPoint(points) = feature.geometry() else {
        panic!("a mesh feature holds its corners as points");
    };
    let xs = || points.iter().map(|p| p.x());
    let span = xs().max().expect("x") - xs().min().expect("x");
    let unit_m = 40_075_016.686 * 40.748_f64.to_radians().cos() / (extent * 32_768.0);
    let width_m = f64::from(span) * unit_m;
    assert!((width_m - 84.4).abs() < 1.0, "{width_m}");

    let parts = feature
        .m_values()
        .iter()
        .find_map(|value| match value {
            MValue::Str(Some(parts)) => Some(parts),
            _ => None,
        })
        .expect("a part per triangle");
    assert_eq!(parts.len(), feature.value_count(MValueScope::Triangle));
    assert_eq!(parts.len(), triangles.len());
    assert!(parts.iter().any(|part| part == "roof"));
    assert!(parts.iter().any(|part| part == "wall"));
}

#[test]
fn the_archive_holds_one_gzipped_mesh_tile_per_occupied_tile() {
    let dir = std::env::temp_dir().join(format!("earth3d_mesh_tiles_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let out = dir.join("landmarks.pmtiles");
    let far = BuildingRecord {
        footprint: earth3d_core::FootprintPolygon {
            exterior: building()
                .footprint
                .exterior
                .iter()
                .map(|p| earth3d_core::LonLat {
                    lon: p.lon + 0.05,
                    lat: p.lat,
                })
                .collect(),
            interiors: Vec::new(),
        },
        ..building()
    };
    let bounds = GeoBbox::new(-73.99, 40.74, -73.93, 40.75).expect("bounds");
    let cfg = MeshTilesConfig::new("test".to_string(), "Test".to_string());
    let stats = build_mesh_archive(&[gabled(), far], bounds, &cfg, &out).expect("archive");
    assert_eq!(stats.tile_count, 2);
    let bytes = std::fs::read(&out).expect("archive file");
    assert_eq!(&bytes[..7], b"PMTiles");
    assert_eq!(stats.size_bytes, bytes.len() as u64);
    std::fs::remove_dir_all(&dir).ok();
}
