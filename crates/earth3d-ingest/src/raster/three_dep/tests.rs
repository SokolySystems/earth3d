use super::*;

const KLGA: Xyz = (13, 2415, 3077);

#[test]
fn airport_tile_and_degree_seams_use_the_covering_sources() {
    assert_eq!(
        sources(KLGA),
        [format!("/vsicurl/{ROOT}/n41w074/USGS_13_n41w074.tif")]
    );
    let crossing = earth3d_core::lon_lat_to_tile_xy(-74., 40.75, 13);
    let files = sources((13, crossing.0, crossing.1));
    assert_eq!(files.len(), 2);
    assert!(files[0].ends_with("USGS_13_n41w075.tif"));
    assert!(files[1].ends_with("USGS_13_n41w074.tif"));
    assert!(tile_blocking((32, 0, 0)).is_err());
    assert!(tile_blocking((13, 0, 0)).is_err());
}

#[test]
fn terrain_preserves_signed_fractional_samples_and_rejects_voids() {
    let rows = "0 0 -0.25\n1 0 20.125\n".repeat(32768);
    let png = encode(KLGA, &rows).unwrap();
    let tile = image::load_from_memory(&png).unwrap().into_rgb8();
    assert_eq!(tile.dimensions(), (256, 256));
    assert_eq!(tile.get_pixel(0, 0).0, [127, 255, 192]);
    assert_eq!(tile.get_pixel(1, 0).0, [128, 20, 32]);
    for token in ["-999999", "NaN", "inf", "0 1"] {
        assert!(encode(KLGA, &rows.replacen("-0.25", token, 1)).is_err());
    }
    assert!(encode(KLGA, "0 0 0").is_err());
    assert!(encode(KLGA, &format!("{rows}0 1 2")).is_err());
}
