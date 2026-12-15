use super::*;

#[test]
fn shared_edges_holes_and_overlapping_lakes_leave_the_sea_intact() {
    let mut rows = vec![Vec::new(); 10];
    let mut rect = |id, x, y, u, v| {
        for &[a, b] in [(x, y), (x, v), (u, v), (u, y), (x, y)].array_windows() {
            edge(&mut rows, id, a, b);
        }
    };
    rect(0, 1.5, -5., 5.5, 8.5);
    rect(0, 2., 2., 4., 4.);
    rect(1, 5.5, -5., 8., 8.5);
    rect(2, 0., 0., 2., 8.);
    rect(3, 6., 2., 10., 5.);
    let classes = [Cover::Land, Cover::Land, Cover::Glacier, Cover::Lake];
    let raster = rows
        .iter_mut()
        .map(|line| {
            let mut pixels = [0; 10];
            paint(line, &classes, &mut pixels).unwrap();
            pixels
        })
        .collect::<Vec<_>>();
    assert_eq!(raster[0], [0, 3, 1, 1, 1, 1, 1, 1, 0, 0]);
    assert_eq!(raster[2], [0, 3, 0, 0, 1, 1, 2, 2, 0, 0]);
    assert_eq!(raster[8], [0; 10]);
    assert!(paint(&mut [(0, 1), (1, 2)], &classes, &mut [0; 10]).is_none());
}

#[test]
fn packing_preserves_quadrants_and_constant_class_values() {
    let mut row = [0; 3];
    pack(&[0, 1, 1, 1, 2, 2], &[2, 3, 1, 1, 2, 2], &mut row);
    assert_eq!(row, [0b11100100, 85, 170]);
    assert_eq!(
        Cover::samples(row[0]),
        [Cover::Ocean, Cover::Land, Cover::Lake, Cover::Glacier]
    );
}
