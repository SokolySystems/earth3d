use std::io::Read;

use earth3d_core::{
    BridgeMaterial, BridgeSpec, BridgeStyle, BuildingClass, FootprintPolygon, LaneLayout,
    LaneSource, LonLat, RoadClass, RoadSegment, RoofShape, SourceTier, TunnelPortalSpec,
    TunnelStyle, VectorGeometry, WaterClass, WaterPolygon,
};

use super::*;
use decode::{Value, decode_tiles};

mod decode;
mod levels;

fn p(lon: f64, lat: f64) -> LonLat {
    LonLat { lon, lat }
}

pub(crate) fn building() -> BuildingRecord {
    BuildingRecord {
        id: "ov_test".to_string(),
        parent_id: None,
        is_part: false,
        has_parts: false,
        tier: SourceTier::Tier1MunicipalLod2,
        source: "test".to_string(),
        footprint: FootprintPolygon {
            exterior: vec![
                p(-73.986, 40.748),
                p(-73.985, 40.748),
                p(-73.985, 40.749),
                p(-73.986, 40.749),
            ],
            interiors: Vec::new(),
        },
        height_m: 120.0,
        min_height_m: 0.0,
        ground_elev_m: 10.0,
        skirt_depth_m: 3.0,
        num_floors: Some(32),
        floor_height_m: 3.7,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.0,
        roof_direction_deg: None,
        roof_rgb: [140, 145, 150],
        facade_rgb: None,
        facade_style_id: 1,
        class: BuildingClass::Skyscraper,
        explicit_lod2: None,
    }
}

fn road(class: RoadClass, lanes: LaneLayout, oneway: bool, points: Vec<LonLat>) -> RoadSegment {
    RoadSegment {
        id: "seg".to_string(),
        class,
        width_m: 12.84,
        v_start_m: 0.0,
        is_bridge: false,
        is_oneway: oneway,
        lanes,
        level: 1,
        osm_way_id: Some(42),
        shared_edges: Vec::new(),
        on_structure: false,
        half_width_m: Vec::new(),
        points,
        elev_m: Vec::new(),
    }
}

fn bridge() -> BridgeSpec {
    BridgeSpec {
        id: "way/7".to_string(),
        name: "Test Bridge".to_string(),
        style: BridgeStyle::CableStayed,
        material: BridgeMaterial::Steel,
        centerline: vec![p(-73.989, 40.7445), p(-73.983, 40.7445)],
        tower_coords: Vec::new(),
        anchorage_coords: Vec::new(),
        deck_width_m: 24.0,
        deck_thickness_m: 2.0,
        deck_clearance_m: 41.0,
        approach_elev_m: 8.0,
        deck_levels: 2,
        deck_layer: 1,
        lower_decks: Vec::new(),
        carried_way_ids: Vec::new(),
        has_central_promenade: false,
        cable_count: 2,
        tower_fractions: vec![0.5],
        tower_height_m: 90.0,
        tower_width_m: 20.0,
        cable_sag_m: 45.0,
        ground_profile_m: Vec::new(),
        slab: None,
    }
}

fn portal() -> TunnelPortalSpec {
    TunnelPortalSpec {
        id: "portal-1".to_string(),
        name: "Test Tunnel".to_string(),
        style: TunnelStyle::UrbanUnderpass,
        portal_coord: p(-73.9862, 40.7462),
        heading_deg: 91.0,
        width_m: 9.0,
        height_m: 5.0,
        bore_count: 2,
        bores: Vec::new(),
        approach_len_m: 60.0,
        approach_path: Vec::new(),
        ground_elev_m: 4.0,
        ground_rise_m: 0.0,
        vent_tower_coord: None,
        vent_tower_height_m: 0.0,
    }
}

struct Fixture {
    roads: Vec<RoadSegment>,
    waters: Vec<WaterPolygon>,
    bridges: Vec<BridgeSpec>,
    tunnels: Vec<TunnelWay>,
    portals: Vec<TunnelPortalSpec>,
    trees: Vec<[f64; 5]>,
}

