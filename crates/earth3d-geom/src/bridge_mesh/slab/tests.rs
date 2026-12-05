use earth3d_core::{
    BridgeMaterial, BridgeSpec, BridgeStyle, LaneLayout, LonLat, MeshSurfaceKind, RoadClass,
    RoadSegment,
};
use glam::{Vec2, Vec3};

use super::edge::{boundary, parapet_runs};
use super::*;
use crate::bridge_mesh::generate_bridges_mesh;
use crate::bridge_mesh::raycast::first_hit;
use crate::mesh::BuildingMesh;
use crate::road_mesh::{RoadMesh, append_road_ribbon, carrier_decks};

const LAT0: f64 = 51.91;
const LON0: f64 = 4.48;
const ORIGIN: (f64, f64, f64) = (LON0, LAT0, 0.0);

fn at(east_m: f64, north_m: f64) -> LonLat {
    LonLat {
        lon: LON0 + east_m / (111_320.0 * LAT0.to_radians().cos()),
        lat: LAT0 + north_m / 110_574.0,
    }
}

fn way(id: &str, class: RoadClass, pts: &[(f64, f64)], elev: &[f32]) -> RoadSegment {
    RoadSegment {
        id: id.to_string(),
        class,
        width_m: if class == RoadClass::Pedestrian {
            2.0
        } else {
            6.4
        },
        v_start_m: 0.0,
        is_bridge: true,
        is_oneway: false,
        lanes: LaneLayout::default(),
        level: 1,
        osm_way_id: None,
        on_structure: false,
        half_width_m: Vec::new(),
        shared_edges: Vec::new(),
        points: pts.iter().map(|(e, n)| at(*e, *n)).collect(),
        elev_m: elev.to_vec(),
    }
}

/// The reported crossing: two carriageways with a median between them, a cycleway beside
/// them, and a footway cutting diagonally across both, over a canal between uneven banks.
fn crossing() -> (Vec<RoadSegment>, BridgeSpec) {
    let ground = [2.0, 0.0, 3.2];
    let span = |n: f64| [(0.0, n), (15.0, n), (30.0, n)];
    let ways = vec![
        way("n", RoadClass::Arterial, &span(5.0), &ground),
        way("s", RoadClass::Arterial, &span(-5.0), &ground),
        way("c", RoadClass::Pedestrian, &span(11.0), &ground),
        way(
            "x",
            RoadClass::Pedestrian,
            &[(4.0, -11.0), (15.0, 0.0), (26.0, 11.0)],
            &ground,
        ),
    ];
    let (roads, mut decks) = carrier_decks(ways, &[]);
    assert_eq!(decks.len(), 1, "one structure for the crossing");
    (roads, decks.remove(0))
}

fn tile_layout(deck: &BridgeSpec) -> Layout {
    layout(deck.slab.as_ref().expect("a slab deck"), ORIGIN).expect("a footprint")
}

struct Tri([Vec3; 3]);

impl Tri {
    /// Height of the triangle above plan point `(x, z)`, when it covers it.
    fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        let [a, b, c] = self.0;
        let det = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
        if det.abs() < 1e-9 {
            return None;
        }
        let u = ((b.z - c.z) * (x - c.x) + (c.x - b.x) * (z - c.z)) / det;
        let v = ((c.z - a.z) * (x - c.x) + (a.x - c.x) * (z - c.z)) / det;
        let w = 1.0 - u - v;
        (u >= 0.0 && v >= 0.0 && w >= 0.0).then_some(u * a.y + v * b.y + w * c.y)
    }
}

fn triangles(positions: &[[f32; 3]], indices: &[u32], keep: impl Fn(usize) -> bool) -> Vec<Tri> {
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .filter(|(t, _)| keep(*t))
        .map(|(_, tri)| {
            Tri(std::array::from_fn(|k| {
                Vec3::from(positions[tri[k] as usize])
            }))
        })
        .collect()
}

fn slab_top(mesh: &BuildingMesh) -> Vec<Tri> {
    triangles(&mesh.positions, &mesh.indices, |t| {
        mesh.surface_kinds[t] == MeshSurfaceKind::Roof
    })
}

fn ribbons(roads: &[RoadSegment]) -> Vec<Tri> {
    let mut mesh = RoadMesh::default();
    for road in roads {
        append_road_ribbon(road, ORIGIN, &mut mesh).expect("a ribbon");
    }
    triangles(&mesh.positions, &mesh.indices, |_| true)
}

