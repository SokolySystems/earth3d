use super::*;

const ROOT: TileId = TileId {
    zoom: 0,
    x: 0,
    y: 0,
};

fn flat() -> Ground {
    let mut scenery = CatalogScenery::new();
    let dem = TerrariumTile::from_heights(256, 256, vec![800.; 256 * 256]).unwrap();
    scenery.insert_elevation(ROOT, dem).unwrap();
    Ground {
        scenery: Arc::new(scenery),
        decoded_bytes: TILE_BYTES,
    }
}

#[test]
fn airport_terrain_is_atomic_and_leaves_the_host_profile_untouched() {
    let (index, field) = sim_scenery::builtin_airport_database()
        .by_code("LOWI")
        .unwrap();
    let datum = RunwayDatum::builtin();
    let mut ground = flat();
    let original = ground.scenery.clone();
    let required = (1..=MAX_TILES)
        .find(|n| Patch::plan(field, *n).is_some())
        .unwrap();
    grade(&mut ground, field, required * TILE_BYTES - 1, Some(&datum)).unwrap();
    assert_eq!(ground.decoded_bytes, TILE_BYTES);
    assert!(Arc::ptr_eq(&original, &ground.scenery));
    let rwy = field
        .landing_runway(
            "08",
            sim_scenery::CatalogVerticalDatum::OrthometricMslEgm96.into(),
        )
        .unwrap();
    let threshold = Geodetic::from(rwy.threshold);
    let target = datum.height_and_weight(&threshold).unwrap().0;
    let raw = original.ground_height_m(&threshold).unwrap().unwrap();
    assert!((raw - target).abs() > 100.);
    grade(&mut ground, field, required * TILE_BYTES, Some(&datum)).unwrap();
    assert_eq!(ground.decoded_bytes, (1 + required) * TILE_BYTES);
    assert_eq!(
        ground.scenery.elevation_tiles().count() as u64,
        required + 1
    );
    assert!(!datum.is_resolved(index));
    assert_eq!(datum.generation(), 0);
    assert_eq!(
        ground.scenery.elevation_tile(ROOT),
        original.elevation_tile(ROOT)
    );
    assert!((ground.scenery.ground_height_m(&threshold).unwrap().unwrap() - target).abs() < 0.2);
    // The high detail and its distant parent must agree at the same point.
    let p = project_to_tile(&threshold, 10).unwrap();
    let parent = ground.scenery.elevation_tile(p.tile).unwrap();
    assert!((parent.sample_bilinear(p.u, p.v).unwrap() - target).abs() < 2.);
}

#[test]
fn wrap_longitude_and_drop_unrepresentable_polar_patches() {
    let lo = DVec2::new(-0.0001, 0.45);
    let hi = DVec2::new(0.0001, 0.450001);
    let ids = rectangle(lo, hi, 10, 2).unwrap();
    assert_eq!(ids.iter().map(|id| id.x).collect::<Vec<_>>(), [1023, 0]);
    assert!(rectangle(lo, hi, 10, 1).is_none());
    assert!(rectangle(DVec2::new(0., -0.0001), DVec2::ZERO, 10, 2).is_none());
    let frame = Frame {
        origin: world(0., 179.999).unwrap(),
        scale: TAU * WGS84_A,
    };
    let delta = frame.local(world(0., -179.999).unwrap());
    assert!((220.0..225.0).contains(&delta.x));
}

#[test]
fn visual_transition_returns_to_unmodified_terrain_at_the_boundary() {
    let (_, field) = sim_scenery::builtin_airport_database()
        .by_code("KASE")
        .unwrap();
    let patch = Patch::plan(field, MAX_TILES).unwrap();
    let s = patch.strips.first().unwrap();
    let p = s.start + 0.5 * s.delta;
    let across = s.axis.perp();
    let terrain = |d: f64| transition(p + across * (s.half + d), 3000., &patch.strips).0;
    assert!(terrain(0.) < terrain(500.) && terrain(500.) < terrain(TAPER_M));
    assert!((terrain(TAPER_M) - 3000.).abs() < 0.001);
    assert!((terrain(TAPER_M - 1.) - terrain(TAPER_M)).abs() < 0.01);
}
