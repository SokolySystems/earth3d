use std::sync::Arc;

use arrow_array::{ArrayRef, BinaryArray, RecordBatch, StringArray};
use earth3d_core::{FootprintPolygon, GeoBbox, LonLat, WaterClass, WaterPolygon};

use super::TreeTuple;
use super::evidence::{StandClass, TreeEvidence, TreeFeature, classify_land, classify_land_use};
use super::overture_base::{Classifier, decode_batch};
use super::placement::{Placed, Site, clear_open_ground, place_trees};

const LON0: f64 = 139.78;
const LAT0: f64 = 35.685;
const M_PER_DEG_LAT: f64 = 110_574.0;

fn m_per_deg_lon() -> f64 {
    111_320.0 * LAT0.to_radians().cos()
}

fn bbox() -> GeoBbox {
    GeoBbox::new(LON0 - 0.01, LAT0 - 0.01, LON0 + 0.01, LAT0 + 0.01).expect("bbox")
}

/// Position `east_m`, `north_m` from the bbox centre, which is the placement frame's origin.
fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON0 + east_m / m_per_deg_lon(),
        lat: LAT0 + north_m / M_PER_DEG_LAT,
    }
}

fn metres(t: &TreeTuple) -> (f64, f64) {
    (
        (t[0] - LON0) * m_per_deg_lon(),
        (t[1] - LAT0) * M_PER_DEG_LAT,
    )
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> FootprintPolygon {
    FootprintPolygon {
        exterior: vec![at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1), at(x0, y0)],
        interiors: Vec::new(),
    }
}

fn inside(t: &TreeTuple, x0: f64, y0: f64, x1: f64, y1: f64) -> bool {
    let (x, y) = metres(t);
    x > x0 && x < x1 && y > y0 && y < y1
}

fn place(evidence: &TreeEvidence, occupied: &[TreeTuple], waters: &[WaterPolygon]) -> Placed {
    place_in(evidence, occupied, waters, None)
}

fn place_in(
    evidence: &TreeEvidence,
    occupied: &[TreeTuple],
    waters: &[WaterPolygon],
    clip_ring: Option<&[(f64, f64)]>,
) -> Placed {
    place_trees(
        evidence,
        occupied,
        &Site {
            bbox: bbox(),
            clip_ring,
            waters,
            elevation: &|_, _| 3.0,
        },
    )
}

fn stand(class: StandClass, poly: FootprintPolygon) -> TreeEvidence {
    TreeEvidence {
        stands: vec![(class, poly)],
        ..TreeEvidence::default()
    }
}

#[test]
fn overture_classes_read_as_tree_evidence() {
    assert_eq!(classify_land("tree", "tree"), Some(TreeFeature::Tree));
    assert_eq!(
        classify_land("tree", "tree_row"),
        Some(TreeFeature::TreeRow)
    );
    for class in ["forest", "wood"] {
        assert_eq!(
            classify_land("forest", class),
            Some(TreeFeature::Stand(StandClass::Wood))
        );
    }
    assert_eq!(
        classify_land("wetland", "wetland"),
        Some(TreeFeature::OpenGround)
    );
    assert_eq!(classify_land("shrub", "scrub"), None);
    assert_eq!(classify_land("land", "island"), None);

    assert_eq!(
        classify_land_use("park", "park"),
        Some(TreeFeature::Stand(StandClass::Park))
    );
    assert_eq!(
        classify_land_use("horticulture", "garden"),
        Some(TreeFeature::Stand(StandClass::Garden))
    );
    assert_eq!(
        classify_land_use("cemetery", "grave_yard"),
        Some(TreeFeature::Stand(StandClass::Cemetery))
    );
    for (subtype, class) in [
        ("recreation", "pitch"),
        ("pedestrian", "plaza"),
        ("managed", "grass"),
        ("park", "dog_park"),
        ("horticulture", "flowerbed"),
        ("golf", "fairway"),
        ("agriculture", "meadow"),
    ] {
        assert_eq!(
            classify_land_use(subtype, class),
            Some(TreeFeature::OpenGround),
            "{subtype}/{class}"
        );
    }
    for (subtype, class) in [
        ("residential", "residential"),
        ("recreation", "recreation_ground"),
        ("golf", "golf_course"),
        ("agriculture", "farmyard"),
        ("agriculture", "orchard"),
    ] {
        assert_eq!(classify_land_use(subtype, class), None, "{subtype}/{class}");
    }
    assert_eq!(classify_land_use("education", "school"), None);
}

