use super::*;

fn midtown(limit: u64) -> Result<([Vec<Window>; 2], u64), GroundError> {
    let bounds = GeoBbox::new(-74.01, 40.74, -73.965, 40.77).unwrap();
    let source = |max_zoom| ArchiveProfile {
        min_zoom: 8,
        max_zoom,
        max_tile_bytes: None,
        mlt_layer_tag: None,
    };
    plan(bounds, [source(13), source(15)], limit)
}

#[test]
fn insufficient_space_never_eliminates_just_one_of_the_base_layers() {
    let n = TILE_BYTES * 2;
    assert!(matches!(midtown(n-1),Err(GroundError::Capacity{needed,..}) if needed==n));
    let ([dem, img], used) = midtown(n).unwrap();
    assert_eq!(used, n);
    assert_eq!((dem.len(), img.len()), (1, 1));
}

#[test]
fn every_tier_covers_the_region_and_counts_each_resident_texel_once() {
    for mib in 1..=16 {
        let limit = mib << 20;
        let (layers, used) = midtown(limit).unwrap();
        let mut count = 0;
        for windows in layers {
            let mut tiles = std::collections::BTreeSet::new();
            for xyz in windows.into_iter().flat_map(Window::tiles) {
                assert!(tiles.insert(xyz));
            }
            assert!(tiles.iter().any(|t| t.0 == 8));
            count += tiles.len() as u64;
        }
        assert_eq!(used, count * TILE_BYTES);
        assert!(used <= limit);
    }
    let ([dem, img], _) = midtown(4 << 20).unwrap();
    let best = |levels: Vec<Window>| {
        levels
            .into_iter()
            .flat_map(Window::tiles)
            .map(|xyz| xyz.0)
            .max()
    };
    assert_eq!(best(dem), Some(13));
    assert_eq!(best(img), Some(14));
    assert_eq!(midtown(16 << 20).unwrap().1, 51 * TILE_BYTES);
}

#[test]
fn terrarium_keeps_fractional_heights_and_cannot_be_mounted_as_imagery() {
    let mut scenery = CatalogScenery::new();
    let tile = TileId {
        zoom: 0,
        x: 0,
        y: 0,
    };
    let mut bytes = io::Cursor::new(Vec::new());
    let rgb = image::RgbImage::from_pixel(256, 256, image::Rgb([128, 23, 64]));
    rgb.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    insert(&mut scenery, TERRAIN, tile, bytes.get_ref()).unwrap();
    assert_eq!(
        scenery.elevation_tile(tile).unwrap().texel(21, 97),
        Some(23.25)
    );
    assert!(insert(&mut scenery, IMAGERY, tile, bytes.get_ref()).is_err());
    assert!(scenery.imagery_tile(tile).is_none());
}

#[test]
fn missing_dem_pixel_is_repaired_before_resolving_runway_profiles() {
    let tile = TileId {
        zoom: 13,
        x: 2415,
        y: 3077,
    };
    let mut scenery = CatalogScenery::new();
    let mut bytes = io::Cursor::new(Vec::new());
    let mut rgb = image::RgbImage::from_pixel(256, 256, image::Rgb([128, 20, 0]));
    rgb.put_pixel(128, 128, image::Rgb([0, 0, 0]));
    rgb.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    insert(&mut scenery, TERRAIN, tile, bytes.get_ref()).unwrap();
    let dem = scenery.elevation_tile(tile).unwrap();
    assert_eq!(dem.texel(128, 128), Some(20.0));
    assert_eq!(dem.texel(129, 128), Some(20.0));
}
