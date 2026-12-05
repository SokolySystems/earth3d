use super::*;

fn assert_lon_lat(crs: &Crs, x: f64, y: f64, lon: f64, lat: f64, tol_deg: f64) {
    let (got_lon, got_lat) = crs.to_lon_lat(x, y);
    assert!(
        (got_lon - lon).abs() < tol_deg && (got_lat - lat).abs() < tol_deg,
        "EPSG:{} ({x}, {y}) -> ({got_lon}, {got_lat}), expected ({lon}, {lat})",
        crs.epsg()
    );
}

#[test]
fn rd_new_amersfoort_matches_published_etrs89() {
    let crs = Crs::from_epsg(28992).expect("rd");
    // ~0.5 m: the 7-parameter shift is an approximation of the RDNAPTRANS grid.
    assert_lon_lat(
        &crs,
        155_000.0,
        463_000.0,
        5.387_206_21,
        52.155_174_40,
        5e-6,
    );
}

#[test]
fn rd_new_matches_rdnaptrans_grid_pairs() {
    let crs = Crs::from_epsg(28992).expect("rd");
    assert_lon_lat(
        &crs,
        155_000.0,
        463_000.0,
        5.387_203_65,
        52.155_172_89,
        2e-6,
    );
    assert_lon_lat(
        &crs,
        121_000.0,
        487_000.0,
        4.887_970_04,
        52.369_826_30,
        2e-6,
    );
    assert_lon_lat(&crs, 85_000.0, 446_000.0, 4.367_887_77, 51.997_962_16, 2e-6);
}

#[test]
fn utm_control_points_match_proj() {
    let cases = [
        (25832, 565_804.219_5, 5_933_966.318_5, 9.993_23, 53.550_46),
        (25833, 389_917.782_6, 5_819_699.694_5, 13.377_70, 52.516_28),
        (32723, 683_568.806_7, 7_460_686.183_4, -43.209_6, -22.951_9),
        (4647, 32_565_804.219_5, 5_933_966.318_5, 9.993_23, 53.550_46),
        (5555, 565_804.219_5, 5_933_966.318_5, 9.993_23, 53.550_46),
    ];
    for (code, x, y, lon, lat) in cases {
        let crs = Crs::from_epsg(code).expect("utm");
        assert_lon_lat(&crs, x, y, lon, lat, 1e-7);
    }
}

#[test]
fn web_mercator_and_ny_state_plane_match_proj() {
    let wm = Crs::from_epsg(3857).expect("3857");
    assert_lon_lat(&wm, 545_465.504_9, 6_867_304.686_8, 4.9, 52.37, 1e-7);
    let ny = Crs::from_epsg(2263).expect("2263");
    assert_lon_lat(&ny, 984_249.923, 212_522.089, -74.0, 40.75, 1e-5);
    assert!((ny.length_unit_to_metres() - 0.304_800_6).abs() < 1e-6);
}

#[test]
fn geographic_axis_order_follows_epsg_with_longitude_guard() {
    let wgs = Crs::from_epsg(4326).expect("4326");
    assert_eq!(wgs.to_lon_lat(52.0, 5.0), (5.0, 52.0));
    assert_eq!(wgs.to_lon_lat(139.7, 35.7), (139.7, 35.7));
    assert_eq!(Crs::lon_lat().to_lon_lat(5.0, 52.0), (5.0, 52.0));
    assert!(wgs.is_geographic());
}

#[test]
fn parses_codes_urns_urls_and_compounds() {
    let rd = |s: &str| Crs::parse(s).expect(s).epsg();
    assert_eq!(rd("28992"), 28992);
    assert_eq!(rd("EPSG:28992"), 28992);
    assert_eq!(rd("urn:ogc:def:crs:EPSG::28992"), 28992);
    assert_eq!(rd("urn:ogc:def:crs:EPSG:6.12:28992"), 28992);
    assert_eq!(rd("https://www.opengis.net/def/crs/EPSG/0/7415"), 7415);
    assert_eq!(rd("EPSG:25832+7837"), 25832);
    assert_eq!(rd("urn:ogc:def:crs,crs:EPSG::25832,crs:EPSG::7837"), 25832);
    assert_eq!(
        rd(
            "https://www.opengis.net/def/crs-compound?1=https://www.opengis.net/def/crs/EPSG/0/25832&2=https://www.opengis.net/def/crs/EPSG/0/7837"
        ),
        25832
    );
    let crs84 = Crs::parse("http://www.opengis.net/def/crs/OGC/1.3/CRS84").expect("crs84");
    assert_eq!(crs84.to_lon_lat(5.0, 52.0), (5.0, 52.0));
    assert_eq!(rd("urn:adv:crs:ETRS89_UTM32*DE_DHHN2016_NH"), 25832);
}

#[test]
fn unknown_or_malformed_crs_is_a_typed_error() {
    assert_eq!(Crs::from_epsg(99_999), Err(CrsError::UnknownEpsg(99_999)));
    assert_eq!(Crs::parse("EPSG:5709"), Err(CrsError::UnknownEpsg(5709)));
    assert!(matches!(
        Crs::parse("local engineering grid"),
        Err(CrsError::Unparseable(_))
    ));
}

#[test]
fn forward_round_trips_to_sub_millimetre() {
    let cases: [(u32, f64, f64); 4] = [
        (28992, 91_593.0, 434_890.0),
        (28992, 155_000.0, 463_000.0),
        (25832, 565_804.219_5, 5_933_966.318_5),
        (32723, 683_568.806_7, 7_460_686.183_4),
    ];
    for (code, x, y) in cases {
        let crs = Crs::from_epsg(code).expect("crs");
        let (lon, lat) = crs.to_lon_lat(x, y);
        let (rx, ry) = crs.from_lon_lat(lon, lat).expect("forward");
        assert!(
            (rx - x).abs() < 1e-3 && (ry - y).abs() < 1e-3,
            "{code}: {rx} {ry}"
        );
    }
    let wm = Crs::from_epsg(3857).expect("3857");
    let (x, y) = wm.from_lon_lat(4.9, 52.37).expect("forward");
    assert!((x - 545_465.504_9).abs() < 1e-3 && (y - 6_867_304.686_8).abs() < 1e-3);
    assert_eq!(
        Crs::from_epsg(4326).expect("4326").from_lon_lat(5.0, 52.0),
        Some((52.0, 5.0))
    );
    assert_eq!(
        Crs::from_epsg(2263)
            .expect("2263")
            .from_lon_lat(-74.0, 40.7),
        None
    );
}
