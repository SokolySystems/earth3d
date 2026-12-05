use super::*;
use earth3d_core::BridgeMaterial;

pub(super) fn stone_suspension() -> BridgeSpec {
    BridgeSpec {
        id: "test-bk".to_string(),
        name: "Stone suspension fixture".to_string(),
        style: BridgeStyle::MasonrySuspension,
        material: BridgeMaterial::Stone,
        centerline: vec![
            LonLat {
                lon: 10.00091,
                lat: -0.0027,
            },
            LonLat {
                lon: 10.00614,
                lat: -0.0079,
            },
            LonLat {
                lon: 10.011522,
                lat: -0.0134,
            },
        ],
        tower_coords: vec![
            LonLat {
                lon: 10.0047,
                lat: -0.0065,
            },
            LonLat {
                lon: 10.007959,
                lat: -0.0098,
            },
        ],
        anchorage_coords: vec![],
        deck_width_m: 26.0,
        deck_thickness_m: 5.2,
        deck_clearance_m: 41.0,
        approach_elev_m: 14.0,
        deck_levels: 1,
        deck_layer: 0,
        lower_decks: Vec::new(),
        carried_way_ids: Vec::new(),
        has_central_promenade: true,
        cable_count: 4,
        tower_fractions: vec![0.34, 0.66],
        tower_height_m: 84.3,
        tower_width_m: 42.5,
        cable_sag_m: 45.0,
        ground_profile_m: Vec::new(),
        slab: None,
    }
}

#[test]
fn generates_valid_masonry_suspension_bridge() {
    let mesh = generate_bridges_mesh(&[stone_suspension()], (10.0, 0.0, 0.0));
    assert!(!mesh.positions.is_empty());
    assert!(!mesh.indices.is_empty());
    let max_y = mesh.positions.iter().map(|p| p[1]).fold(0.0_f32, f32::max);
    assert!(max_y >= 80.0, "expected tower >= 80m, got {max_y}");
    assert!(mesh.colors.iter().any(|c| c[3] == BRIDGE_DECK_ALPHA));
    assert!(mesh.colors.iter().any(|c| c[3] == BRIDGE_STRUCT_ALPHA));
}

/// Towers, cables and trusses span a straight axis; their mesh is pinned so work on decks that
/// follow their ways cannot move it.
#[test]
fn a_suspension_bridge_mesh_keeps_its_vertex_count_and_extent() {
    let mesh = generate_bridges_mesh(&[stone_suspension()], (10.0, 0.0, 0.0));
    assert_eq!((mesh.positions.len(), mesh.indices.len()), (24464, 36696));
    let expected: [(f32, f32); 3] = [
        (92.14286, 1291.907),
        (-4.5, 89.50001),
        (289.27808, 1490.8416),
    ];
    for (axis, (lo, hi)) in expected.into_iter().enumerate() {
        let along = || mesh.positions.iter().map(|p| p[axis]);
        let (min, max) = (
            along().fold(f32::INFINITY, f32::min),
            along().fold(f32::NEG_INFINITY, f32::max),
        );
        assert!(
            (min - lo).abs() < 1e-2 && (max - hi).abs() < 1e-2,
            "axis {axis}: {min}..{max}"
        );
    }
}

const DECK_Y: f32 = 38.0;

fn tower_mesh(style: BridgeStyle, deck_w: f32, tower_w: f32, top: f32) -> BuildingMesh {
    let mut br = stone_suspension();
    br.style = style;
    br.deck_width_m = deck_w;
    br.tower_width_m = tower_w;
    br.tower_height_m = top;
    br.tower_coords.clear();
    br.tower_fractions = vec![0.5];
    br.approach_elev_m = 14.0;
    let samples: Vec<DeckSample> = (0..=10)
        .map(|i| DeckSample {
            pos: Vec3::new(-100.0 + 20.0 * (i as f32), DECK_Y, 0.0),
            right: Vec3::Z,
            s_m: 20.0 * (i as f32),
        })
        .collect();
    let mut mesh = BuildingMesh::default();
    let rgba = [150, 140, 120, BRIDGE_STRUCT_ALPHA];
    towers::append_bridge_towers(&br, &samples, (0.0, 0.0, 0.0), rgba, 0, &mut mesh);
    mesh
}

/// Hit test for a ray running along the bridge axis at lateral offset `r` and height `y`.
fn axis_hit(mesh: &BuildingMesh, r: f32, y: f32) -> bool {
    raycast::first_hit(mesh, Vec3::new(-100.0, y, r), Vec3::X).is_some()
}

