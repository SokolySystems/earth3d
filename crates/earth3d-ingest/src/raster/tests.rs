use super::*;
use image::{ImageFormat, Rgba, RgbaImage};
use std::io::Cursor;

fn png(side: u32, alpha: u8) -> Vec<u8> {
    let mut im = RgbaImage::from_pixel(side, side, Rgba([160, 80, 20, alpha]));
    im.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
    let mut buf = Cursor::new(Vec::new());
    im.write_to(&mut buf, ImageFormat::Png).unwrap();
    buf.into_inner()
}

#[test]
fn coastal_rgb_is_normalized_but_elevation_is_byte_exact() {
    let raw = png(256, 255);
    let dem = validate_ground(raw.clone(), "dem".into(), true).unwrap();
    assert_eq!(dem, raw);
    let ortho = validate_ground(raw, "ortho".into(), false).unwrap();
    assert_eq!(image::guess_format(&ortho).unwrap(), ImageFormat::Jpeg);
    assert!(validate_ground(ortho.clone(), "dem".into(), true).is_err());
    assert_eq!(
        validate_ground(ortho.clone(), "ortho".into(), false).unwrap(),
        ortho
    );
}

#[test]
fn invalid_images_are_rejected_before_packing() {
    for bytes in [png(256, 0), png(1, 255), vec![0; 32]] {
        assert!(validate_ground(bytes, "ortho".into(), false).is_err());
    }
}