impl Fixture {
    fn new() -> Self {
        let tagged = LaneLayout {
            total: 4,
            backward: 2,
            source: LaneSource::Tagged,
            travel_width_m: 0.0,
        };
        Self {
            roads: vec![
                road(
                    RoadClass::Arterial,
                    tagged,
                    false,
                    vec![p(-73.989, 40.7455), p(-73.983, 40.7455)],
                ),
                road(
                    RoadClass::Service,
                    LaneLayout::default(),
                    true,
                    vec![p(-73.9865, 40.746), p(-73.9865, 40.747)],
                ),
            ],
            waters: vec![WaterPolygon {
                id: "water-1".to_string(),
                class: WaterClass::River,
                is_salt: true,
                elev_m: 0.0,
                polygon: FootprintPolygon {
                    exterior: vec![
                        p(-73.989, 40.741),
                        p(-73.983, 40.741),
                        p(-73.983, 40.744),
                        p(-73.989, 40.744),
                    ],
                    interiors: Vec::new(),
                },
            }],
            bridges: vec![bridge()],
            tunnels: vec![TunnelWay {
                name: Some("Test Tunnel".to_string()),
                class: RoadClass::Motorway,
                width_m: 7.5,
                lanes: Some(2),
                level: -1,
                points: vec![p(-73.9862, 40.7462), p(-73.984, 40.7462)],
            }],
            portals: vec![portal()],
            trees: vec![[-73.9871, 40.7466, 12.0, 3.5, 7.0]],
        }
    }

    fn overlays(&self) -> VectorOverlays<'_> {
        VectorOverlays {
            roads: &self.roads,
            waters: &self.waters,
            bridges: &self.bridges,
            tunnels: &self.tunnels,
            portals: &self.portals,
            trees: &self.trees,
        }
    }
}

fn cfg(min_zoom: u8, max_zoom: u8) -> PmtilesBuildConfig {
    PmtilesBuildConfig {
        min_zoom,
        max_zoom,
        ..PmtilesBuildConfig::default()
    }
}

fn bounds() -> GeoBbox {
    GeoBbox::new(-73.99, 40.74, -73.98, 40.75).expect("bounds")
}

fn text(v: &str) -> Value {
    Value::Text(v.to_string())
}

#[test]
fn overlay_layers_carry_their_documented_attributes() {
    let fixture = Fixture::new();
    let (tiles, infos) = encode_region_tiles(
        &[building()],
        &fixture.overlays(),
        &[],
        bounds(),
        &cfg(12, 15),
    );
    let layers = decode_tiles(&tiles);

    let names: Vec<&str> = infos.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(
        names,
        [
            "buildings",
            "water",
            "roads",
            "bridges",
            "tunnels",
            "tunnel_portals",
            "trees"
        ]
    );
    for info in &infos {
        let features = layers.get(&info.id).expect("layer has tiles");
        let want = match info.geometry {
            VectorGeometry::Point => 1,
            VectorGeometry::Line => 2,
            VectorGeometry::Polygon => 3,
        };
        let documented: Vec<&str> = info.fields.iter().map(|f| f.name.as_str()).collect();
        for (geom_type, attrs) in features {
            assert_eq!(*geom_type, want, "{} geometry", info.id);
            for key in attrs.keys() {
                assert!(
                    documented.contains(&key.as_str()),
                    "{}.{key} undocumented",
                    info.id
                );
            }
        }
    }

    let arterial = layers["roads"]
        .iter()
        .find(|(_, a)| a["class"] == text("arterial"))
        .expect("arterial road");
    assert_eq!(arterial.1["lanes"], Value::Number(4.0));
    assert_eq!(arterial.1["lanes_backward"], Value::Number(2.0));
    assert_eq!(arterial.1["lanes_tagged"], Value::Flag(true));
    assert_eq!(arterial.1["oneway"], Value::Flag(false));
    assert_eq!(arterial.1["width_m"], Value::Number(f64::from(12.8_f32)));
    assert_eq!(arterial.1["level"], Value::Number(1.0));
    assert_eq!(arterial.1["osm_way_id"], Value::Number(42.0));
    assert_eq!(arterial.1["bridge"], Value::Flag(false));

    let water = &layers["water"][0].1;
    assert_eq!(water["class"], text("river"));
    assert_eq!(water["salt"], Value::Flag(true));

    let bridge = &layers["bridges"][0].1;
    assert_eq!(bridge["name"], text("Test Bridge"));
    assert_eq!(bridge["style"], text("cable_stayed"));
    assert_eq!(bridge["material"], text("steel"));
    assert_eq!(bridge["width_m"], Value::Number(24.0));
    assert_eq!(bridge["level"], Value::Number(1.0));

    let tunnel = &layers["tunnels"][0].1;
    assert_eq!(tunnel["name"], text("Test Tunnel"));
    assert_eq!(tunnel["level"], Value::Number(-1.0));
    assert_eq!(tunnel["lanes"], Value::Number(2.0));

    let mouth = &layers["tunnel_portals"][0].1;
    assert_eq!(mouth["style"], text("urban_underpass"));
    assert_eq!(mouth["bore_count"], Value::Number(2.0));
    assert_eq!(layers["trees"][0].1["radius_m"], Value::Number(3.5));
    assert_eq!(layers["buildings"][0].1["height"], Value::Number(120.0));
    assert_eq!(layers["buildings"][0].1["window_v1"], text("62"));
}

