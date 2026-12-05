//! The same ways make the same bridges in whatever order a source returns them.

use super::*;

fn unnamed(id: i64, pts: &[(f64, f64)]) -> OsmWay {
    way(id, &[("highway", "motorway"), ("bridge", "yes")], pts)
}

#[test]
fn bridges_do_not_depend_on_the_order_of_the_ways() {
    // A viaduct turning through two equally long legs: either leg can seed the straight
    // structure the short middle piece falls to.
    let (bend, far) = ((694.0, 48.4), (1135.5, 283.1));
    let mut ways = vec![
        unnamed(1, &[(0.0, 0.0), (500.0, 0.0)]),
        unnamed(2, &[(500.0, 0.0), bend]),
        unnamed(3, &[bend, far]),
    ];
    let built = |ways: &[OsmWay]| {
        let mut bridges = bridges_from_osm(ways, bbox(), None);
        bridges.sort_by(|a, b| a.id.cmp(&b.id));
        bridges
    };
    let forward = built(&ways);
    ways.reverse();
    let backward = built(&ways);
    assert_eq!(forward.len(), 2, "{forward:?}");
    assert_eq!(forward, backward);
}