#[test]
fn mapped_trees_stand_exactly_where_mapped() {
    let evidence = TreeEvidence {
        trees: vec![at(10.0, 20.0), at(-55.5, 7.25), at(10.4, 20.3)],
        ..TreeEvidence::default()
    };
    // A scattered tree already on the spot does not displace a mapped one.
    let occupied = [[at(10.0, 21.0).lon, at(10.0, 21.0).lat, 3.0, 4.0, 1.0]];
    let placed = place(&evidence, &occupied, &[]);
    assert_eq!(placed.mapped.len(), 2, "the pair 0.5 m apart is one trunk");
    for (tree, want) in placed.mapped.iter().zip([(10.0, 20.0), (-55.5, 7.25)]) {
        let (x, y) = metres(tree);
        assert!(
            (x - want.0).abs() < 0.05 && (y - want.1).abs() < 0.05,
            "{x},{y}"
        );
        assert_eq!(tree[2], 3.0);
        assert!((2.8..=5.0).contains(&tree[3]));
    }
    assert!(placed.woods.is_empty() && placed.green_spaces.is_empty());
}

#[test]
fn tree_row_is_planted_from_end_to_end() {
    let evidence = TreeEvidence {
        rows: vec![vec![at(0.0, 0.0), at(24.0, 0.0), at(24.0, 16.0)]],
        ..TreeEvidence::default()
    };
    let placed = place(&evidence, &[], &[]);
    let xs: Vec<(f64, f64)> = placed.mapped.iter().map(metres).collect();
    assert_eq!(xs.len(), 6, "{xs:?}");
    let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 0.05;
    assert!(
        close(xs[0], (0.0, 0.0)) && close(xs[5], (24.0, 16.0)),
        "{xs:?}"
    );
    assert!(close(xs[3], (24.0, 0.0)), "the corner trunk: {xs:?}");
}

#[test]
fn a_park_is_planted_sparser_than_a_wood() {
    let (lo, hi) = (-140.0, 140.0);
    let area_m2 = (hi - lo) * (hi - lo);
    let park = place(&stand(StandClass::Park, rect(lo, lo, hi, hi)), &[], &[]);
    let wood = place(&stand(StandClass::Wood, rect(lo, lo, hi, hi)), &[], &[]);
    assert!(park.woods.is_empty() && wood.green_spaces.is_empty());
    let per_tree = |n: usize| area_m2 / n as f64;
    let park_m2 = per_tree(park.green_spaces.len());
    let wood_m2 = per_tree(wood.woods.len());
    assert!((170.0..225.0).contains(&park_m2), "park {park_m2} m2/tree");
    assert!((70.0..95.0).contains(&wood_m2), "wood {wood_m2} m2/tree");
    assert!(
        park.green_spaces
            .iter()
            .all(|t| inside(t, lo, lo, hi, hi) && (3.8..=6.92).contains(&t[3]))
    );
}

#[test]
fn a_small_polygon_gets_trees_in_proportion_to_its_area() {
    // Forty 10 m gardens: each is smaller than one grid cell, together they cover 4000 m2.
    let evidence = TreeEvidence {
        stands: (0..40)
            .map(|k| {
                let x = f64::from(k) * 23.0 - 400.0;
                (StandClass::Garden, rect(x, 0.0, x + 10.0, 10.0))
            })
            .collect(),
        ..TreeEvidence::default()
    };
    let n = place(&evidence, &[], &[]).green_spaces.len();
    assert!((10..=32).contains(&n), "{n} trees on 4000 m2 of gardens");
}

#[test]
fn mapped_open_ground_stays_bare_inside_a_park_but_not_inside_a_wood() {
    let pitch = (-40.0, -30.0, 40.0, 30.0);
    let mut evidence = stand(StandClass::Park, rect(-100.0, -100.0, 100.0, 100.0));
    evidence
        .open_ground
        .push(rect(pitch.0, pitch.1, pitch.2, pitch.3));
    let on_pitch = |trees: &[TreeTuple]| {
        trees
            .iter()
            .filter(|t| inside(t, pitch.0, pitch.1, pitch.2, pitch.3))
            .count()
    };
    let park = place(&evidence, &[], &[]);
    assert!(park.green_spaces.len() > 100);
    assert_eq!(on_pitch(&park.green_spaces), 0);

    evidence
        .stands
        .push((StandClass::Wood, rect(-100.0, -100.0, 100.0, 100.0)));
    let wooded = place(&evidence, &[], &[]);
    assert!(on_pitch(&wooded.woods) > 40);
    assert!(
        wooded.green_spaces.len() < park.green_spaces.len() / 10,
        "the wood's canopy leaves the park little to add: {}",
        wooded.green_spaces.len()
    );
}

