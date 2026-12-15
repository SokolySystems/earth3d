use super::*;

fn raster() -> ImageryRaster {
    ImageryRaster::new(256, 256, [113, 125, 102, 255].repeat(65536)).unwrap()
}

#[test]
fn cover_follows_the_short_arc_and_yields_to_regional_detail() {
    let mut scenery = CatalogScenery::new();
    for x in [0, 63] {
        scenery
            .insert_imagery(TileId { zoom: 6, x, y: 32 }, raster())
            .unwrap();
    }
    let points = [[179.99, 0.], [179.99, 0.]];
    let ids = selection(&scenery, &points, 3);
    assert_eq!(ids.iter().map(|a| a.0.x).collect::<Vec<_>>(), [511, 510, 0]);
    scenery
        .insert_imagery(
            TileId {
                zoom: 12,
                x: 4095,
                y: 2048,
            },
            raster(),
        )
        .unwrap();
    let ids = selection(&scenery, &points, 2);
    assert_eq!(ids.iter().map(|a| a.0.x).collect::<Vec<_>>(), [510, 0]);
    assert!(selection(&scenery, &points, 0).is_empty());
}

#[test]
fn categorical_pngs_preserve_land_and_resolve_mixed_shore_texels() {
    let id = TileId {
        zoom: Z,
        x: 0,
        y: 0,
    };
    let source = raster();
    let png = |kind, raw: &[u8]| {
        use image::ImageEncoder;
        let mut data = Vec::new();
        image::codecs::png::PngEncoder::new(&mut data)
            .write_image(raw, 256, 256, kind)
            .unwrap();
        data
    };
    assert!(decode(id, &png(image::ExtendedColorType::Rgba8, &source.rgba8)).is_err());
    let encoded = png(
        image::ExtendedColorType::L8,
        &[0, 85, 170, 255].repeat(16384),
    );
    let mask = decode(id, &encoded).unwrap();
    let out = compose(id, 6, &source, &mask, None).unwrap();
    assert_eq!(out.rgba8[4..8], source.rgba8[4..8]);
    assert!(out.rgba8[2] > out.rgba8[0] && out.rgba8[12] > 150);
    assert_ne!(out.rgba8[0..4], out.rgba8[8..12]);
    let mixed = resolve(0b00000101, [113, 125, 102]);
    assert!(mixed[0] > out.rgba8[0] && mixed[0] < out.rgba8[4]);
}
