use super::*;

#[test]
fn deadline_miss_preempts_recovery_and_a_user_limit_outlives_the_flight() {
    let library = Library::new(".".as_ref(), ".".as_ref())
        .with_download_limit(NonZeroU64::new(360_000).unwrap());
    let budget = library.download_bandwidth();
    let rate = || budget.limit().unwrap().get();
    let target = Duration::from_millis(20);
    let mut flight = FlightDownloads::new(&library, target);
    assert_eq!(rate(), 250_000);
    for _ in 0..25 {
        flight.update(target / 2, false);
    }
    assert_eq!(rate(), 360_000);
    flight.update(target + Duration::from_nanos(1), false);
    assert_eq!(rate(), 62_500);
    for _ in 0..24 {
        flight.update(target / 2, false);
    }
    assert_eq!(rate(), 62_500);
    flight.update(target, false);
    for _ in 0..24 {
        flight.update(target / 2, false);
    }
    assert_eq!(rate(), 62_500);
    flight.update(target / 2, false);
    assert_eq!(rate(), 125_000);
    drop(flight);
    assert_eq!(rate(), 360_000);
}
