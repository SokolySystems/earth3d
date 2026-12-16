use super::*;
use crate::LandmarkBudget;

const CAP: SceneryBudget = SceneryBudget {
    resident_bytes: 64 << 20,
    reserved_bytes: 8 << 20,
    upload_bytes: 1 << 20,
    late_upload_reserve: 0,
    adaptive_drapes: true,
};

fn plan() -> SceneryStats {
    let pools = SceneryPools {
        drapes: 30 << 20,
        drape_edge: 1024,
        targets: 12 << 20,
        ..Default::default()
    };
    CAP.plan(pools, LandmarkBudget::UNLIMITED, 0, 0, true, 0)
}

#[test]
fn one_mip_chain_and_host_reserve_take_priority_without_double_charging() {
    let policy = Shared {
        maximum: 16 << 20,
        reads: 2 << 20,
    };
    let frame = plan();
    assert_eq!(frame.pools.drape_reserve(), 5_592_405);
    assert_eq!(policy.capacity(CAP, frame, 0), (12 << 20) - 5_592_405);
    let mut host = CAP;
    host.reserved_bytes = 12 << 20;
    assert_eq!(policy.capacity(host, frame, 0), (8 << 20) - 5_592_405);
    host.adaptive_drapes = false;
    assert_eq!(policy.capacity(host, frame, 0), 8 << 20);
    host.reserved_bytes = u64::MAX;
    assert_eq!(policy.capacity(host, frame, 0), 0);
    host.reserved_bytes = 0;
    assert_eq!(policy.capacity(host, frame, 0), 16 << 20);
}

#[test]
fn no_terrain_means_no_texture_reserve_and_no_budget_means_no_cache() {
    let policy = Shared {
        maximum: 4096,
        reads: 0,
    };
    let pools = SceneryPools {
        drape_edge: 2048,
        ..Default::default()
    };
    assert_eq!(pools.drape_reserve(), 0);
    let (mut controller, _sender) = Controller::new();
    policy.prepare(&mut controller, Some(CAP), None);
    assert_eq!(controller.cache_limit(), 0);
    policy.prepare(&mut controller, Some(CAP), Some(plan()));
    assert_eq!(controller.cache_limit(), 4096);
    policy.prepare(&mut controller, None, Some(plan()));
    assert_eq!(controller.cache_limit(), 0);
}

#[test]
fn read_pool_and_landmarks_share_one_allowance_across_eyes() {
    let pools = plan().pools;
    let policy = Shared {
        maximum: u32::MAX,
        reads: 2 << 20,
    };
    for stereo in [false, true] {
        let frame = CAP.plan(pools, LandmarkBudget::UNLIMITED, 0, 0, stereo, policy.reads);
        assert_eq!(frame.resident_bytes, 52 << 20);
        assert_eq!(frame.admitted.resident_bytes, 12 << 20);
        assert_eq!(policy.capacity(CAP, frame, 0), (12 << 20) - 5_592_405);
    }
    let tight = CAP.plan(pools, LandmarkBudget::UNLIMITED, 0, 0, true, u32::MAX);
    assert_eq!(tight.admitted.resident_bytes, 0);
}

#[test]
fn potential_growth_limits_new_fills_but_actual_demand_reclaims_hot_bytes() {
    let frame = plan();
    let policy = Shared {
        maximum: 10 << 20,
        reads: 2 << 20,
    };
    let mut cap = CAP;
    assert_eq!(policy.capacity(cap, frame, 9 << 20), 9 << 20);
    assert_eq!(policy.capacity(cap, frame, 12 << 20), 10 << 20);
    cap.reserved_bytes = 16 << 20;
    assert_eq!(policy.capacity(cap, frame, 9 << 20), 4 << 20);
    assert_eq!(policy.capacity(cap, frame, 0), 0);
    cap.reserved_bytes = u64::MAX;
    assert_eq!(policy.capacity(cap, frame, 9 << 20), 0);
}

#[test]
fn preflight_respects_cache_ceiling_host_and_read_pool() {
    let shared = Shared {
        maximum: 4096,
        reads: 2048,
    };
    assert_eq!(shared.departure_limit(None), 0);
    assert_eq!(shared.departure_limit(Some(CAP)), 4096);
    let mut cap = CAP;
    cap.resident_bytes = cap.reserved_bytes + 3072;
    assert_eq!(shared.departure_limit(Some(cap)), 1024);
    cap.reserved_bytes = cap.resident_bytes;
    assert_eq!(shared.departure_limit(Some(cap)), 0);
}
