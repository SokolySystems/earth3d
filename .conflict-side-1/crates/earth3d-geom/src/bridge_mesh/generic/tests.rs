use earth3d_core::{BridgeMaterial, BridgeSpec, BridgeStyle, LonLat};
use glam::Vec3;

use super::*;
use crate::bridge_mesh::{BRIDGE_DECK_ALPHA, generate_bridges_mesh};

const ORIGIN: (f64, f64, f64) = (0.0, 0.0, 0.0);

fn spec(style: BridgeStyle, length_m: f64, profile: Vec<f32>, width: f32) -> BridgeSpec {
    let dlon = length_m / 111_320.0;
    BridgeSpec {
        id: "gen".to_string(),
        name: "Generic".to_string(),
        style,
        material: BridgeMaterial::Concrete,
        centerline: vec![
            LonLat { lon: 0.0, lat: 0.0 },
            LonLat {
                lon: dlon,
                lat: 0.0,
            },
        ],
        tower_coords: Vec::new(),
        anchorage_coords: Vec::new(),
        deck_width_m: width,
        deck_thickness_m: 2.8,
        deck_clearance_m: 13.5,
        approach_elev_m: 8.5,
        deck_levels: 1,
        deck_layer: 0,
        lower_decks: Vec::new(),
        carried_way_ids: Vec::new(),
        has_central_promenade: false,
        cable_count: 2,
        tower_fractions: Vec::new(),
        tower_height_m: 0.0,
        tower_width_m: 0.0,
        cable_sag_m: 0.0,
        ground_profile_m: profile,
        slab: None,
    }
}

fn channel(len: usize, bank: f32, bed: f32) -> Vec<f32> {
    (0..len)
        .map(|i| {
            let u = (i as f32) / ((len - 1) as f32);
            if (0.3..0.7).contains(&u) { bed } else { bank }
        })
        .collect()
}

fn plan_of(br: &BridgeSpec) -> Plan {
    let pts = [
        Vec3::ZERO,
        Vec3::new(br.centerline.len() as f32 * 0.0 + length(br), 0.0, 0.0),
    ];
    build_plan(br, &pts, 0.0).expect("plan")
}

fn length(br: &BridgeSpec) -> f32 {
    ((br.centerline[1].lon - br.centerline[0].lon) * 111_320.0) as f32
}

#[test]
fn deck_meets_ground_at_both_ends_and_never_buries() {
    let br = spec(BridgeStyle::Beam, 400.0, channel(30, 3.0, 0.0), 14.0);
    let plan = plan_of(&br);
    let first = plan.samples.first().expect("first");
    let last = plan.samples.last().expect("last");
    assert!(
        (first.pos.y - 3.35).abs() < 0.01,
        "start deck {}",
        first.pos.y
    );
    assert!((last.pos.y - 3.35).abs() < 0.01, "end deck {}", last.pos.y);
    for (s, g) in plan.samples.iter().zip(&plan.ground) {
        assert!(s.pos.y >= g + 0.29, "deck {} buried in ground {g}", s.pos.y);
    }
}

#[test]
fn deck_ramps_gently_and_clears_the_water() {
    let br = spec(BridgeStyle::Beam, 400.0, channel(30, 3.0, 0.0), 14.0);
    let plan = plan_of(&br);
    for w in plan.samples.windows(2) {
        let [a, b] = w else { continue };
        let grade = (b.pos.y - a.pos.y).abs() / (b.s_m - a.s_m);
        assert!(grade <= MAX_GRADE + 1e-3, "grade {grade}");
    }
    let mid = plan.sample_at(plan.total * 0.5);
    assert!(
        mid.pos.y >= 8.5,
        "mid-channel deck {} should clear water",
        mid.pos.y
    );
}