#[test]
fn clipped_walls_share_one_window_profile_across_tile_boundaries() {
    let mut part = building();
    // Put the footprint across the z15 boundary at -73.98193359375.
    for point in &mut part.footprint.exterior {
        point.lon += 0.0036;
    }
    let (tiles, _) = encode_region_tiles(
        &[part],
        &VectorOverlays::default(),
        &[],
        bounds(),
        &cfg(13, 15),
    );
    assert!(
        tiles
            .iter()
            .filter(|(id, _)| TileCoord::from(*id).z() == 15)
            .count()
            >= 2
    );
    let layers = decode_tiles(&tiles);
    for (_, attrs) in &layers["buildings"] {
        assert_eq!(attrs["window_v1"], text("62"));
        assert_eq!(attrs["id"], text("ov_test"));
    }
}

#[test]
fn minor_roads_and_trees_appear_only_at_street_zooms() {
    let fixture = Fixture::new();
    let (tiles, _) = encode_region_tiles(&[], &fixture.overlays(), &[], bounds(), &cfg(12, 15));
    let classes = |zoom: u8| -> Vec<Value> {
        let at_zoom: Vec<(TileId, Vec<u8>)> = tiles
            .iter()
            .filter(|(tid, _)| TileCoord::from(*tid).z() == zoom)
            .cloned()
            .collect();
        let layers = decode_tiles(&at_zoom);
        assert_eq!(layers.contains_key("trees"), zoom >= 13, "trees at z{zoom}");
        let mut seen: Vec<Value> = Vec::new();
        for (_, attrs) in &layers["roads"] {
            if !seen.contains(&attrs["class"]) {
                seen.push(attrs["class"].clone());
            }
        }
        seen
    };
    assert_eq!(classes(12), [text("arterial")]);
    assert_eq!(classes(14), [text("arterial"), text("service")]);
}

#[test]
fn empty_overlays_leave_only_the_buildings_layer() {
    let (tiles, infos) = encode_region_tiles(
        &[building()],
        &VectorOverlays::default(),
        &[],
        bounds(),
        &cfg(12, 14),
    );
    assert_eq!(infos.len(), 1);
    assert_eq!(
        decode_tiles(&tiles).keys().collect::<Vec<_>>(),
        ["buildings"]
    );
}

#[test]
fn water_reaching_beyond_the_region_is_tiled_only_over_the_region() {
    let sea = WaterPolygon {
        id: "sea".to_string(),
        class: WaterClass::Ocean,
        is_salt: true,
        elev_m: 0.0,
        polygon: FootprintPolygon {
            exterior: vec![
                p(-80.0, 35.0),
                p(-60.0, 35.0),
                p(-60.0, 45.0),
                p(-80.0, 45.0),
            ],
            interiors: Vec::new(),
        },
    };
    let overlays = VectorOverlays {
        waters: std::slice::from_ref(&sea),
        ..VectorOverlays::default()
    };
    let (tiles, _) = encode_region_tiles(&[], &overlays, &[], bounds(), &cfg(14, 14));
    // The region spans about 0.01 degrees: one or two z14 tiles a side.
    assert!((1..=4).contains(&tiles.len()), "{} tiles", tiles.len());
    assert_eq!(decode_tiles(&tiles)["water"][0].1["class"], text("ocean"));
}

