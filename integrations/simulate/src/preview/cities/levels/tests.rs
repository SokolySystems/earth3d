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

#[test]
fn signed_envelopes_never_expand_beyond_the_original_parent_neighbourhood() {
    use earth3d_core::vector_layer::TileLevelStats;
    let selection = [-122.423, 37.781, -122.39, 37.805];
    let mut expanded = selection;
    for zoom in [15, 16] {
        let max = (1_u32 << zoom) - 1;
        include_extent(
            &mut expanded,
            selection,
            &TileLevelStats {
                zoom,
                min_x: 0,
                min_y: 0,
                max_x: max,
                max_y: max,
                max_tile_bytes: 1024,
            },
        );
    }
    let [w, s, e, n] = expanded;
    let window = Window::new(GeoBbox::new(w, s, e, n).unwrap(), 16).unwrap();
    let [w, s, e, n] = selection;
    let original = Window::new(GeoBbox::new(w, s, e, n).unwrap(), 15).unwrap();
    assert!(window.around(10484, 25322, 0).is_some());
    assert!(window.around(10484, 25321, 0).is_none());
    assert!(
        window
            .tiles()
            .all(|(_, x, y)| original.around(x / 2, y / 2, 1).is_some())
    );
}

#[test]
#[ignore = "requires signed NYC Midtown and SF Downtown skyline archives with level summaries"]
fn route_uses_the_largest_actual_child_across_cities_without_directory_probes() {
    let path = |k| std::path::PathBuf::from(std::env::var_os(k).unwrap());
    let library = Library::new(
        &path("SIMULATE_EARTH3D_ROOT"),
        &path("SIMULATE_EARTH3D_TRUST"),
    );
    let maps = ["nyc-midtown", "sf-downtown"]
        .map(|name| library.open_blocking(crate::resources::APP, name).unwrap());
    let budget = ReadBudget::new(1, 128 << 10).unwrap();
    let route = RouteCities::from_maps_blocking(Vec::from(maps), "Test".into(), &budget)
        .unwrap()
        .unwrap();
    let level = |budget: &ReadBudget| route.level(BuildingFormat::Mlt, 14, budget);
    assert_eq!(level(&budget), Some(16));
    assert_eq!(budget.stats(), ReadStats::default());

    // Independently read the selected payloads, including through any
    // leaf pointers. A peak from only the first region would underbudget.
    let mut peaks = Vec::new();
    for region in route.regions() {
        let reader =
            transport::reader_blocking(&region.map, &budget, ArtifactKind::MeshPmtiles).unwrap();
        let mut peak = 0;
        for entry in reader.entries() {
            for cell in entry
                .unwrap()
                .iter_coords()
                .map(TileCoord::from)
                .filter(|t| t.z() == 16)
            {
                let bytes = reader.get_tile(cell).unwrap().unwrap();
                peak = peak.max(u32::try_from(bytes.len()).unwrap());
            }
        }
        assert!(peak > 0);
        peaks.push(peak);
    }
    assert_eq!(budget.stats().failed, 0);
    assert!(budget.stats().peak_bytes <= 128 << 10);
    assert_eq!(peaks.len(), 2);
    assert_ne!(peaks[0], peaks[1]);
    let worst = *peaks.iter().max().unwrap();
    assert_eq!(level(&ReadBudget::new(1, worst).unwrap()), Some(16));
    assert_eq!(level(&ReadBudget::new(1, worst - 1).unwrap()), None);
}