#[test]
fn the_slab_top_lies_under_every_ribbon_it_carries() {
    let (roads, deck) = crossing();
    let mesh = generate_bridges_mesh(std::slice::from_ref(&deck), ORIGIN);
    let (top, paint) = (slab_top(&mesh), ribbons(&roads));
    assert!(!top.is_empty() && !paint.is_empty());
    let mut compared = 0_usize;
    // Every slab vertex against the ribbons over it, and every ribbon vertex against the slab
    // under it: neither surface may reach the other anywhere they overlap.
    for slab in top.iter().flat_map(|t| t.0) {
        for ribbon in paint.iter().filter_map(|t| t.height_at(slab.x, slab.z)) {
            compared += 1;
            assert!(
                slab.y < ribbon - 0.05,
                "slab at {} reaches the ribbon at {ribbon} over ({}, {})",
                slab.y,
                slab.x,
                slab.z
            );
        }
    }
    for ribbon in paint.iter().flat_map(|t| t.0) {
        for slab in top.iter().filter_map(|t| t.height_at(ribbon.x, ribbon.z)) {
            compared += 1;
            assert!(
                slab < ribbon.y - 0.05,
                "slab at {slab} reaches the ribbon at {} over ({}, {})",
                ribbon.y,
                ribbon.x,
                ribbon.z
            );
        }
    }
    assert!(compared > 200, "the surfaces overlap, compared {compared}");
}

#[test]
fn the_median_between_two_carriageways_is_decked() {
    let (_, deck) = crossing();
    let mesh = generate_bridges_mesh(std::slice::from_ref(&deck), ORIGIN);
    // Midway between the carriageway edges at 1.8 m and -1.8 m north, away from the footway.
    for east in [3.0, 27.0] {
        let above = Vec3::new(east, 50.0, 0.0);
        assert!(
            first_hit(&mesh, above, Vec3::NEG_Y).is_some(),
            "open gap in the deck at {east} m"
        );
    }
}

fn segments_cross(a: (Vec2, Vec2), b: (Vec2, Vec2)) -> bool {
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).perp_dot(r - p);
    let (d1, d2) = (side(b.0, b.1, a.0), side(b.0, b.1, a.1));
    let (d3, d4) = (side(a.0, a.1, b.0), side(a.0, a.1, b.1));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

fn inside(quad: &[Vec2; 4], p: Vec2) -> bool {
    let signs: Vec<f32> = (0..4)
        .map(|i| (quad[(i + 1) % 4] - quad[i]).perp_dot(p - quad[i]))
        .collect();
    signs.iter().all(|s| *s > 0.0) || signs.iter().all(|s| *s < 0.0)
}

#[test]
fn parapets_stand_only_on_the_outer_boundary() {
    let (_, deck) = crossing();
    let layout = tile_layout(&deck);
    let runs = parapet_runs(&layout, &boundary(&layout));
    assert!(!runs.is_empty());
    // Ribbon footprints, stretch by stretch: the strip under each way less its edge margin.
    let mut footprints: Vec<[Vec2; 4]> = Vec::new();
    for line in &layout.lines {
        let ribbon = line.half - EDGE_MARGIN_M;
        let rows: Vec<(Vec2, Vec2)> = (0..line.pts.len())
            .map(|i| {
                let (left, right) = line.edges(i).expect("edges");
                let centre = line.pts[i];
                (
                    centre + (left - centre) * (ribbon / line.half),
                    centre + (right - centre) * (ribbon / line.half),
                )
            })
            .collect();
        for pair in rows.windows(2) {
            footprints.push([pair[0].0, pair[0].1, pair[1].1, pair[1].0]);
        }
    }
    for (a, b) in &runs {
        let across = (*b - *a).normalize_or_zero().perp() * 0.175;
        for rail in [
            (*a, *b),
            (*a + across, *b + across),
            (*a - across, *b - across),
        ] {
            for quad in &footprints {
                let crosses = (0..4).any(|i| segments_cross(rail, (quad[i], quad[(i + 1) % 4])));
                assert!(
                    !crosses && !inside(quad, rail.0) && !inside(quad, rail.1),
                    "parapet {rail:?} stands on a carried ribbon"
                );
            }
        }
    }
    // Both long outer edges are guarded: north of the cycleway and south of the south
    // carriageway, mid-span.
    for north in [11.0 + 1.0 + EDGE_MARGIN_M, -5.0 - 3.2 - EDGE_MARGIN_M] {
        let edge = Vec2::new(15.0, north);
        assert!(
            runs.iter()
                .any(|(a, b)| a.lerp(*b, 0.5).distance(edge) < 2.5),
            "no parapet on the outer edge at {north} m north"
        );
    }
    // And none across a mouth, where the ways run on to the bank.
    for (mouth, _) in &layout.mouths {
        assert!(
            runs.iter()
                .all(|(a, b)| a.lerp(*b, 0.5).distance(*mouth) > 1.0),
            "parapet across the mouth at {mouth:?}"
        );
    }
}

