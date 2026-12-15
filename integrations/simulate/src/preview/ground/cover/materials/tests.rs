use super::*;

#[test]
fn z9_masks_take_the_corresponding_quadrant_of_the_categorical_parent() {
    let mut codes = vec![0; 256 * 256];
    for (x, y, kind) in [(0, 0, Crop), (1, 0, Mixed), (0, 1, Barren), (1, 1, Grass)] {
        let id = TileId {
            zoom: Z,
            x: 400 + x,
            y: 200 + y,
        };
        let offset = (y * 128 * 256 + x * 128) as usize;
        codes[offset] = kind as u8;
        codes[offset + 127 * 256 + 127] = kind as u8;
        for i in [0, 1, 256, 257, 65535] {
            assert_eq!(classify(id, i, &codes), kind);
        }
        assert_eq!(classify(id, 2, &codes), Unknown);
    }
    for code in 0..=17 {
        assert_eq!(Class::decode(code).unwrap() as u8, code);
    }
    assert_eq!(Class::decode(18), None);
}

#[test]
fn detail_wraps_the_dateline_and_requires_room_and_coverage() {
    let p = [[179.999, 0.]];
    let mut ids = Vec::new();
    for x in [511, 0] {
        for y in [255, 256] {
            let tile = TileId { zoom: Z, x, y };
            ids.push((tile, ancestor(tile, 6)));
        }
    }
    let cap = 9 * TILE_BYTES;
    let near = detail(&ids, &p, Some(0.5), cap);
    assert_eq!(near.len(), 9);
    assert!(near.iter().all(|tile| tile.zoom == FINEST));
    assert!(near.iter().any(|tile| tile.x == 0));
    assert!(detail(&ids, &p, Some(0.5), cap - 1).is_empty());
    assert!(detail(&ids, &p, Some(300.), cap).is_empty());
    assert!(detail(&ids[1..], &p, Some(0.5), cap).is_empty());
    assert!(detail(&ids, &p, None, cap).is_empty());
}

#[test]
fn only_observed_dry_materials_occupy_detail_textures() {
    let id = TileId {
        zoom: 14,
        x: 0,
        y: 0,
    };
    let source = ImageryRaster::new(256, 256, [110, 140, 70, 255].repeat(65536)).unwrap();
    let mut mask = vec![LAND; 65536];
    for kind in [Water, Unknown, Ice, Urban] {
        assert!(
            refine(id, &source, &mask, &vec![kind as u8; 65536])
                .unwrap()
                .is_none()
        );
    }
    let codes = vec![Crop as u8; 65536];
    mask[..8 * 256].fill(0);
    assert!(!has_material(id, &mask, &codes));
    mask[7 * 256 + 7] = LAND;
    assert!(has_material(id, &mask, &codes));
    let render = |tile| refine(tile, &source, &mask, &codes).unwrap().unwrap().rgba8;
    let first = render(id);
    assert_eq!(&first[..4], &source.rgba8[..4]);
    assert_ne!(first, source.rgba8);
    assert_ne!(first, render(TileId { y: 1, ..id }));
    assert_eq!(first, render(id));
}
