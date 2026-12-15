use super::*;
use sim_scenery::{TerrariumTile, TileId};

fn collect(tiles: &Tiles, key: Key, ground: &CatalogScenery, bytes: &[u8]) {
    if let Ok(reader) = fast_mvt::MvtLazyReader::new(bytes) {
        tiles.collect(key, ground, &reader);
    }
}

#[test]
fn budgets_include_depth_and_both_copies_at_physical_resolution() {
    assert_eq!(
        payload([640, 360], 2904),
        Some(640 * 360 * 4 + 2904 * 32 + 96)
    );
    assert_eq!(payload([u32::MAX, u32::MAX], 1), None);
}

// A one-point MVT layer, extent 4096, with its MoveTo at (2048,2048).
const POINT:&[u8]=b"\x1a\x1f\x0a\x0dstreet_lights\x12\x09\x18\x01\x22\x05\x09\x80\x20\x80\x20\x28\x80\x20\x78\x02";

fn data() -> Tiles {
    let bounds = earth3d_core::tile_bounds(13, 2415, 3077);
    let lat = (bounds.min_lat + bounds.max_lat) / 2.;
    let lon = (bounds.min_lon + bounds.max_lon) / 2.;
    Tiles {
        kind: Kind::Lamps,
        origin: Geodetic::from_degrees(lat, lon, 0.),
        capacity: 1,
        payload: payload([640, 360], 1).unwrap(),
        remaining: AtomicUsize::new(1),
        wall_radius_m: AtomicUsize::new(0),
        cells: [(13, 2415, 3077), (13, 2415, 3078)]
            .map(|key| (key, OnceLock::new()))
            .into(),
    }
}

#[test]
fn one_signed_point_is_grounded_once_even_on_duplicate_delivery() {
    let tiles = data();
    let key = (13, 2415, 3077);
    let mut ground = CatalogScenery::new();
    ground
        .insert_elevation(
            TileId {
                zoom: 0,
                x: 0,
                y: 0,
            },
            TerrariumTile::from_heights(16, 16, vec![20.; 256]).unwrap(),
        )
        .unwrap();
    for _ in 0..2 {
        collect(&tiles, key, &ground, POINT);
    }
    let rows = tiles.cells[&key].get().unwrap();
    assert_eq!(rows.len(), 1);
    let [east, north, up, class] = rows[0]
        .as_chunks::<4>()
        .0
        .first_chunk::<4>()
        .unwrap()
        .map(f32::from_le_bytes);
    assert!(east.abs() < 0.1 && north.abs() < 1.0);
    assert!((up - 27.).abs() < 0.01);
    assert_eq!(class, 0.);
    let other = (13, 2415, 3078);
    collect(&tiles, other, &ground, POINT);
    assert!(tiles.cells[&other].get().unwrap().is_empty());
}

#[test]
fn missing_elevation_or_invalid_optional_geometry_produces_no_lamp() {
    let key = (13, 2415, 3077);
    for bytes in [POINT, &POINT[..6]] {
        let tiles = data();
        collect(&tiles, key, &CatalogScenery::new(), bytes);
        assert!(tiles.cells[&key].get().is_none_or(Vec::is_empty));
    }
}

fn tree_tile(radius: f64) -> Vec<u8> {
    // MVT MoveTo at the same centre as POINT with radius_m as a double.
    let mut bytes=b"\x1a\x30\x0a\x05trees\x12\x0d\x12\x02\x00\x00\x18\x01\x22\x05\x09\x80\x20\x80\x20\x1a\x08radius_m\x22\x09\x19".to_vec();
    bytes.extend(radius.to_le_bytes());
    bytes.extend(b"\x28\x80\x20\x78\x02");
    bytes
}

#[test]
fn only_physical_crowns_are_seated_at_the_host_datum() {
    let key = (13, 2415, 3077);
    let mut ground = CatalogScenery::new();
    ground
        .insert_elevation(
            TileId {
                zoom: 0,
                x: 0,
                y: 0,
            },
            TerrariumTile::from_heights(16, 16, vec![81.; 256]).unwrap(),
        )
        .unwrap();
    for r in [0., -1., f64::NAN, f64::INFINITY, 100., 3.75] {
        let tiles = Tiles {
            kind: Kind::Trees,
            ..data()
        };
        let mut bytes = POINT.to_vec();
        bytes.extend(tree_tile(r));
        collect(&tiles, key, &ground, &bytes);
        collect(&tiles, key, &ground, &bytes);
        let points = tiles.cells[&key].get().unwrap();
        if r == 3.75 {
            assert_eq!(points.len(), 1);
            let [_, _, up, radius] = points[0]
                .as_chunks::<4>()
                .0
                .first_chunk::<4>()
                .unwrap()
                .map(f32::from_le_bytes);
            assert!((up - 81.).abs() < 0.01);
            assert_eq!(radius, 3.75);
        } else {
            assert!(points.is_empty());
        }
    }
}