fn assert_deck_corridor_open(mesh: &BuildingMesh, offsets: &[f32]) {
    for &r in offsets {
        for dy in [1.0, 3.0, 5.0] {
            assert!(
                !axis_hit(mesh, r, DECK_Y + dy),
                "tower blocks r={r} dy={dy}"
            );
        }
    }
}

#[test]
fn gothic_tower_has_open_portals_and_pointed_crowns() {
    let mesh = tower_mesh(BridgeStyle::MasonrySuspension, 26.0, 42.5, 84.3);
    assert_deck_corridor_open(&mesh, &[0.0, -8.5, 8.5, -12.0, 12.0, 3.5, -3.5]);
    assert!(
        axis_hit(&mesh, 0.0, DECK_Y + 30.0),
        "central pier mass above the notch"
    );
    assert!(axis_hit(&mesh, 19.0, DECK_Y + 5.0), "outer piers are solid");
    assert!(
        axis_hit(&mesh, 0.0, DECK_Y - 8.0),
        "base below the roadway is solid"
    );
    assert!(
        !axis_hit(&mesh, 8.5, DECK_Y + 25.0),
        "pointed arch is open on its axis well above the springing"
    );
    assert!(
        axis_hit(&mesh, 8.5 + 4.0, 69.0),
        "pointed crown narrows: off-axis point near the apex is masonry"
    );
    assert!(
        !axis_hit(&mesh, 8.5 + 4.0, DECK_Y + 14.0),
        "arch is full width just above the springing"
    );
}

#[test]
fn lattice_tower_leaves_the_roadway_clear_and_braces_above() {
    let mesh = tower_mesh(BridgeStyle::SteelSuspension, 36.0, 42.0, 94.0);
    assert_deck_corridor_open(&mesh, &[0.0, -10.0, 10.0, -17.0, 17.0]);
    assert!(axis_hit(&mesh, 18.8, DECK_Y + 5.0), "legs flank the deck");
    assert!(axis_hit(&mesh, 0.0, 94.0), "top strut spans the legs");
}

#[test]
fn anchorage_carries_pilasters_and_recessed_niches() {
    let mut br = stone_suspension();
    br.anchorage_coords = vec![LonLat {
        lon: 10.00091,
        lat: -0.0027,
    }];
    let mesh = generate_bridges_mesh(&[br], (10.0, 0.0, 0.0));
    let dark = mesh
        .colors
        .iter()
        .filter(|c| c[3] == BRIDGE_STRUCT_ALPHA && c[0] < 110)
        .count();
    assert!(dark > 0, "niche panels use a darker stone shade");
}

#[test]
fn stacked_bridge_hangs_a_lower_deck_inside_the_same_truss() {
    let mut br = stone_suspension();
    br.has_central_promenade = false;
    br.deck_levels = 2;
    br.deck_layer = 2;
    br.lower_decks = vec![earth3d_core::LowerDeck {
        layer: 1,
        width_m: 20.0,
        drop_m: 7.0,
    }];
    let mesh = generate_bridges_mesh(std::slice::from_ref(&br), (10.0, 0.0, 0.0));
    let deck_y: Vec<f32> = mesh
        .positions
        .iter()
        .zip(&mesh.colors)
        .filter(|(_, c)| c[3] == BRIDGE_DECK_ALPHA)
        .map(|(p, _)| p[1])
        .collect();
    let top = deck_y.iter().copied().fold(f32::MIN, f32::max);
    assert!((top - br.deck_clearance_m).abs() < 0.5, "main deck {top}");
    assert!(
        deck_y.iter().any(|y| (y - (top - 7.0)).abs() < 0.5),
        "no roadway 7 m below the main deck"
    );
    // The lower roadway runs the whole structure, 7 m under the main deck from abutment to
    // abutment, at the same heights the road ribbons are seated on.
    let lowest = deck_y.iter().copied().fold(f32::MAX, f32::min);
    assert!(
        (lowest - (br.approach_elev_m - 7.0)).abs() < 0.5,
        "lower deck ends at {lowest}"
    );
    for frac in [0.0_f32, 0.2, 0.5, 0.9] {
        let main = deck_surface_elevation_m(&br, frac).expect("meshed span");
        let lower = main - br.deck_drop_for_level(1);
        assert!(
            deck_y.iter().any(|y| (y - lower).abs() < 0.6),
            "no lower slab at {lower} ({frac} along)"
        );
    }
    let lowest_struct = mesh
        .positions
        .iter()
        .zip(&mesh.colors)
        .filter(|(p, c)| c[3] == BRIDGE_STRUCT_ALPHA && p[1] > top - 20.0)
        .map(|(p, _)| p[1])
        .fold(f32::MAX, f32::min);
    assert!(
        lowest_struct < top - 7.0 - 1.4,
        "truss chord {lowest_struct} above the lower deck"
    );
}
