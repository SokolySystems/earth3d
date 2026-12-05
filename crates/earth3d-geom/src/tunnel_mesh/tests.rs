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
        approach_len_m: 60.0,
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
    let eye = |r: f32, y: f32| portal + right * r + Vec3::Y * y - fwd * 6.0;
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
fn at_grade_mouth_has_only_parapet_walls() {
    let tp = twin_bore_portal(2);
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
