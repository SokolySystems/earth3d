use super::*;

fn ids(min_lon: f64, min_lat: f64, max_lon: f64, max_lat: f64) -> Vec<&'static str> {
    let bbox = GeoBbox::new(min_lon, min_lat, max_lon, max_lat).expect("bbox");
    imagery_sources_for_bbox(&bbox)
        .into_iter()
        .map(|s| s.id)
        .collect()
}

#[test]
fn every_point_on_earth_resolves_to_the_global_base_first() {
    for lat in (-90..=90).step_by(5) {
        for lon in (-180..=180).step_by(5) {
            let (lon, lat) = (f64::from(lon), f64::from(lat));
            let found = ids(lon, lat, lon, lat);
            assert_eq!(
                found.first(),
                Some(&"eox-s2cloudless-2016"),
                "no base imagery at {lon},{lat}"
            );
        }
    }
}

#[test]
fn exactly_one_source_is_global_and_it_leads_the_registry() {
    let global: Vec<usize> = IMAGERY_SOURCES
        .iter()
        .enumerate()
        .filter(|(_, s)| s.scope == ImageryScope::Global)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(global, [0]);
}

#[test]
fn the_global_base_is_the_cc_by_edition_of_the_mosaic() {
    // Only the unsuffixed 2016 layer is CC BY 4.0; the year-suffixed editions from 2018 on
    // are CC BY-NC-SA.
    assert!(
        EOX_S2CLOUDLESS_2016
            .url_template
            .contains("/s2cloudless_3857/")
    );
    assert!(EOX_S2CLOUDLESS_2016.attribution.contains("2016"));
}

#[test]
fn regions_without_a_national_service_get_only_the_global_base() {
    let nairobi = ids(36.810, -1.295, 36.830, -1.277);
    assert_eq!(nairobi, ["eox-s2cloudless-2016"]);
    let sao_paulo = ids(-46.645, -23.555, -46.625, -23.537);
    assert_eq!(sao_paulo, ["eox-s2cloudless-2016"]);
    let paris = ids(2.330, 48.850, 2.360, 48.868);
    assert_eq!(paris, ["eox-s2cloudless-2016"]);
}

#[test]
fn tokyo_resolves_to_the_japanese_service_over_the_global_base() {
    let tokyo = ids(139.765, 35.676, 139.792, 35.694);
    assert_eq!(tokyo, ["eox-s2cloudless-2016", "gsi-seamlessphoto"]);
    let sapporo = ids(141.33, 43.05, 141.37, 43.08);
    assert_eq!(sapporo, ["eox-s2cloudless-2016", "gsi-seamlessphoto"]);
    let naha = ids(127.66, 26.20, 127.70, 26.23);
    assert_eq!(naha, ["eox-s2cloudless-2016", "gsi-seamlessphoto"]);
}

#[test]
fn japanese_coverage_keeps_clear_of_neighbours_and_third_party_tiles() {
    let seoul = ids(126.96, 37.55, 127.00, 37.58);
    assert_eq!(seoul, ["eox-s2cloudless-2016"]);
    let taipei = ids(121.50, 25.02, 121.56, 25.06);
    assert_eq!(taipei, ["eox-s2cloudless-2016"]);
    // Okinotorishima, where the seamless photo tiles need an extra Axelspace credit.
    let grus = ids(136.066, 20.408, 136.140, 20.456);
    assert_eq!(grus, ["eox-s2cloudless-2016"]);
}

#[test]
fn existing_national_and_city_selections_sit_unchanged_above_the_base() {
    let nyc = ids(-74.02, 40.70, -73.99, 40.73);
    assert_eq!(
        nyc,
        [
            "eox-s2cloudless-2016",
            "usgs-imagery-only",
            "nyc-orthos-2024"
        ]
    );
    let denver = ids(-105.0, 39.7, -104.9, 39.8);
    assert_eq!(denver, ["eox-s2cloudless-2016", "usgs-imagery-only"]);
    let rotterdam = ids(4.46, 51.90, 4.50, 51.93);
    assert_eq!(rotterdam, ["eox-s2cloudless-2016", "pdok-luchtfoto-hr"]);
}

#[test]
fn every_source_has_a_tile_template_zoom_range_and_credit() {
    for s in IMAGERY_SOURCES {
        for placeholder in ["{z}", "{x}", "{y}"] {
            assert!(s.url_template.contains(placeholder), "{}", s.id);
        }
        assert!(s.url_template.starts_with("https://"), "{}", s.id);
        assert!(s.min_zoom <= s.max_zoom, "{}", s.id);
        assert!(!s.attribution.is_empty(), "{}", s.id);
        assert!(!s.coverage.is_empty(), "{}", s.id);
    }
}