#[test]
fn a_line_crossing_a_tile_twice_is_cut_into_two_parts() {
    // A "V" dipping out of the tile's top edge and back: two visits to the tile.
    let n = 1.0 / f64::from(1_u32 << 14);
    let at = |x: f64, y: f64| [(100.0 + x) * n, (200.0 + y) * n];
    let line = [at(0.2, 0.5), at(0.5, -0.5), at(0.8, 0.5)];
    let parts = project::clip_line_to_tile(&line, (14, 100, 200));
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|part| part.len() == 2));
}

#[test]
fn archive_metadata_lists_the_layers_written() {
    let fixture = Fixture::new();
    let tmp = std::env::temp_dir().join(format!("earth3d_layers_{}.pmtiles", std::process::id()));
    let stats = build_pmtiles_archive_layers(
        &[building()],
        &fixture.overlays(),
        bounds(),
        &cfg(12, 14),
        &tmp,
    )
    .expect("build pmtiles");
    let bytes = fs::read(&tmp).expect("read pmtiles");
    drop(fs::remove_file(&tmp));

    assert_eq!(bytes.get(..7), Some(b"PMTiles".as_slice()));
    assert_eq!(bytes.get(7).copied(), Some(3));
    let u64_at = |at: usize| {
        usize::try_from(u64::from_le_bytes(
            bytes[at..at + 8].try_into().expect("8 bytes"),
        ))
        .expect("usize")
    };
    let (meta_off, meta_len) = (u64_at(24), u64_at(32));
    let mut json = String::new();
    flate2::read::GzDecoder::new(&bytes[meta_off..meta_off + meta_len])
        .read_to_string(&mut json)
        .expect("gunzip metadata");
    let meta: serde_json::Value = serde_json::from_str(&json).expect("metadata json");
    let listed: Vec<&str> = meta["vector_layers"]
        .as_array()
        .expect("vector_layers")
        .iter()
        .filter_map(|l| l["id"].as_str())
        .collect();
    let reported: Vec<&str> = stats.vector_layers.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(listed, reported);
    assert_eq!(meta["vector_layers"][2]["id"], "roads");
    assert_eq!(meta["vector_layers"][2]["fields"]["width_m"], "Number");
    assert_eq!(meta["vector_layers"][2]["fields"]["oneway"], "Boolean");
    assert!(stats.tile_count >= 3);
}

#[test]
fn buildings_only_archive_starts_with_a_gzipped_building_tile() {
    let tmp =
        std::env::temp_dir().join(format!("earth3d_buildings_{}.pmtiles", std::process::id()));
    let stats = build_pmtiles_archive(&[building()], bounds(), &cfg(12, 14), &tmp).expect("build");
    let bytes = fs::read(&tmp).expect("read pmtiles");
    drop(fs::remove_file(&tmp));
    assert!(stats.tile_count >= 3);
    let data_off = usize::try_from(u64::from_le_bytes(
        bytes[56..64].try_into().expect("8 bytes"),
    ))
    .expect("usize");
    let mut mvt = Vec::new();
    flate2::read::GzDecoder::new(&bytes[data_off..])
        .read_to_end(&mut mvt)
        .expect("gunzip first tile");
    assert!(mvt.windows(9).any(|w| w == b"buildings"));
    assert!(mvt.windows(8).any(|w| w == b"roof_rgb"));
    assert!(mvt.windows(10).any(|w| w == b"facade_rgb"));
}

#[test]
fn curb_point_on_tile_boundary_has_one_owner_at_each_lit_zoom() {
    let (tiles, layers) = encode_region_tiles(
        &[],
        &VectorOverlays::default(),
        &[(p(-73.98193359375, 40.745), RoadClass::Arterial)],
        bounds(),
        &cfg(12, 15),
    );
    let info = layers.iter().find(|l| l.id == "street_lights").unwrap();
    assert_eq!(
        (info.minzoom, info.maxzoom, info.feature_count),
        (13, 15, 1)
    );
    for z in 12..=15 {
        let at_zoom: Vec<_> = tiles
            .iter()
            .filter(|(id, _)| TileCoord::from(*id).z() == z)
            .cloned()
            .collect();
        let decoded = decode_tiles(&at_zoom);
        if z == 12 {
            assert!(!decoded.contains_key("street_lights"));
        } else {
            let lamps = &decoded["street_lights"];
            assert_eq!(lamps.len(), 1);
            assert_eq!(lamps[0].0, 1);
            assert_eq!(lamps[0].1["class"], text("arterial"));
        }
    }
}
