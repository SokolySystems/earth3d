use super::*;

#[test]
fn one_spike_is_ignored_and_recovery_requires_sustained_headroom() {
    let mut d = Drapes::new(2048);
    let ms = Duration::from_millis;
    d.adjust(ms(1), 750, 800, 0);
    d.adjust(ms(2), 750, 700, 0);
    d.adjust(ms(3), 750, 800, 0);
    assert_eq!(d.edge, 2048);
    d.adjust(ms(4), 750, 800, 0);
    assert_eq!(d.edge, 1024);
    d.adjust(ms(10), 900, 400, 0);
    d.adjust(ms(800), 899, 400, 0);
    d.adjust(ms(1001), 900, 400, 0);
    d.adjust(ms(2000), 900, 400, 0);
    assert_eq!(d.edge, 1024);
    d.adjust(ms(2001), 900, 400, 0);
    assert_eq!(d.edge, 2048);
}

#[test]
fn repeated_pressure_stops_at_the_map_floor() {
    let mut d = Drapes::new(512);
    for _ in 0..20 {
        d.adjust(Duration::ZERO, 0, 500, 0);
    }
    assert_eq!(d.edge, MIN_DRAPE_SIZE);
    assert_eq!(d.larger.len(), 1);
}

#[test]
fn near_limit_only_rising_pools_trade_resolution_for_the_next_texture() {
    let mut d = Drapes::new(2048);
    let ms = Duration::from_millis;
    for i in 0..10 {
        d.adjust(ms(i), 900, 850, 80);
    }
    assert_eq!(d.edge, 2048);
    d.adjust(ms(10), 900, 840, 80);
    assert_eq!(d.edge, 2048);
    d.adjust(ms(11), 900, 880, 80);
    assert_eq!(d.edge, 1024);
    d.adjust(ms(100), 1079, 300, 20);
    d.adjust(ms(1100), 1079, 300, 20);
    assert_eq!(d.edge, 1024);
    d.adjust(ms(1200), 1080, 300, 20);
    d.adjust(ms(2200), 1080, 300, 20);
    assert_eq!(d.edge, 2048);
}

#[test]
fn spare_room_and_independent_memory_cancel_the_pressure_sample() {
    let mut d = Drapes::new(2048);
    for (base, reserve) in [(880, 80), (800, 80), (870, 80), (890, 0), (900, 80)] {
        d.adjust(Duration::ZERO, 900, base, reserve);
    }
    assert_eq!(d.edge, 2048);
}

#[test]
fn timing_and_memory_share_one_tier_and_recovery_respects_both() {
    let mut d = Drapes::new(2048);
    let ms = Duration::from_millis;
    d.select(ms(0), Some((700, 800, 0)), false);
    d.select(ms(1), Some((700, 800, 0)), true);
    assert_eq!(d.edge, 1024);
    assert_eq!(d.larger.len(), 1);
    d.select(ms(2), Some((1000, 400, 0)), true);
    d.select(ms(2002), Some((1000, 400, 0)), true);
    assert_eq!(d.edge, 1024);
    d.select(ms(2003), Some((899, 400, 0)), false);
    d.select(ms(4003), Some((899, 400, 0)), false);
    assert_eq!(d.edge, 1024);
    d.select(ms(4004), Some((900, 400, 0)), false);
    d.select(ms(5004), Some((900, 400, 0)), false);
    assert_eq!(d.edge, 2048);
}

#[test]
fn timing_cap_works_independently_and_releases_without_a_residency_target() {
    let mut d = Drapes::new(2048);
    for i in 0..12 {
        d.select(Duration::from_secs(i), None, true);
        assert_eq!(d.edge, 1024);
        assert_eq!(d.larger.len(), 1);
    }
    d.select(Duration::from_secs(12), None, false);
    assert_eq!(d.edge, 2048);
    assert!(d.larger.is_empty());
}
