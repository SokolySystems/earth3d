use super::*;
use crate::bridge_mesh::BRIDGE_DECK_ALPHA;
use crate::bridge_mesh::raycast::first_hit;
use earth3d_core::{LonLat, TunnelStyle};

fn twin_bore_portal(bores: u8) -> TunnelPortalSpec {
    TunnelPortalSpec {
        id: "fixture".to_string(),
        name: "Twin-bore fixture".to_string(),
        style: TunnelStyle::RiverTunnelPortal,
        portal_coord: LonLat {
            lon: 19.999121,
            lat: 0.00027,
        },
        heading_deg: 162.0,
        width_m: 26.0,
        height_m: 9.5,
        bore_count: bores,
        bores: Vec::new(),
        approach_len_m: 60.0,
        approach_path: Vec::new(),
        ground_elev_m: 3.0,
        ground_rise_m: 0.0,
        vent_tower_coord: Some(LonLat {
            lon: 20.00091,
            lat: -0.0121,
        }),
        vent_tower_height_m: 36.0,
    }
}

const ORIGIN: (f64, f64, f64) = (20.0, 0.0, 0.0);

fn portal_frame(tp: &TunnelPortalSpec) -> (Vec3, Vec3, Vec3) {
    let enu = geodetic_to_enu(tp.portal_coord.lon, tp.portal_coord.lat, ORIGIN.2, ORIGIN);
    let rad = tp.heading_deg.to_radians();
    let fwd = Vec3::new(rad.sin(), 0.0, -rad.cos());
    (
        Vec3::new(enu[0] as f32, tp.ground_elev_m, -(enu[1] as f32)),
        fwd,
        fwd.cross(Vec3::Y),
    )
}

#[test]
fn bore_alpha_and_road_are_emitted() {
    let mesh = generate_tunnels_mesh(&[twin_bore_portal(2)], ORIGIN);
    assert!(mesh.colors.iter().any(|c| c[3] == TUNNEL_BORE_ALPHA));
    assert!(mesh.colors.iter().any(|c| c[3] == BRIDGE_DECK_ALPHA));
}

#[test]
fn each_bore_is_open_and_the_median_is_solid() {
    let tp = twin_bore_portal(2);
    let mesh = generate_tunnels_mesh(std::slice::from_ref(&tp), ORIGIN);
    let (portal, fwd, right) = portal_frame(&tp);
    let floor =
        portal::portal_levels(0.0, tp.ground_rise_m, tp.height_m, tp.approach_len_m).mouth_y;
    let eye = |r: f32, y: f32| portal + right * r + Vec3::Y * (floor + y) - fwd * 6.0;
    for r in [-tp.width_m * 0.25, tp.width_m * 0.25] {
        let hit = first_hit(&mesh, eye(r, 2.0), fwd);
        assert_eq!(hit.map(|h| h.1), Some(TUNNEL_BORE_ALPHA), "bore at r={r}");
    }
    let (t, alpha) = first_hit(&mesh, eye(0.0, 2.0), fwd).expect("median wall");
    assert_eq!(alpha, TUNNEL_STRUCT_ALPHA);
    assert!(
        (t - 6.0).abs() < 0.2,
        "median face should sit at the portal plane, got {t}"
    );
}

fn wall_top_above_grade(tp: &TunnelPortalSpec, f: f32) -> Option<f32> {
    let mesh = generate_tunnels_mesh(std::slice::from_ref(tp), ORIGIN);
    let (portal, fwd, right) = portal_frame(tp);
    let o = portal + right * (tp.width_m * 0.5 + 0.8) + Vec3::Y * 40.0 + fwd * f;
    first_hit(&mesh, o, -Vec3::Y).map(|(t, _)| o.y - t - tp.ground_elev_m)
}

#[test]
fn at_grade_mouth_with_a_full_ramp_has_only_parapet_walls() {
    // A 7 m bore needs 7.2 m of cut, which the 60 m ramp reaches within the grade cap.
    let mut tp = twin_bore_portal(2);
    tp.height_m = 7.0;
    for f in [-2.0, -tp.approach_len_m * 0.5, -tp.approach_len_m + 2.0] {
        let top = wall_top_above_grade(&tp, f).expect("wall");
        assert!(top <= 1.6, "wall at {f} stands {top} m above grade");
    }
}

#[test]
fn cutting_walls_follow_the_hillside_and_never_exceed_a_parapet_above_it() {
    let mut tp = twin_bore_portal(2);
    tp.ground_rise_m = 6.0;
    let len = tp.approach_len_m;
    for k in 0..=4 {
        let along = -2.0 - (len - 4.0) * (k as f32) / 4.0;
        let hill = tp.ground_rise_m * (1.0 + along / len).clamp(0.0, 1.0);
        let top = wall_top_above_grade(&tp, along).expect("wall");
        assert!(
            top <= hill + 1.5 && top >= hill,
            "wall at {along} is {top} m, hillside {hill} m"
        );
    }
}

