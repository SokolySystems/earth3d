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