#[test]
fn scattered_trees_keep_their_spacing_from_trees_already_known() {
    let mut evidence = stand(StandClass::Park, rect(-100.0, -100.0, 100.0, 100.0));
    evidence.trees.push(at(30.0, 30.0));
    let known = at(-40.0, -20.0);
    let placed = place(&evidence, &[[known.lon, known.lat, 3.0, 4.0, 1.0]], &[]);
    assert_eq!(placed.mapped.len(), 1);
    let spacing = StandClass::Park.spacing_m();
    for centre in [(30.0, 30.0), (-40.0, -20.0)] {
        let nearest = placed
            .green_spaces
            .iter()
            .map(|t| {
                let (x, y) = metres(t);
                (x - centre.0).hypot(y - centre.1)
            })
            .fold(f64::INFINITY, f64::min);
        assert!(
            nearest >= spacing - 0.1 && nearest < 3.0 * spacing,
            "{nearest}"
        );
    }
}

#[test]
fn overlapping_polygons_of_a_class_place_each_trunk_once() {
    let one = stand(StandClass::Park, rect(-80.0, -80.0, 80.0, 80.0));
    let mut twice = one.clone();
    twice
        .stands
        .push((StandClass::Park, rect(-80.0, -80.0, 80.0, 80.0)));
    assert_eq!(
        place(&one, &[], &[]).green_spaces,
        place(&twice, &[], &[]).green_spaces
    );
}

#[test]
fn water_and_the_clip_ring_bound_the_trees() {
    let mut evidence = stand(StandClass::Park, rect(-100.0, -100.0, 100.0, 100.0));
    evidence.trees = vec![at(-50.0, 0.0), at(50.0, 0.0)];
    let pond = WaterPolygon {
        id: "pond".to_string(),
        class: WaterClass::Pond,
        is_salt: false,
        elev_m: 0.0,
        polygon: rect(-90.0, 20.0, -10.0, 90.0),
    };
    // Western half only.
    let ring: Vec<(f64, f64)> = [
        (-500.0, -500.0),
        (0.0, -500.0),
        (0.0, 500.0),
        (-500.0, 500.0),
    ]
    .map(|(x, y)| (at(x, y).lon, at(x, y).lat))
    .to_vec();
    let placed = place_in(&evidence, &[], &[pond], Some(&ring));
    assert_eq!(placed.mapped.len(), 1);
    assert!(metres(&placed.mapped[0]).0 < 0.0);
    assert!(placed.green_spaces.len() > 20);
    for t in &placed.green_spaces {
        assert!(metres(t).0 < 0.0, "east of the ring: {:?}", metres(t));
        assert!(!inside(t, -90.0, 20.0, -10.0, 90.0), "in the pond");
    }
}

#[test]
fn land_cover_trees_yield_to_mapped_open_ground() {
    let evidence = TreeEvidence {
        open_ground: vec![rect(-40.0, -30.0, 40.0, 30.0)],
        ..TreeEvidence::default()
    };
    let cover = |x: f64, y: f64| [at(x, y).lon, at(x, y).lat, 3.0, 4.58, 9.0];
    let mut trees = vec![cover(0.0, 0.0), cover(60.0, 0.0), cover(-39.0, 29.0)];
    clear_open_ground(&mut trees, &evidence);
    assert_eq!(trees, [cover(60.0, 0.0)]);
}

#[test]
fn no_evidence_places_no_trees() {
    let placed = place(&TreeEvidence::default(), &[], &[]);
    assert!(placed.mapped.is_empty() && placed.woods.is_empty());
    assert!(placed.green_spaces.is_empty());
}

fn wkb_header(kind: u32) -> Vec<u8> {
    let mut buf = vec![1];
    buf.extend_from_slice(&kind.to_le_bytes());
    buf
}