#[test]
fn nothing_hovers_above_the_headwall_crown() {
    let tp = twin_bore_portal(2);
    let mesh = generate_tunnels_mesh(std::slice::from_ref(&tp), ORIGIN);
    let (portal, _, _) = portal_frame(&tp);
    let vent = tp.vent_tower_coord.expect("fixture has a vent tower");
    let tower = geodetic_to_enu(vent.lon, vent.lat, ORIGIN.2, ORIGIN);
    let tower_xz = Vec3::new(tower[0] as f32, 0.0, -(tower[1] as f32));
    let max_portal_y = mesh
        .positions
        .iter()
        .filter(|p| (Vec3::new(p[0], 0.0, p[2]) - tower_xz).length() > 40.0)
        .map(|p| p[1])
        .fold(f32::MIN, f32::max);
    assert!(
        max_portal_y < portal.y + tp.height_m + 5.0,
        "crown at {max_portal_y}"
    );
}

#[test]
fn backing_and_wing_walls_stay_compact() {
    let mut tp = twin_bore_portal(2);
    tp.approach_len_m = 150.0;
    tp.vent_tower_coord = None;
    let mesh = generate_tunnels_mesh(std::slice::from_ref(&tp), ORIGIN);
    let (portal, fwd, right) = portal_frame(&tp);
    let (mut behind, mut ahead, mut side) = (0.0_f32, 0.0_f32, 0.0_f32);
    for p in &mesh.positions {
        let rel = Vec3::new(p[0], 0.0, p[2]) - Vec3::new(portal.x, 0.0, portal.z);
        behind = behind.max(rel.dot(fwd));
        ahead = ahead.max(-rel.dot(fwd));
        side = side.max(rel.dot(right).abs());
    }
    assert!(behind <= 12.0, "backing runs {behind} m behind the face");
    assert!(ahead <= 60.5, "approach runs {ahead} m");
    assert!(side <= tp.width_m * 0.5 + 4.0, "spread {side} m");
}

/// Highest portal vertex (vent tower excluded) and highest bore vertex above `grade`.
fn heights_above_grade(tp: &TunnelPortalSpec) -> (f32, f32) {
    let mut tp = tp.clone();
    tp.vent_tower_coord = None;
    let mesh = generate_tunnels_mesh(std::slice::from_ref(&tp), ORIGIN);
    let grade = tp.ground_elev_m + tp.ground_rise_m.max(0.0);
    let top = |bore: bool| {
        mesh.positions
            .iter()
            .zip(&mesh.colors)
            .filter(|(_, c)| !bore || c[3] == TUNNEL_BORE_ALPHA)
            .map(|(p, _)| p[1] - grade)
            .fold(f32::MIN, f32::max)
    };
    (top(false), top(true))
}

#[test]
fn headwall_on_a_long_approach_never_stands_more_than_a_parapet_above_the_ground() {
    for (rise, height) in [(0.0, 7.0), (0.0, 6.0), (3.0, 9.5), (14.0, 7.0)] {
        let mut tp = twin_bore_portal(2);
        tp.ground_rise_m = rise;
        tp.height_m = height;
        tp.approach_len_m = 60.0;
        let (top, crown) = heights_above_grade(&tp);
        assert!(
            top <= 1.5,
            "rise {rise}: masonry {top} m above the ground at the headwall"
        );
        assert!(
            crown <= top - SPANDREL_FLOOR_M,
            "rise {rise}: bore crown {crown} m not below the headwall top {top} m"
        );
        let lv = portal::portal_levels(tp.ground_elev_m, rise, height, 60.0);
        assert!(
            lv.mouth_y <= lv.outer_y,
            "rise {rise}: road climbs into the mouth"
        );
    }
}

/// Least masonry left over a bore crown.
const SPANDREL_FLOOR_M: f32 = 1.0;

#[test]
fn road_tunnel_bores_on_their_usual_approaches_keep_the_headwall_at_parapet_height() {
    // A 9 m bore on a full-length approach and a 7 m bore on one trimmed at a cross street.
    for (bore_h, len) in [(9.0, 60.0), (7.0, 45.0)] {
        let lv = portal::portal_levels(0.0, 0.0, bore_h, len);
        let above = lv.top_y - lv.grade_y;
        assert!(above <= 1.5, "{bore_h} m bore on {len} m stands {above} m");
    }
}

#[test]
fn short_approach_ramps_no_steeper_than_the_grade_cap_and_shows_more_headwall() {
    let mut tp = twin_bore_portal(2);
    tp.height_m = 7.0;
    tp.approach_len_m = 10.0;
    let lv = portal::portal_levels(tp.ground_elev_m, 0.0, 7.0, 10.0);
    let drop = lv.outer_y - lv.mouth_y;
    assert!(
        drop <= portal::MAX_APPROACH_GRADE * 10.0 + 1e-4,
        "drop {drop} m over a 10 m ramp"
    );
    assert!(
        (lv.top_y - (lv.mouth_y + 7.0 + 1.2)).abs() < 1e-4,
        "top {}",
        lv.top_y
    );
    let (top, crown) = heights_above_grade(&tp);
    assert!(
        top > 1.5,
        "a short ramp leaves the headwall standing, got {top}"
    );
    assert!(crown <= top - SPANDREL_FLOOR_M);
    let long = portal::portal_levels(tp.ground_elev_m, 0.0, 7.0, 60.0);
    assert!(lv.top_y > long.top_y);
    let near = wall_top_above_grade(&tp, -0.5).expect("wall at the mouth");
    let far = wall_top_above_grade(&tp, -9.5).expect("wall at the street");
    assert!(near > far && far <= 1.6, "wing walls taper {near} -> {far}");
}

