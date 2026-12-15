use super::*;

#[test]
fn only_adjacent_skyline_owners_extend_the_lookup_window() {
    let selection = [-122.423, 37.781, -122.39, 37.805];
    let tiles =
        |[w, s, e, n]: [f64; 4], z| Window::new(GeoBbox::new(w, s, e, n).unwrap(), z).unwrap();
    let window = tiles(selection, 15);
    assert!(window.around(5242, 12661, 0).is_none());
    let mut bounds = selection;
    for (z, x, y) in [(14, 2621, 6330), (15, 5242, 12660), (16, 10484, 25321)] {
        include_owner(&mut bounds, window, TileCoord::new(z, x, y).unwrap());
        assert_eq!(bounds, selection);
    }
    for (z, x, y) in [(15, 5242, 12661), (16, 10484, 25322)] {
        include_owner(&mut bounds, window, TileCoord::new(z, x, y).unwrap());
        assert!(tiles(bounds, z).around(x, y, 0).is_some());
        assert_eq!(bounds[..3], selection[..3]);
        assert!(bounds[3] > selection[3]);
    }
}

#[test]
fn a_run_may_span_zoom_levels_without_scanning_each_tile() {
    let mut sizes = Sizes::default();
    record(&mut sizes, 4, 3, 700).unwrap();
    record(&mut sizes, 5, 1, 300).unwrap();
    assert_eq!(&sizes[..4], &[0, 700, 700, 0]);
    assert!(record(&mut sizes, 2, 0, 1).is_err());
    assert!(record(&mut sizes, u64::MAX, 2, 1).is_err());
}

#[test]
fn dense_footprints_split_before_giving_up_or_losing_low_buildings() {
    let mut sizes = [u64::MAX; 23];
    sizes[12..16].copy_from_slice(&[32_000, 570_000, 295_000, 175_000]);
    assert_eq!(choose(&sizes, 13, 2 << 20), Some(13));
    assert_eq!(choose(&sizes, 13, 512 << 10), Some(14));
    assert_eq!(choose(&sizes, 13, 175_000), Some(15));
    assert_eq!(choose(&sizes, 13, 174_999), None);
    assert_eq!(choose(&sizes, 18, 175_000), Some(15));
    sizes[14] = u64::MAX;
    assert_eq!(choose(&sizes, 13, 512 << 10), Some(15));
}

#[test]
fn soft_expansion_target_never_relaxes_the_read_cap_or_loses_detail() {
    let mut sizes = [u64::MAX; 23];
    sizes[12..17].copy_from_slice(&[100, 580, 310, 175, 200]);
    assert_eq!(prefer_small(&sizes, 13, 600, 320), Some(14));
    assert_eq!(prefer_small(&sizes, 13, 600, 0), Some(15));
    assert_eq!(prefer_small(&sizes, 13, 174, 600), None);
    assert_eq!(prefer_small(&sizes, 13, 300, 600), Some(15));
    assert_eq!(prefer_small(&sizes, 18, 600, 150), Some(16));
}

#[test]
#[ignore = "requires the dense signed Midtown tree pack with a z13 DEM"]
fn single_region_selects_finer_tiles_without_relaxing_the_range_limit() {
    let path = |k| std::path::PathBuf::from(std::env::var_os(k).unwrap());
    let region = Region::open_blocking(
        &path("SIMULATE_TREE_ROOT"),
        &path("SIMULATE_TREE_TRUST"),
        "nyc-midtown",
    )
    .unwrap();
    let select = |dem, cap| {
        region.otw_zoom(
            dem,
            CockpitDeviceTier::Desktop,
            &ReadBudget::new(2, cap).unwrap(),
        )
    };
    assert_eq!(select(13, 2 << 20).unwrap(), Some(13));
    assert_eq!(select(13, 512 << 10).unwrap(), Some(15));
    // If no level leaves room for two reads, a single tile can still fit.
    assert_eq!(select(13, 200_000).unwrap(), Some(15));
    for dem in [0, 13] {
        assert!(matches!(
            select(dem, 1),
            Err(PreviewError::RangeLimit { .. })
        ));
    }
}

#[test]
fn avoid_trading_skyline_for_a_soft_target_without_opt_in() {
    let mut levels = Levels::default();
    levels.mesh[14..17].copy_from_slice(&[900_000, 420_000, 100_000]);
    levels.vector = levels.mesh;
    let limit = Some(SceneryBudget {
        resident_bytes: 1 << 30,
        reserved_bytes: 0,
        upload_bytes: 4 << 20,
        late_upload_reserve: 256 << 10,
        adaptive_drapes: false,
    });
    let reads = ReadBudget::new(2, 2 << 20).unwrap();
    let narrow = ReadBudget::new(2, 200_000).unwrap();
    let mesh = BuildingFormat::Mlt;
    assert_eq!(levels.select(mesh, 14, &reads, limit), Some(15));
    assert_eq!(levels.select(mesh, 14, &narrow, limit), Some(16));
    assert_eq!(
        levels.select(BuildingFormat::Mvt, 14, &reads, limit),
        Some(16)
    );
    levels.near_mesh_detail = true;
    assert_eq!(levels.select(mesh, 14, &reads, limit), Some(16));
    assert_eq!(levels.select(mesh, 14, &reads, None), Some(14));
}
