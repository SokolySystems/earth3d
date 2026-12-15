use super::*;

#[test]
fn mercator_strips_keep_north_up_and_preserve_metres_across_tile_boundaries() {
    let path = Path::new("level.raw");
    let mut raw = Vec::new();
    for y in 0..512u16 {
        for x in 0..512u16 {
            raw.extend_from_slice(&(y * 10 + x).to_ne_bytes());
        }
    }
    let tiles = strips_blocking(path, raw.as_slice(), Layer::Elevation, 2).unwrap();
    assert_eq!(tiles.len(), 4);
    for (i, bytes) in tiles.iter().enumerate() {
        let tile = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .unwrap()
            .into_rgb8();
        assert_eq!(tile.dimensions(), (256, 256));
        for (x, y) in [(0, 0), (255, 0), (0, 255), (255, 255)] {
            let [r, g, b] = tile.get_pixel(x, y).0;
            let h = u16::from_be_bytes([r, g]) - 32768;
            let row = (i / 2) as u32 * 256 + y;
            let col = (i % 2) as u32 * 256 + x;
            assert_eq!((u32::from(h), b), (row * 10 + col, 0));
        }
    }
    raw[0..2].copy_from_slice(&u16::MAX.to_ne_bytes());
    assert!(strips_blocking(path, raw.as_slice(), Layer::Elevation, 2).is_err());
}

#[test]
fn imagery_accepts_only_full_rgb_rows_and_preserves_channel_order() {
    let path = Path::new("imagery.raw");
    let mut rgb = [200u8, 100, 30].repeat(256 * 256);
    let tiles = strips_blocking(path, rgb.as_slice(), Layer::Color, 1).unwrap();
    let tile = image::load_from_memory_with_format(&tiles[0], image::ImageFormat::Jpeg)
        .unwrap()
        .into_rgb8();
    let [r, g, b] = tile.get_pixel(0, 0).0;
    assert!(r.abs_diff(200) < 4 && g.abs_diff(100) < 4 && b.abs_diff(30) < 4);
    rgb.pop();
    assert!(strips_blocking(path, rgb.as_slice(), Layer::Color, 1).is_err());
}