impl Preview {
    // Check the actual quantized draw inputs against a database independent of the publisher.
    pub(in crate::preview) fn runway_clearances(&self) -> Value {
        use sim_scenery::CatalogVerticalDatum;
        let trees = &self
            .lamps
            .as_ref()
            .unwrap()
            .layers
            .iter()
            .find(|l| l.tiles.kind == Kind::Trees)
            .unwrap()
            .tiles;
        let (_, airport) = sim_scenery::builtin_airport_database()
            .by_code("KLGA")
            .unwrap();
        let end = |code| {
            let r = airport
                .landing_runway(code, CatalogVerticalDatum::OrthometricMslEgm96.into())
                .unwrap();
            let geo = Geodetic::from(r.threshold);
            let ned = sim_maplibre::globe_ned_between_geodetic(
                RenderBody::EARTH,
                &trees.origin,
                0.,
                &geo,
                0.,
            )
            .unwrap();
            glam::DVec2::new(ned.y, ned.x)
        };
        let mut result = json!({});
        for (a, b) in [("04", "22"), ("13", "31")] {
            let start = end(a);
            let axis = end(b) - start;
            assert!(axis.length() > 1000.);
            let mut nearest = f64::INFINITY;
            let mut count = 0;
            for row in trees.cells.values().filter_map(OnceLock::get).flatten() {
                let [x, y, _, r] = row
                    .as_chunks::<4>()
                    .0
                    .first_chunk::<4>()
                    .unwrap()
                    .map(f32::from_le_bytes);
                let p = glam::DVec2::new(f64::from(x), f64::from(y)) - start;
                let t = (p.dot(axis) / axis.length_squared()).clamp(0., 1.);
                nearest = nearest.min((p - t * axis).length() - f64::from(r));
                count += 1;
            }
            assert_eq!(count, trees.capacity);
            result[a] = json!(nearest);
        }
        result
    }
}

#[test]
#[ignore = "requires the signed Midtown installation with street points"]
fn shared_budget_keeps_lights_when_only_trees_exceed_the_limit() {
    let path = |k| std::path::PathBuf::from(std::env::var_os(k).unwrap());
    let region = Region::open_blocking(
        &path("SIMULATE_TREE_ROOT"),
        &path("SIMULATE_TREE_TRUST"),
        "nyc-midtown",
    )
    .unwrap();
    let regions = [&region];
    let mut plan = Plan {
        size: [1920, 1080],
        tier: CockpitDeviceTier::Desktop,
        zoom: Some(13),
        limit: None,
    };
    let lights = plan.instances(&regions, Kind::Lamps, 0, 0).unwrap();
    let trees = plan
        .instances(&regions, Kind::Trees, lights.payload, lights.capacity)
        .unwrap();
    assert_eq!(trees.payload, trees.capacity as u64 * 32 + 96);
    plan.limit = Some(lights.payload + trees.payload - 1);
    assert!(
        plan.instances(&regions, Kind::Trees, lights.payload, lights.capacity)
            .is_none()
    );
    assert!(plan.instances(&regions, Kind::Lamps, 0, 0).is_some());
    plan.limit = Some(0);
    for kind in [Kind::Trees, Kind::Lamps] {
        assert!(plan.instances(&regions, kind, 0, 0).is_none());
    }
}

// A 40-unit square clipped at x=0. The synthetic fourth edge must stay dark.
fn building(code: &[u8; 2], height: f64) -> Vec<u8> {
    let mut layer = b"\x0a\x09buildings".to_vec();
    let feature=b"\x12\x08\x00\x00\x01\x01\x02\x02\x03\x03\x18\x03\x22\x0c\x09\x00\x80\x20\x1a\x50\x00\x00\x50\x4f\x00\x0f";
    layer.extend([18, feature.len() as u8]);
    layer.extend(feature);
    for key in ["window_v1", "height", "min_height", "roof_height"] {
        layer.extend([26, key.len() as u8]);
        layer.extend(key.as_bytes());
    }
    layer.extend([34, 4, 10, 2]);
    layer.extend(code);
    for n in [height, 5., 2.] {
        layer.extend([34, 9, 25]);
        layer.extend(n.to_le_bytes());
    }
    layer.extend([40, 128, 32, 120, 2]);
    let mut bytes = vec![26, layer.len() as u8];
    bytes.extend(layer);
    bytes
}

fn facade_data(capacity: usize) -> Tiles {
    Tiles {
        kind: Kind::Windows,
        capacity,
        remaining: AtomicUsize::new(capacity),
        ..data()
    }
}

