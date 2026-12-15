use super::*;
use std::{sync::mpsc, thread};

#[test]
fn changing_limits_preserves_debt_and_bounds_idle_credit() {
    let mut s = State::default();
    let t = Instant::now();
    s.set(NonZeroU64::new(62_500), t);
    assert_eq!(s.claim(1 << 20, t), Ok(3907));
    assert!(s.claim(1, t).is_err());
    s.set(NonZeroU64::new(625_000), t);
    assert!(s.claim(1, t).is_err());
    let t = t + Duration::from_millis(20);
    assert_eq!(s.claim(1 << 20, t), Ok(12500));
    s.set(NonZeroU64::new(1), t);
    assert_eq!(
        s.claim(1, t + Duration::from_millis(999)),
        Err(Duration::from_millis(1))
    );
    assert_eq!(s.claim(1, t + Duration::from_secs(1)), Ok(1));
    s.set(NonZeroU64::new(u64::MAX), t + Duration::from_secs(2));
    assert_eq!(s.claim(1 << 20, t + Duration::from_secs(20)), Ok(16384));
}

#[test]
fn short_reads_refund_credit_to_another_reader_and_the_ceiling_survives_changes() {
    let lib =
        Library::new(".".as_ref(), ".".as_ref()).with_download_limit(NonZeroU64::new(128).unwrap());
    let budget = lib.download_bandwidth();
    let peer = lib.download_bandwidth();
    peer.set_background_limit(NonZeroU64::new(256));
    assert_eq!(budget.limit(), NonZeroU64::new(128));
    let mut buf = [0; 128];
    assert_eq!(budget.pace(&[0; 3][..], None).read(&mut buf).unwrap(), 3);
    assert_eq!(peer.pace(&[0; 5][..], None).read(&mut buf).unwrap(), 5);
    assert!(budget.wait_time().is_zero());
    peer.set_background_limit(NonZeroU64::new(1));
    assert_eq!(budget.limit(), NonZeroU64::new(1));
    peer.set_background_limit(None);
    assert_eq!(budget.limit(), NonZeroU64::new(128));
}

#[test]
fn an_active_reader_obeys_live_cancellation_close_or_removal_of_a_limit() {
    for action in 0..3 {
        let budget = DownloadBandwidth::default();
        budget.set_background_limit(NonZeroU64::new(1));
        let stop = AtomicBool::new(false);
        let (tx, rx) = mpsc::channel();
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let mut input = budget.pace(&[7; 3][..], Some(&stop));
                let mut data = [0; 3];
                assert_eq!(input.read(&mut data).unwrap(), 1);
                tx.send(()).unwrap();
                let result = input.read_exact(&mut data[1..]);
                tx.send(()).unwrap();
                result.map(|()| data)
            });
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            match action {
                0 => stop.store(true, Ordering::Release),
                1 => budget.close(),
                _ => budget.set_background_limit(None),
            }
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let read = worker.join().unwrap();
            if action == 2 {
                assert_eq!(read.unwrap(), [7; 3]);
            } else {
                assert!(read.is_err());
            }
        });
    }
}
