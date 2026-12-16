use super::*;

#[test]
fn neighbourhood_wraps_longitude_but_never_crosses_a_pole_or_duplicates() {
    let edge = Geodetic::from_degrees(85.05, -179., 0.);
    let tiles = nearby(&edge, 10);
    assert_eq!(tiles.len(), 2);
    assert!(tiles.iter().all(|t| t.y == 0));
    let seam = Geodetic::from_degrees(1., -179.999, 0.);
    let tiles = nearby(&seam, 10);
    assert_eq!(tiles.len(), 4);
    assert_eq!(tiles.last().unwrap().x, 0);
    assert_eq!(tiles[2].x, 1023);
    assert_eq!(nearby(&seam, 0).len(), 1);
    assert_eq!(nearby(&seam, 1).len(), 4);
    assert!(nearby(&Geodetic::from_degrees(90., 0., 0.), 14).is_empty());
}

#[test]
fn warming_uses_only_spare_capacity_after_geometry_and_the_late_reserve() {
    use crate::{LandmarkBudget, SceneryBudget, SceneryPools};
    let budget = SceneryBudget {
        resident_bytes: 500,
        reserved_bytes: 100,
        upload_bytes: 370,
        late_upload_reserve: 40,
        adaptive_drapes: false,
    };
    let pools = SceneryPools {
        meshes: 90,
        ..Default::default()
    };
    let plan = budget.plan(pools, LandmarkBudget::UNLIMITED, 30, 0, true, 0);
    let sites = LandmarkStats {
        resident_bytes: 40,
        upload_bytes: 30,
        ..Default::default()
    };
    assert!(fits(&plan, sites, 270));
    assert!(!fits(&plan, sites, 271));
    assert!(!fits(
        &plan,
        LandmarkStats {
            upload_bytes: 31,
            ..sites
        },
        270
    ));
    assert!(!fits(
        &plan,
        LandmarkStats {
            resident_bytes: 41,
            ..sites
        },
        270
    ));
    assert!(!fits(
        &plan,
        LandmarkStats {
            resident_bytes: u64::MAX,
            ..sites
        },
        1
    ));
}