fn wkb_coords(buf: &mut Vec<u8>, pts: &[LonLat]) {
    for p in pts {
        buf.extend_from_slice(&p.lon.to_le_bytes());
        buf.extend_from_slice(&p.lat.to_le_bytes());
    }
}

fn wkb_point(p: LonLat) -> Vec<u8> {
    let mut buf = wkb_header(1);
    wkb_coords(&mut buf, &[p]);
    buf
}

fn wkb_line(pts: &[LonLat]) -> Vec<u8> {
    let mut buf = wkb_header(2);
    buf.extend_from_slice(&(pts.len() as u32).to_le_bytes());
    wkb_coords(&mut buf, pts);
    buf
}

fn wkb_polygon(poly: &FootprintPolygon) -> Vec<u8> {
    let mut buf = wkb_header(3);
    buf.extend_from_slice(&1_u32.to_le_bytes());
    buf.extend_from_slice(&(poly.exterior.len() as u32).to_le_bytes());
    wkb_coords(&mut buf, &poly.exterior);
    buf
}

fn decode(rows: &[(&str, &str, Vec<u8>)], classify: Classifier) -> TreeEvidence {
    let subtype: ArrayRef = Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.0)));
    let class: ArrayRef = Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.1)));
    let geometry: ArrayRef = Arc::new(BinaryArray::from_iter_values(
        rows.iter().map(|r| r.2.as_slice()),
    ));
    let batch = RecordBatch::try_from_iter([
        ("subtype", subtype),
        ("class", class),
        ("geometry", geometry),
    ])
    .expect("batch");
    let mut evidence = TreeEvidence::default();
    decode_batch(&batch, bbox(), classify, &mut evidence);
    evidence
}

#[test]
fn land_rows_decode_by_class_and_geometry() {
    let wood = rect(0.0, 0.0, 50.0, 50.0);
    let evidence = decode(
        &[
            ("tree", "tree", wkb_point(at(5.0, 5.0))),
            ("tree", "tree", wkb_point(at(50_000.0, 0.0))),
            ("tree", "tree_row", wkb_line(&[at(0.0, 0.0), at(30.0, 0.0)])),
            ("tree", "tree_row", wkb_polygon(&wood)),
            ("forest", "wood", wkb_polygon(&wood)),
            ("forest", "wood", wkb_point(at(1.0, 1.0))),
            ("grass", "grassland", wkb_polygon(&wood)),
            ("land", "island", wkb_polygon(&wood)),
        ],
        classify_land,
    );
    assert_eq!(evidence.trees.len(), 1, "the far tree is outside the bbox");
    assert_eq!(
        evidence.rows.len(),
        1,
        "a row drawn as an area is not a line"
    );
    assert_eq!(
        evidence.stands.len(),
        1,
        "a wood reduced to a point is not an area"
    );
    assert_eq!(evidence.stands[0].0, StandClass::Wood);
    assert_eq!(evidence.open_ground.len(), 1);
}

#[test]
fn land_use_rows_decode_into_stands_and_open_ground() {
    let poly = rect(0.0, 0.0, 50.0, 50.0);
    let far = rect(50_000.0, 0.0, 50_050.0, 50.0);
    let evidence = decode(
        &[
            ("park", "park", wkb_polygon(&poly)),
            ("park", "park", wkb_polygon(&far)),
            ("horticulture", "garden", wkb_polygon(&poly)),
            ("cemetery", "cemetery", wkb_polygon(&poly)),
            ("recreation", "pitch", wkb_polygon(&poly)),
            ("residential", "residential", wkb_polygon(&poly)),
        ],
        classify_land_use,
    );
    let classes: Vec<StandClass> = evidence.stands.iter().map(|s| s.0).collect();
    assert_eq!(
        classes,
        [StandClass::Park, StandClass::Garden, StandClass::Cemetery]
    );
    assert_eq!(evidence.open_ground.len(), 1);
    assert!(evidence.trees.is_empty() && evidence.rows.is_empty());
}

#[test]
fn land_cover_trees_carry_the_worldcover_licence_not_the_openstreetmap_one() {
    let cover = crate::overture_landcover::landcover_provenance("ref".to_string(), 3);
    assert_eq!(cover.license, "CC-BY-4.0");
    let mapped = super::overture_provenance("overture-maps-land-trees", "ref".to_string(), 3);
    assert_eq!(mapped.license, "ODbL-1.0");
}
