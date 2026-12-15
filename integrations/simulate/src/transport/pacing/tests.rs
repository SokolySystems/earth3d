use super::*;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

fn poll<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

fn limit() -> Option<SceneryBudget> {
    Some(SceneryBudget {
        resident_bytes: u64::MAX,
        reserved_bytes: 0,
        upload_bytes: 384,
        late_upload_reserve: 64,
        adaptive_drapes: false,
    })
}

fn payload(length: u64) -> ByteRange {
    ByteRange {
        offset: 100,
        length,
    }
}

#[test]
fn metadata_bypasses_and_cancelled_reads_cost_nothing() {
    let (mut c, s) = Controller::new(BuildingFormat::Mvt);
    let a = s.gate(100..200);
    let b = s.gate(100..500);
    assert!(poll(Box::pin(a.wait(payload(10))).as_mut()).is_ready());
    c.advance(limit(), 0);
    for offset in [0, 99, 200] {
        assert!(matches!(
            poll(Box::pin(a.wait(ByteRange { offset, length: 1 })).as_mut()),
            Poll::Ready(Ok(()))
        ));
    }
    let mut cancelled = Box::pin(a.wait(payload(10)));
    let mut first = Box::pin(a.wait(payload(6)));
    let mut second = Box::pin(b.wait(payload(4)));
    let mut third = Box::pin(b.wait(payload(1)));
    for f in [&mut cancelled, &mut first, &mut second, &mut third] {
        assert!(poll(f.as_mut()).is_pending());
    }
    drop(cancelled);
    c.advance(limit(), 0);
    assert_eq!(
        c.last,
        CityAdmission {
            released: 2,
            payload_bytes: 31,
            metadata_bytes: 3,
            estimated_bytes: 320,
            waiting: 1,
            ..Default::default()
        }
    );
    assert!(matches!(poll(first.as_mut()), Poll::Ready(Ok(()))));
    assert!(matches!(poll(second.as_mut()), Poll::Ready(Ok(()))));
    assert!(poll(third.as_mut()).is_pending());
    c.advance(None, 500);
    assert!(matches!(poll(third.as_mut()), Poll::Ready(Ok(()))));
    assert_eq!(c.waiting(), 0);
}

#[test]
fn repeated_overages_allow_indivisible_tiles_and_shutdown_wakes_waiters() {
    let (mut c, s) = Controller::new(BuildingFormat::Mlt);
    c.advance(limit(), 0);
    let gate = s.gate(100..500);
    let mut large = Box::pin(gate.wait(payload(21)));
    let mut small = Box::pin(gate.wait(payload(2)));
    assert!(poll(large.as_mut()).is_pending());
    assert!(poll(small.as_mut()).is_pending());
    c.advance(limit(), 1);
    assert!(c.last.recovery);
    assert_eq!(c.last.waiting, 2);
    c.advance(limit(), 1);
    assert_eq!(
        c.last,
        CityAdmission {
            released: 1,
            payload_bytes: 23,
            metadata_bytes: 0,
            estimated_bytes: 336,
            waiting: 1,
            oversized: true,
            spacing: false,
            recovery: false
        }
    );
    assert!(matches!(poll(large.as_mut()), Poll::Ready(Ok(()))));
    assert!(poll(small.as_mut()).is_pending());
    drop(c);
    assert!(matches!(poll(small.as_mut()), Poll::Ready(Err(_))));
}

#[test]
fn footprint_expansion_reserves_one_more_submission_then_expires() {
    let (mut c, s) = Controller::new(BuildingFormat::Mvt);
    c.advance(limit(), 0);
    let gate = s.gate(100..500);
    let mut first = Box::pin(gate.wait(payload(6)));
    let mut second = Box::pin(gate.wait(payload(6)));
    assert!(poll(first.as_mut()).is_pending());
    assert!(poll(second.as_mut()).is_pending());
    c.advance(limit(), 0);
    assert!(matches!(poll(first.as_mut()), Poll::Ready(Ok(()))));
    c.advance(limit(), 0);
    assert!(c.last.spacing);
    assert_eq!(c.last.released, 0);
    assert!(poll(second.as_mut()).is_pending());
    c.advance(limit(), 0);
    assert!(matches!(poll(second.as_mut()), Poll::Ready(Ok(()))));
    assert_eq!(c.waiting(), 0);
}
