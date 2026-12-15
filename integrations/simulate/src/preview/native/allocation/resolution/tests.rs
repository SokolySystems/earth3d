use super::*;

#[test]
fn one_spike_is_ignored_and_recovery_requires_sustained_headroom() {
    let mut d = Drapes::new(2048);
    let ms = Duration::from_millis;
    d.adjust(ms(1), 750, 800);
    d.adjust(ms(2), 750, 700);
    d.adjust(ms(3), 750, 800);
    assert_eq!(d.edge, 2048);
    d.adjust(ms(4), 750, 800);
    assert_eq!(d.edge, 1024);
    d.adjust(ms(10), 900, 400);
    d.adjust(ms(800), 899, 400);
    d.adjust(ms(1001), 900, 400);
    d.adjust(ms(2000), 900, 400);
    assert_eq!(d.edge, 1024);
    d.adjust(ms(2001), 900, 400);
    assert_eq!(d.edge, 2048);
}

#[test]
fn repeated_pressure_stops_at_the_map_floor() {
    let mut d = Drapes::new(512);
    for _ in 0..20 {
        d.adjust(Duration::ZERO, 0, 500);
    }
    assert_eq!(d.edge, MIN_DRAPE_SIZE);
    assert_eq!(d.larger.len(), 1);
}