/// A viaduct 120 m long standing 12 m over the terrain between its banks, as `n` carriageways
/// side by side.
#[test]
fn no_rail_stub_stands_between_two_mouths() {
    // Two paths 4 m apart leave the deck together: their mouths miss half a metre of the
    // boundary between them.
    let ground = [1.0, 0.0, 1.0];
    let span = |n: f64| [(0.0, n), (12.0, n), (24.0, n)];
    let ways = vec![
        way("a", RoadClass::Pedestrian, &span(0.0), &ground),
        way("b", RoadClass::Pedestrian, &span(4.0), &ground),
    ];
    let (_, decks) = carrier_decks(ways, &[]);
    assert_eq!(decks.len(), 1);
    let layout = tile_layout(&decks[0]);
    let runs = parapet_runs(&layout, &boundary(&layout));
    assert!(!runs.is_empty());
    for (a, b) in &runs {
        let mid = a.lerp(*b, 0.5);
        assert!(
            mid.y < -1.0 || mid.y > 5.0,
            "rail {a:?}..{b:?} stands between the two paths"
        );
    }
}

#[test]
fn the_fascia_follows_the_slab_edge_over_a_crest() {
    // A path humped over a deep channel: the surface changes grade at its stations.
    let pts: Vec<(f64, f64)> = (0..=12).map(|i| (4.0 * f64::from(i), 0.0)).collect();
    let ground: Vec<f32> = (0..=12)
        .map(|i| if (3..=9).contains(&i) { -3.0 } else { 1.0 })
        .collect();
    let (_, decks) = carrier_decks(vec![way("p", RoadClass::Pedestrian, &pts, &ground)], &[]);
    let layout = tile_layout(&decks[0]);
    let surface = layout.surface();
    let line = &layout.lines[0];
    let crest = line.surface.iter().copied().fold(f32::MIN, f32::max);
    assert!(crest - line.surface[0] > 0.3, "fixture has no crest");
    for edge in boundary(&layout) {
        let mid = edge.a.lerp(edge.b, 0.5);
        let chord = 0.5 * (surface.deck_at(edge.a) + surface.deck_at(edge.b));
        assert!(
            (chord - surface.deck_at(mid)).abs() < 0.01,
            "fascia leaves the slab edge by {} m at {mid:?}",
            chord - surface.deck_at(mid)
        );
    }
}

/// Two carriageways side by side whose bridge pieces end `stagger` metres apart at the east
/// bank.
fn staggered_pair(stagger: f64) -> Layout {
    let ground = [2.0, 0.0, 0.0, 2.0];
    let north = [(0.0, 5.0), (15.0, 5.0), (30.0, 5.0), (45.0, 5.0)];
    let end = 45.0 - stagger;
    let south = [
        (0.0, -5.0),
        (end / 3.0, -5.0),
        (end / 1.5, -5.0),
        (end, -5.0),
    ];
    let ways = vec![
        way("n", RoadClass::Arterial, &north, &ground),
        way("s", RoadClass::Arterial, &south, &ground),
    ];
    let (_, decks) = carrier_decks(ways, &[]);
    assert_eq!(decks.len(), 1);
    tile_layout(&decks[0])
}

#[test]
fn no_rail_stands_beside_the_bank_road_of_a_member_ending_short() {
    let layout = staggered_pair(7.0);
    let runs = parapet_runs(&layout, &boundary(&layout));
    assert!(!runs.is_empty());
    for (a, b) in &runs {
        for p in [a, b] {
            assert!(
                p.y < -5.0 || p.y > 5.0,
                "rail vertex {p:?} stands between the two carriageways"
            );
        }
    }
    // The sides facing away from the other carriageway stay railed up to their mouths.
    let reach = |north: bool| {
        runs.iter()
            .flat_map(|(a, b)| [a, b])
            .filter(|p| (p.y > 5.0) == north)
            .map(|p| p.x)
            .fold(f32::MIN, f32::max)
    };
    assert!(reach(true) > 40.0, "north rail stops at {} m", reach(true));
    assert!(
        reach(false) > 33.0,
        "south rail stops at {} m",
        reach(false)
    );
}