#[test]
fn flat_ground_portal_sinks_its_approach_so_the_bore_is_below_grade() {
    let mut tp = twin_bore_portal(2);
    tp.height_m = 7.0;
    let lv = portal::portal_levels(tp.ground_elev_m, 0.0, tp.height_m, tp.approach_len_m);
    assert!(
        (lv.top_y - (lv.grade_y + 1.0)).abs() < 1e-4,
        "top {} grade {}",
        lv.top_y,
        lv.grade_y
    );
    assert!(lv.mouth_y + tp.height_m < lv.grade_y, "crown above grade");
    let mesh = generate_tunnels_mesh(std::slice::from_ref(&tp), ORIGIN);
    let road: Vec<f32> = mesh
        .positions
        .iter()
        .zip(&mesh.colors)
        .filter(|(_, c)| c[3] == BRIDGE_DECK_ALPHA)
        .map(|(p, _)| p[1])
        .collect();
    let (lo, hi) = road
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), &y| (a.min(y), b.max(y)));
    assert!(
        (hi - (tp.ground_elev_m + 0.22)).abs() < 0.01,
        "outer end {hi}"
    );
    assert!((lo - (lv.mouth_y + 0.22)).abs() < 0.01, "mouth end {lo}");
}

#[test]
fn hillside_portal_keeps_the_road_at_street_grade() {
    let lv = portal::portal_levels(3.0, 12.0, 7.0, 60.0);
    assert!((lv.mouth_y - 3.0).abs() < 1e-4);
    assert!((lv.top_y - 16.0).abs() < 1e-4);
}

/// Floor quads of `mesh` as `(street-end centre, mouth-end centre)`, in emission order.
fn floor_stretches(mesh: &BuildingMesh) -> Vec<(Vec3, Vec3)> {
    let floor: Vec<usize> = (0..mesh.positions.len())
        .filter(|&i| mesh.colors[i][3] == BRIDGE_DECK_ALPHA)
        .collect();
    floor
        .chunks(4)
        .map(|q| {
            let p = |k: usize| Vec3::from(mesh.positions[q[k]]);
            ((p(0) + p(1)) * 0.5, (p(2) + p(3)) * 0.5)
        })
        .collect()
}

#[test]
fn a_routed_approach_bends_with_its_path_and_sinks_evenly_to_the_mouth() {
    let mut tp = twin_bore_portal(1);
    tp.width_m = 9.0;
    tp.heading_deg = 90.0;
    let m_per_deg = 111_320.0;
    let west = |east_m: f64, north_m: f64| LonLat {
        lon: tp.portal_coord.lon + east_m / m_per_deg,
        lat: tp.portal_coord.lat + north_m / 110_574.0,
    };
    // 20 m straight out of the mouth, then 30 m veering north.
    tp.approach_path = vec![west(0.0, 0.0), west(-20.0, 0.0), west(-46.0, 15.0)];
    tp.approach_len_m = 50.0;
    let mesh = generate_tunnels_mesh(std::slice::from_ref(&tp), ORIGIN);
    let stretches = floor_stretches(&mesh);
    assert_eq!(stretches.len(), 2, "one floor quad per straight stretch");
    let (portal, _, _) = portal_frame(&tp);
    let (outer, bend) = stretches[0];
    let (bend_again, mouth) = stretches[1];
    assert!(
        bend.distance(bend_again) < 0.05,
        "stretches join end to end"
    );
    assert!((mouth.x - portal.x).abs() < 0.05 && (mouth.z - portal.z).abs() < 0.05);
    assert!((outer.x - (portal.x - 46.0)).abs() < 0.3 && (outer.z - (portal.z - 15.0)).abs() < 0.3);
    // The floor falls at one grade along the whole path, not per stretch.
    let grade = |a: Vec3, b: Vec3| (a.y - b.y) / Vec3::new(a.x - b.x, 0.0, a.z - b.z).length();
    let (g0, g1) = (grade(outer, bend), grade(bend, mouth));
    assert!(g0 > 0.02 && (g0 - g1).abs() < 1e-3, "{g0} vs {g1}");
    assert!(g0 <= portal::MAX_APPROACH_GRADE + 1e-3);

    // The straight portal of the same length is a single stretch along the axis.
    tp.approach_path.clear();
    let straight = floor_stretches(&generate_tunnels_mesh(std::slice::from_ref(&tp), ORIGIN));
    assert_eq!(straight.len(), 1);
    assert!((straight[0].0.z - portal.z).abs() < 0.05);
}
