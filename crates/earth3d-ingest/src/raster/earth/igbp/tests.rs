use super::*;

#[test]
fn categorical_tiles_preserve_orientation_and_missing_data() {
    let path = Path::new("classes.raw");
    let mut row = vec![0; 512 * 256];
    for (y, line) in row.as_chunks_mut::<512>().0.iter_mut().enumerate() {
        let (west, east) = line.split_at_mut(256);
        west.fill(if y < 128 { 0 } else { 2 });
        east.fill(17);
    }
    let encoded = encode_row(&row, 512, path).unwrap();
    let tile = |i: usize| image::load_from_memory(&encoded[i]).unwrap().into_luma8();
    assert_eq!(tile(0).get_pixel(255, 0).0, [0]);
    assert_eq!(tile(0).get_pixel(0, 255).0, [2]);
    assert!(tile(1).as_raw().iter().all(|&p| p == 17));
    row[511] = 18;
    assert!(encode_row(&row, 512, path).is_err());
    assert!(encode_row(&row[1..], 512, path).is_err());
}