#[test]
fn no_rail_stands_on_an_edge_across_the_travel_direction() {
    // Too long a stagger to be one deck end: the step back is a boundary edge of its own.
    let layout = staggered_pair(20.0);
    let runs = parapet_runs(&layout, &boundary(&layout));
    assert!(!runs.is_empty());
    for (a, b) in &runs {
        let along = (*b - *a).normalize();
        assert!(
            along.x.abs() > 0.76,
            "rail {a:?} to {b:?} crosses the roads"
        );
    }
}

fn viaduct_piers(carriageways: usize) -> usize {
    let ground = [12.0, 0.0, 0.0, 0.0, 12.0];
    let ways = (0..carriageways)
        .map(|k| {
            let n = 8.0 * (k as f64);
            way(
                &format!("v{k}"),
                RoadClass::Motorway,
                &[(0.0, n), (30.0, n), (60.0, n), (90.0, n), (120.0, n)],
                &ground,
            )
        })
        .collect();
    let (_, decks) = carrier_decks(ways, &[]);
    assert_eq!(decks.len(), 1);
    let layout = tile_layout(&decks[0]);
    let mut mesh = BuildingMesh::default();
    piers::append_piers(&layout, [120, 120, 120, 9], 0, &mut mesh)
}

#[test]
fn ways_side_by_side_stand_on_one_row_of_piers() {
    let single = viaduct_piers(1);
    assert!(single > 0, "a tall deck needs piers");
    assert_eq!(
        viaduct_piers(3),
        single,
        "piers follow the deck, not each way"
    );
}

/// An ingested beam bridge 100 m long and 12 m wide along the east axis.
fn structure() -> BridgeSpec {
    BridgeSpec {
        id: "osm-bridge".to_string(),
        name: String::new(),
        style: BridgeStyle::Beam,
        material: BridgeMaterial::Concrete,
        centerline: vec![at(0.0, 0.0), at(100.0, 0.0)],
        tower_coords: Vec::new(),
        anchorage_coords: Vec::new(),
        deck_width_m: 12.0,
        deck_thickness_m: 1.0,
        deck_clearance_m: 10.0,
        approach_elev_m: 10.0,
        deck_levels: 1,
        deck_layer: 1,
        lower_decks: Vec::new(),
        carried_way_ids: Vec::new(),
        has_central_promenade: false,
        cable_count: 0,
        tower_fractions: Vec::new(),
        tower_height_m: 0.0,
        tower_width_m: 0.0,
        cable_sag_m: 0.0,
        ground_profile_m: vec![10.0, 0.0, 0.0, 0.0, 10.0],
        slab: None,
    }
}

#[test]
fn a_way_left_beside_a_structure_joins_its_deck() {
    let bridge = structure();
    // A footway along the bridge's north edge, half on its deck and half beyond it.
    let path = way(
        "p",
        RoadClass::Pedestrian,
        &[(20.0, 6.0), (50.0, 6.0), (80.0, 6.0)],
        &[4.0, 0.0, 4.0],
    );
    let (roads, decks) = carrier_decks(vec![path], std::slice::from_ref(&bridge));
    assert_eq!(decks.len(), 1);
    let slab = decks[0].slab.as_ref().expect("a slab deck");
    assert_eq!(
        slab.abutting.len(),
        1,
        "the slab knows the deck it butts against"
    );
    let surface = crate::bridge_mesh::deck_surface_elevation_m(&bridge, 0.5).expect("a deck");
    let mid = roads[0].elev_m[roads[0].elev_m.len() / 2];
    assert!(
        (mid - surface).abs() < 0.02,
        "the footway rides the bridge's deck surface {surface}, got {mid}"
    );
    let mesh = generate_bridges_mesh(&decks, ORIGIN);
    let top = slab_top(&mesh);
    assert!(
        !top.is_empty(),
        "the part beyond the bridge's edge is decked"
    );
    for v in top.iter().flat_map(|t| t.0) {
        assert!(-v.z > 6.0 - 0.05, "slab overlaps the bridge deck at {v:?}");
    }
    let layout = tile_layout(&decks[0]);
    for (a, b) in parapet_runs(&layout, &boundary(&layout)) {
        assert!(
            a.lerp(b, 0.5).y > 6.5,
            "parapet between the bridge deck and the way joined to it"
        );
    }
}