#[test]
fn piers_reach_below_the_terrain_they_stand_on() {
    let br = spec(BridgeStyle::Beam, 400.0, channel(30, 3.0, 0.0), 14.0);
    let plan = plan_of(&br);
    let mesh = generate_bridges_mesh(std::slice::from_ref(&br), ORIGIN);
    let spans = (plan.total / 38.0).ceil() as usize;
    let mut checked = 0;
    for k in 1..spans {
        let s = plan.total * (k as f32) / (spans as f32);
        let d = plan.sample_at(s);
        let ground = plan.ground_at(s);
        if d.pos.y - plan.thick - ground <= 4.5 {
            continue;
        }
        let low = mesh
            .positions
            .iter()
            .filter(|p| (p[0] - d.pos.x).abs() < 2.0 && (p[2] - d.pos.z).abs() < 3.0)
            .map(|p| p[1])
            .fold(f32::MAX, f32::min);
        assert!(
            low <= ground,
            "pier at s={s} bottoms at {low}, ground {ground}"
        );
        checked += 1;
    }
    assert!(checked >= 3, "expected several piers, checked {checked}");
}

#[test]
fn deck_has_kerbs_and_parapets_above_the_roadway() {
    let br = spec(BridgeStyle::Beam, 200.0, vec![5.0; 12], 14.0);
    let plan = plan_of(&br);
    let mesh = generate_bridges_mesh(std::slice::from_ref(&br), ORIGIN);
    let deck_y = plan.samples.get(5).expect("sample").pos.y;
    let max_y = mesh.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    assert!(max_y > deck_y + 0.9, "parapet top {max_y} vs deck {deck_y}");
    assert!(mesh.colors.iter().any(|c| c[3] == BRIDGE_DECK_ALPHA));
}

#[test]
fn cable_stayed_pylons_rise_well_above_the_deck() {
    let br = spec(
        BridgeStyle::CableStayed,
        900.0,
        channel(46, 2.0, -3.0),
        24.0,
    );
    let plan = plan_of(&br);
    let mesh = generate_bridges_mesh(std::slice::from_ref(&br), ORIGIN);
    let stations = stayed::pylon_stations(&plan);
    assert_eq!(stations.len(), 2, "wet-reach fallback brackets the channel");
    let p0 = stations[0];
    let deck = plan.sample_at(p0).pos.y;
    let top = mesh.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    assert!(top >= deck + 28.0, "pylon top {top} over deck {deck}");
    assert!(stations[1] - stations[0] > 120.0);
}

#[test]
fn mapped_single_pylon_is_used_instead_of_the_wet_reach_pair() {
    let mut br = spec(
        BridgeStyle::CableStayed,
        900.0,
        channel(46, 2.0, -3.0),
        24.0,
    );
    br.tower_fractions = vec![0.4];
    let plan = plan_of(&br);
    let stations = stayed::pylon_stations(&plan);
    assert_eq!(stations.len(), 1);
    assert!((stations[0] - 360.0).abs() < 1.0, "{stations:?}");
    let mesh = generate_bridges_mesh(std::slice::from_ref(&br), ORIGIN);
    let top = mesh.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    let deck = plan.sample_at(stations[0]).pos.y;
    assert!(
        top >= deck + 28.0,
        "single pylon rises: {top} vs deck {deck}"
    );
}

#[test]
fn gorge_arch_springs_from_the_slopes_and_clears_the_deck() {
    let profile: Vec<f32> = (0..30)
        .map(|i| {
            let u = (i as f32) / 29.0;
            60.0 - 4.0 * u * (1.0 - u) * 50.0
        })
        .collect();
    let br = spec(BridgeStyle::Arch, 300.0, profile, 12.0);
    let plan = plan_of(&br);
    let arch = arch::ArchSpan::from_plan(&plan).expect("gorge arch");
    assert!((arch.y(arch.s_a) - arch.g_a).abs() < 1e-3);
    assert!((arch.y(arch.s_b) - arch.g_b).abs() < 1e-3);
    let mid = 0.5 * (arch.s_a + arch.s_b);
    let soffit = plan.sample_at(mid).pos.y - plan.thick;
    assert!(
        arch.y(mid) + 0.8 <= soffit,
        "rib crown {} under soffit {soffit}",
        arch.y(mid)
    );
    let mesh = generate_bridges_mesh(std::slice::from_ref(&br), ORIGIN);
    let deepest = mesh.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
    assert!(
        deepest <= arch.g_a.min(arch.g_b),
        "ribs/piers must reach the slopes"
    );
}