#[test]
fn facade_intervals_exclude_the_clipped_wall_roof_and_lower_void() {
    let key = (13, 2415, 3077);
    let mut ground = CatalogScenery::new();
    ground
        .insert_elevation(
            TileId {
                zoom: 0,
                x: 0,
                y: 0,
            },
            TerrariumTile::from_heights(16, 16, vec![100.; 256]).unwrap(),
        )
        .unwrap();
    let tiles = facade_data(walls::PER_BUILDING);
    let valid = building(b"62", 40.);
    for _ in 0..2 {
        collect(&tiles, key, &ground, &valid);
    }
    let rows = tiles.cells[&key].get().unwrap();
    assert_eq!(rows.len(), 3);
    assert!(tiles.in_range(4500.));
    assert!(!tiles.in_range(8000.));
    for row in rows {
        let [a, b, z, meta] = row
            .as_chunks::<4>()
            .0
            .first_chunk::<4>()
            .unwrap()
            .map(u32::from_le_bytes);
        assert_ne!(a, b);
        assert!((f32::from_bits(z) - 105.).abs() < 1.);
        assert_eq!(meta >> 16, 0x62);
        assert_eq!(meta & 65535, 33 * 16);
    }
    for bytes in [
        building(b"00", 40.),
        building(b"ff", 40.),
        building(b"zz", 40.),
        building(b"01", 8.),
        building(b"01", f64::NAN),
    ] {
        let tiles = facade_data(walls::PER_BUILDING);
        collect(&tiles, key, &ground, &bytes);
        assert!(tiles.cells[&key].get().unwrap().is_empty());
    }
    let small = facade_data(2);
    collect(&small, key, &ground, &valid);
    assert!(small.cells[&key].get().unwrap().is_empty());
}

#[test]
fn clipped_fragments_share_one_building_allowance_in_either_order() {
    let mut ground = CatalogScenery::new();
    ground
        .insert_elevation(
            TileId {
                zoom: 0,
                x: 0,
                y: 0,
            },
            TerrariumTile::from_heights(16, 16, vec![100.; 256]).unwrap(),
        )
        .unwrap();
    let a = (13, 2415, 3077);
    let b = (13, 2415, 3078);
    let bytes = building(b"62", 40.);
    for keys in [[a, b], [b, a]] {
        let tiles = facade_data(walls::PER_BUILDING);
        for key in keys {
            collect(&tiles, key, &ground, &bytes);
        }
        let mut reserved = 0;
        for slot in tiles.cells.values() {
            let rows = slot.get().unwrap();
            assert_eq!(rows.len(), 3);
            reserved += rows.capacity();
        }
        assert!(reserved <= tiles.capacity);
    }
}

#[test]
#[ignore = "requires signed Midtown and LaGuardia packs"]
fn facade_admission_respects_prior_layers_and_owns_overlaps_once() {
    let path = |k| std::path::PathBuf::from(std::env::var_os(k).unwrap());
    let load = |id| {
        Region::open_blocking(
            &path("SIMULATE_TREE_ROOT"),
            &path("SIMULATE_TREE_TRUST"),
            id,
        )
        .unwrap()
    };
    let mut city = load("nyc-midtown");
    let airport = load("nyc-laguardia");
    let mut plan = Plan {
        size: [1920, 1080],
        tier: CockpitDeviceTier::Desktop,
        zoom: Some(13),
        limit: None,
    };
    assert!(plan.facades(&[&city], 0).is_empty());
    city.set_otw_windows(true);
    let regions = [&city, &airport];
    let lamps = plan.instances(&regions, Kind::Lamps, 0, 0).unwrap();
    let trees = plan
        .instances(&regions, Kind::Trees, lamps.payload, lamps.capacity)
        .unwrap();
    let used = lamps.payload + trees.payload;
    let groups = plan.facades(&regions, used);
    assert_eq!(groups.len(), 2);
    for group in &groups {
        assert_eq!(group.payload, group.capacity as u64 * 32 + 96);
    }
    assert_eq!(plan.facades(&[&city, &city], used).len(), 1);
    let exact = used + groups[0].payload;
    plan.limit = Some(exact);
    assert_eq!(plan.facades(&[&city], used).len(), 1);
    plan.limit = Some(exact - 1);
    assert!(plan.facades(&[&city], used).is_empty());
    assert!(
        plan.instances(&regions, Kind::Trees, lamps.payload, lamps.capacity)
            .is_some()
    );
}

#[test]
fn frame_credit_is_shared_in_whole_instances_until_the_deadline() {
    let rows = vec![[0; 16]; 5000];
    let mut budget = StreetUploadBudget {
        bytes: (64 << 10) + 47,
        deadline: None,
    };
    assert_eq!(budget.admit(&rows).unwrap().len(), 4096);
    assert_eq!(budget.admit(&rows).unwrap().len(), 2);
    assert!(budget.admit(&rows).is_none());
    assert_eq!(budget.bytes, 15);
    let mut expired = StreetUploadBudget {
        bytes: u64::MAX,
        deadline: Some(std::time::Instant::now()),
    };
    assert!(expired.admit(&rows).is_none());
    assert_eq!(expired.bytes, u64::MAX);
}
