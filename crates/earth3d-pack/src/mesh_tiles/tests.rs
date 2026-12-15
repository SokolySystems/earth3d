use earth3d_core::RoofShape;
use mlt_core::{Decoder, HeightMode, MValue, MValueScope, Parser, PropValue};

use super::*;
use crate::pmtiles_out::tests::building;
use crate::windows;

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
fn mesh_profile_matches_the_wire_tag_and_compressed_tile_length() {
    let dir = std::env::temp_dir().join(format!("earth3d_mesh_profile_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("landmarks.pmtiles");
    let mut cfg = MeshTilesConfig::new("profile".to_owned(), "Test".to_owned());
    cfg.min_zoom = cfg.zoom;
    let bounds = GeoBbox::new(-73.99, 40.74, -73.93, 40.75).unwrap();
    let stats = build_mesh_archive(&[gabled()], bounds, &cfg, &out).unwrap();
    assert_eq!(stats.tile_count, 1);
    let bytes = std::fs::read(out).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let offset = |i| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap()) as usize;
    let metadata = &bytes[offset(24)..offset(24) + offset(32)];
    let json: serde_json::Value =
        serde_json::from_reader(flate2::read::GzDecoder::new(metadata)).unwrap();
    assert_eq!(json["earth3d"]["max_tile_bytes"], offset(64));
    let mut raw = Vec::new();
    std::io::Read::read_to_end(
        &mut flate2::read::GzDecoder::new(&bytes[offset(56)..]),
        &mut raw,
    )
    .unwrap();
    let tag = raw.iter().position(|b| *b < 128).unwrap() + 1;
    assert_eq!(json["earth3d"]["mlt_layer_tag"], raw[tag]);
    assert_eq!(raw[tag], 2);
}

#[test]
fn a_building_is_read_back_as_a_grounded_mesh_with_its_roof_and_walls() {
    let cfg = MeshTilesConfig::new("test".to_string(), "Test".to_string());
    let tiles = encode_mesh_tiles(&[gabled()], &cfg).expect("tiles");
    let (&(_, x, y), bytes) = tiles
        .iter()
        .find(|((zoom, _, _), _)| *zoom == cfg.zoom)
        .expect("finest tile");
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
    assert!(parts.iter().any(|part| part == "trim"));
}

#[test]
fn window_profiles_use_liveable_height_and_ignore_impossible_floor_counts() {
    use earth3d_core::BuildingClass;
    let mut house = gabled();
    house.class = BuildingClass::Residential;
    // Four floors fit below the ridge, each 3 m tall. ov_test has seed 1.
    house.num_floors = Some(4);
    assert_eq!(windows::code(&house), 14);
    house.class = BuildingClass::Commercial;
    assert_eq!(windows::code(&house), 74);
    house.class = BuildingClass::Civic;
    assert_eq!(windows::code(&house), 134);
    house.min_height_m = 3.0;
    house.floor_height_m = 3.0;
    for n in [None, Some(0), Some(50)] {
        house.num_floors = n;
        assert_eq!(windows::code(&house), 134);
    }
    house.min_height_m = 10.0;
    assert_eq!(windows::code(&house), 0);
    house.min_height_m = 0.0;
    for class in [
        BuildingClass::Outbuilding,
        BuildingClass::Airport,
        BuildingClass::Industrial,
    ] {
        house.class = class;
        assert_eq!(windows::code(&house), 0);
    }
}

#[test]
fn window_seeds_follow_parts_across_pack_order_and_zoom_changes() {
    let mut a = gabled();
    a.is_part = true;
    a.parent_id = Some("tower".into());
    a.id = "tower-west".into();
    let mut b = a.clone();
    b.id = "tower-east".into();
    let cfg = MeshTilesConfig::new("parts".into(), "Test".into());
    let profiles = |parts: &[BuildingRecord]| {
        encode_mesh_tiles(parts, &cfg)
            .unwrap()
            .values()
            .map(|bytes| {
                let layer = decoded(bytes);
                let at = layer
                    .property_names()
                    .iter()
                    .position(|n| n == "window_v1")
                    .unwrap();
                let code = |i: usize| layer.features()[i].properties()[at].clone();
                [code(0), code(1)]
            })
            .collect::<Vec<_>>()
    };
    let forward = profiles(&[a.clone(), b.clone()]);
    let [west, east] = &forward[0];
    assert_ne!(west, east);
    let reverse = profiles(&[b, a]);
    assert!(forward.iter().all(|pair| pair == &forward[0]));
    assert_eq!(reverse, vec![[east.clone(), west.clone()]; forward.len()]);
}

/// A pitched view asks for distant tiles at coarser zooms and draws nothing where the
/// source has none, so a building missing from a coarse zoom vanishes at a distance.
#[test]
fn every_zoom_of_the_archive_holds_the_whole_building() {
    let cfg = MeshTilesConfig::new("test".to_string(), "Test".to_string());
    let tiles = encode_mesh_tiles(&[gabled()], &cfg).expect("tiles");
    let zooms: Vec<u8> = tiles.keys().map(|key| key.0).collect();
    assert_eq!(zooms, (cfg.min_zoom..=cfg.zoom).collect::<Vec<_>>());
    assert!(cfg.min_zoom < cfg.zoom);
    let finest = decoded(&tiles[tiles.keys().last().expect("finest")]);
    let triangles = finest.features()[0].triangles().expect("triangles").len();
    for ((zoom, _, _), bytes) in &tiles {
        let layer = decoded(bytes);
        let feature = &layer.features()[0];
        assert_eq!(feature.id(), Some(1), "zoom {zoom}");
        let index = layer
            .property_names()
            .iter()
            .position(|n| n == "window_v1")
            .unwrap();
        // Commercial glass with a 4 m inferred pitch and a stable seed.
        assert_eq!(
            feature.properties()[index],
            PropValue::Str(Some("6e".into()))
        );
        // A coarser grid may fold a sliver away but keeps the solid.
        let kept = feature.triangles().expect("triangles").len();
        assert!(
            kept * 10 >= triangles * 9,
            "zoom {zoom}: {kept} of {triangles}"
        );
    }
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
    let stats = build_mesh_archive(&[gabled(), far.clone()], bounds, &cfg, &out).expect("archive");
    let encoded = encode_mesh_tiles(&[gabled(), far.clone()], &cfg).expect("tiles");
    assert_eq!(stats.tile_count, encoded.len());
    assert_eq!(
        encoded.keys().filter(|key| key.0 == cfg.zoom).count(),
        2,
        "the two buildings are in different tiles at the finest zoom"
    );
    let bytes = std::fs::read(&out).expect("archive file");
    assert_eq!(&bytes[..7], b"PMTiles");
    assert_eq!(stats.size_bytes, bytes.len() as u64);
    std::fs::remove_dir_all(&dir).ok();
}