#[test]
fn triangle_budget_stays_reasonable_for_a_kilometre_viaduct() {
    let br = spec(BridgeStyle::Beam, 1000.0, vec![4.0; 52], 16.0);
    let mesh = generate_bridges_mesh(&[br], ORIGIN);
    assert!(
        mesh.indices.len() / 3 < 20_000,
        "{} triangles",
        mesh.indices.len() / 3
    );
}

#[test]
fn water_corridor_sites_cover_the_channel_and_not_the_shores() {
    let br = spec(BridgeStyle::Beam, 900.0, channel(46, 2.0, -3.0), 24.0);
    let mut sites = Vec::new();
    crate::bridge_mesh::push_water_corridor_sites(&br, &mut sites);
    let metres = |lon: f64| lon * 111_320.0;
    assert!(!sites.is_empty());
    assert!(
        sites
            .iter()
            .all(|(p, _)| (0.3 * 900.0..=0.7 * 900.0).contains(&metres(p.lon))),
        "only the wet 30-70 percent of the span is cleared"
    );
}

/// A building `height_m` tall whose footprint, `side_m` wide, is centred mid-channel on the
/// line of [`spec`].
fn mid_channel(side_m: f64, height_m: f32) -> earth3d_core::BuildingRecord {
    use earth3d_core::{BuildingClass, FootprintPolygon, RoofShape, SourceTier};
    let (lon, d) = (450.0 / 111_320.0, 0.5 * side_m / 111_320.0);
    let corner = |e: f64, n: f64| LonLat {
        lon: lon + e * d,
        lat: n * d,
    };
    earth3d_core::BuildingRecord {
        id: format!("{side_m}x{height_m}"),
        parent_id: None,
        is_part: false,
        has_parts: false,
        tier: SourceTier::Tier0Landmark,
        source: "test".to_string(),
        footprint: FootprintPolygon {
            exterior: vec![
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
            ],
            interiors: Vec::new(),
        },
        height_m,
        min_height_m: 0.0,
        ground_elev_m: 0.0,
        skirt_depth_m: 1.0,
        num_floors: None,
        floor_height_m: 3.5,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.0,
        roof_direction_deg: None,
        roof_rgb: [128, 128, 128],
        facade_rgb: None,
        facade_style_id: 0,
        class: BuildingClass::Unknown,
        explicit_lod2: None,
    }
}

#[test]
fn a_building_wider_than_the_span_and_rising_past_its_deck_is_not_cleared_as_a_pier() {
    let br = spec(BridgeStyle::Beam, 900.0, channel(46, 2.0, -3.0), 24.0);
    let mut buildings = vec![
        mid_channel(8.0, 60.0),
        mid_channel(60.0, 8.0),
        mid_channel(60.0, 60.0),
    ];
    let removed = crate::bridge_mesh::suppress_buildings_overlapping_bridges(&mut buildings, &[br]);
    assert_eq!(removed, 2);
    let kept: Vec<&str> = buildings.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(kept, ["60x60"]);
}

#[test]
fn ingested_pylon_top_sets_the_drawn_pylon_height() {
    let mut br = spec(
        BridgeStyle::CableStayed,
        714.0,
        channel(37, 2.0, -3.0),
        29.0,
    );
    br.tower_fractions = vec![0.64];
    br.tower_height_m = 137.0;
    let mesh = generate_bridges_mesh(std::slice::from_ref(&br), ORIGIN);
    let top = mesh.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    assert!((top - 137.0).abs() < 0.5, "pylon top {top}");
}
