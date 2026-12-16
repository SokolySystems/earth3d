use super::*;

const LIMIT: SceneryBudget = SceneryBudget {
    resident_bytes: 500,
    upload_bytes: 180,
    reserved_bytes: 20,
    late_upload_reserve: 10,
    adaptive_drapes: true,
};

#[test]
fn protected_pools_and_late_writes_spend_the_allowance_before_landmarks() {
    let pools = SceneryPools {
        meshes: 100,
        vectors: 200,
        targets: 40,
        imagery: 30,
        ..Default::default()
    };
    let limit = LandmarkBudget {
        triangles: 32,
        draws: 8,
        ..LandmarkBudget::UNLIMITED
    };
    let mono = LIMIT.plan(pools, limit, 50, 0, false, 0);
    assert_eq!(mono.admitted.resident_bytes, 110);
    assert_eq!(mono.admitted.upload_bytes, 120);
    assert_eq!(mono.admitted.triangles, 32);
    assert_eq!(mono.admitted.draws, 8);
    let stereo = LIMIT.plan(pools, limit, 50, 0, true, 0);
    assert_eq!(stereo.admitted.upload_bytes, 80);
    let burst = LIMIT.plan(pools, limit, 50, 100, true, 0);
    assert_eq!(burst.admitted.upload_bytes, 30);
}

#[test]
fn pressure_never_wraps_or_expands_explicit_limits() {
    let pools = SceneryPools {
        meshes: u64::MAX,
        targets: 40,
        ..Default::default()
    };
    let plan = LIMIT.plan(pools, LandmarkBudget::UNLIMITED, u64::MAX, 0, true, 0);
    assert_eq!(plan.admitted.resident_bytes, 0);
    assert_eq!(plan.admitted.upload_bytes, 0);
    let none = LIMIT.plan(
        SceneryPools::default(),
        LandmarkBudget::default(),
        0,
        0,
        false,
        0,
    );
    assert_eq!(none.admitted, LandmarkBudget::default());
}
