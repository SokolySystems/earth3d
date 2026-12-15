use super::*;
use std::task::{Context, Waker};

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
}

#[test]
fn invalid_or_impossible_limits_never_block_a_worker() {
    assert!(ReadBudget::new(0, 10).is_none());
    assert!(ReadBudget::new(1, 0).is_none());
    assert!(ReadBudget::new(usize::MAX, 1).is_none());
    let budget = ReadBudget::new(1, 512).unwrap();
    runtime().block_on(async {
        assert!(budget.reserve(513).await.is_none());
        let failure = budget
            .reserve(512)
            .await
            .unwrap()
            .read_blocking(|_| Err("short read"));
        assert!(matches!(failure, Err("short read")));
        let bytes = budget
            .reserve(2)
            .await
            .unwrap()
            .read_blocking(|out| {
                out.copy_from_slice(b"ok");
                Ok::<_, ()>(())
            })
            .unwrap();
        let mut waiting = Box::pin(budget.reserve(1));
        assert!(
            waiting
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        assert_eq!(bytes.0, b"ok");
        drop(bytes);
        drop(waiting.await.unwrap());
        assert_eq!(
            budget.stats(),
            ReadStats {
                bytes: 2,
                reads: 1,
                failed: 2,
                peak_reads: 1,
                peak_bytes: 512
            }
        );
    });
}

#[test]
fn cancelling_a_waiter_returns_its_worker_permit_to_other_views() {
    runtime().block_on(async {
        let a = ReadBudget::new(2, 100).unwrap();
        let b = a.clone();
        let first = a.reserve(60).await.unwrap();
        let mut waiting = Box::pin(b.reserve(50));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(waiting.as_mut().poll(&mut cx).is_pending());
        drop(waiting);
        let second = b.reserve(30).await.unwrap();
        let mut third = Box::pin(a.reserve(1));
        assert!(third.as_mut().poll(&mut cx).is_pending());
        drop(first);
        drop(third.await.unwrap());
        drop(second);
        drop(a.reserve(100).await.unwrap());
        assert_eq!(a.stats().peak_reads, 2);
        assert_eq!(b.stats().peak_bytes, 100);
    });
}

#[test]
fn detached_worker_keeps_the_reservation_until_the_read_finishes() {
    runtime().block_on(async {
        let budget = ReadBudget::new(2, 8).unwrap();
        let reservation = budget.reserve(8).await.unwrap();
        let (started, running) = tokio::sync::oneshot::channel();
        let (finish, stop) = std::sync::mpsc::channel();
        let job = tokio::task::spawn_blocking(move || {
            reservation.read_blocking(|out| {
                started.send(()).unwrap();
                stop.recv().unwrap();
                out.copy_from_slice(b"detached");
                Ok::<_, ()>(())
            })
        });
        running.await.unwrap();
        job.abort();
        drop(job);
        let mut next = Box::pin(budget.reserve(1));
        assert!(
            next.as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        finish.send(()).unwrap();
        drop(next.await.unwrap());
        assert_eq!(budget.stats().bytes, 8);
        assert_eq!(budget.stats().peak_reads, 1);
    });
}
