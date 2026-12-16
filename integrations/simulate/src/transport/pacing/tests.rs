use super::*;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

fn poll<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

pub(super) fn limit() -> Option<SceneryBudget> {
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
    let (mut c, s) = Controller::new();
    let a = s.gate(BuildingFormat::Mvt, 100..200);
    let b = s.gate(BuildingFormat::Mvt, 100..500);
    assert!(poll(Box::pin(a.wait(payload(10))).as_mut()).is_ready());
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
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
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    assert_eq!(
        c.last,
        CityAdmission {
            released: 2,
            released_bytes: 10,
            cancelled: 1,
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
    c.advance(None, 500, Duration::ZERO, [None, None]);
    assert!(matches!(poll(third.as_mut()), Poll::Ready(Ok(()))));
    assert_eq!(c.waiting(), 0);
}

#[test]
fn repeated_overages_allow_indivisible_tiles_and_shutdown_wakes_waiters() {
    let (mut c, s) = Controller::new();
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    let gate = s.gate(BuildingFormat::Mlt, 100..500);
    let mut large = Box::pin(gate.wait(payload(21)));
    let mut small = Box::pin(gate.wait(payload(2)));
    assert!(poll(large.as_mut()).is_pending());
    assert!(poll(small.as_mut()).is_pending());
    c.advance(limit(), 1, Duration::ZERO, [None, None]);
    assert!(c.last.recovery);
    assert_eq!(c.last.waiting, 2);
    c.advance(limit(), 1, Duration::ZERO, [None, None]);
    assert_eq!(
        c.last,
        CityAdmission {
            released: 1,
            released_bytes: 21,
            payload_bytes: 23,
            metadata_bytes: 0,
            estimated_bytes: 336,
            waiting: 1,
            oversized: true,
            spacing: false,
            recovery: false,
            ..Default::default()
        }
    );
    assert!(matches!(poll(large.as_mut()), Poll::Ready(Ok(()))));
    assert!(poll(small.as_mut()).is_pending());
    drop(c);
    assert!(matches!(poll(small.as_mut()), Poll::Ready(Err(_))));
}

#[test]
fn city_expansion_reserves_one_more_submission_then_expires() {
    check_spacing(BuildingFormat::Mvt, 6);
    check_spacing(BuildingFormat::Mlt, 12);
}

fn check_spacing(format: BuildingFormat, length: u64) {
    let (mut c, s) = Controller::new();
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    let gate = s.gate(format, 100..500);
    let mut first = Box::pin(gate.wait(payload(length)));
    let mut second = Box::pin(gate.wait(payload(length)));
    assert!(poll(first.as_mut()).is_pending());
    assert!(poll(second.as_mut()).is_pending());
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    assert!(matches!(poll(first.as_mut()), Poll::Ready(Ok(()))));
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    assert!(c.last.spacing);
    assert_eq!(c.last.released, 0);
    assert!(poll(second.as_mut()).is_pending());
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    assert!(matches!(poll(second.as_mut()), Poll::Ready(Ok(()))));
    assert_eq!(c.waiting(), 0);
}

#[test]
fn read_credit_tracks_presentation_time_and_never_charges_cancellation() {
    let (mut c, s) = Controller::new();
    let gate = s.gate(BuildingFormat::Mlt, 100..200);
    let policy = CityStreaming {
        bytes_per_second: std::num::NonZeroU64::new(4),
        prioritize_view: false,
    };
    c.configure(policy);
    let step = |c: &mut Controller, t| c.advance(None, 0, Duration::from_millis(t), [None, None]);
    step(&mut c, 0);
    let mut first = Box::pin(gate.wait(payload(1)));
    let mut stale = Box::pin(gate.wait(payload(2)));
    let mut third = Box::pin(gate.wait(payload(3)));
    for f in [&mut first, &mut stale, &mut third] {
        assert!(poll(f.as_mut()).is_pending());
    }
    step(&mut c, 0);
    assert!(matches!(poll(first.as_mut()), Poll::Ready(Ok(()))));
    assert_eq!(c.last.released_bytes, 1);
    assert!(c.last.rate_limited);
    drop(stale);
    step(&mut c, 499);
    assert_eq!(c.last.cancelled, 1);
    for ms in [200, 499, 749] {
        c.configure(policy);
        step(&mut c, ms);
        assert!(poll(third.as_mut()).is_pending());
    }
    step(&mut c, 750);
    assert!(matches!(poll(third.as_mut()), Poll::Ready(Ok(()))));
    assert_eq!(c.last.released_bytes, 3);
    assert_eq!(c.last.waiting, 0);
}

#[test]
fn idle_credit_is_bounded_and_disabling_releases_the_queue() {
    let (mut c, s) = Controller::new();
    c.configure(CityStreaming {
        bytes_per_second: std::num::NonZeroU64::new(40),
        prioritize_view: false,
    });
    let gate = s.gate(BuildingFormat::Mlt, 100..200);
    c.advance(None, 0, Duration::ZERO, [None, None]);
    let mut first = Box::pin(gate.wait(payload(10)));
    let mut second = Box::pin(gate.wait(payload(1)));
    assert!(poll(first.as_mut()).is_pending());
    assert!(poll(second.as_mut()).is_pending());
    c.advance(None, 0, Duration::MAX, [None, None]);
    assert!(matches!(poll(first.as_mut()), Poll::Ready(Ok(()))));
    assert!(poll(second.as_mut()).is_pending());
    c.configure(CityStreaming::default());
    c.advance(None, 0, Duration::MAX, [None, None]);
    assert!(matches!(poll(second.as_mut()), Poll::Ready(Ok(()))));
}

#[test]
fn mesh_and_fallback_streets_share_one_queue_with_distinct_costs() {
    let (mut c, s) = Controller::new();
    let step = |c: &mut Controller| c.advance(limit(), 0, Duration::ZERO, [None, None]);
    step(&mut c);
    let mesh = s.gate(BuildingFormat::Mlt, 100..500);
    let street = s.gate(BuildingFormat::Mvt, 200..600);
    let mut building = Box::pin(mesh.wait(payload(12)));
    let mut lamps = Box::pin(street.wait(ByteRange {
        offset: 200,
        length: 5,
    }));
    assert!(poll(building.as_mut()).is_pending());
    // The same offset is a directory read in the separate footprint file.
    assert!(matches!(
        poll(Box::pin(street.wait(payload(7))).as_mut()),
        Poll::Ready(Ok(()))
    ));
    assert!(poll(lamps.as_mut()).is_pending());
    step(&mut c);
    assert!(matches!(poll(building.as_mut()), Poll::Ready(Ok(()))));
    assert_eq!(c.last.estimated_bytes, 12 * 16);
    assert_eq!(c.last.metadata_bytes, 7);
    assert_eq!(c.last.waiting, 1);
    step(&mut c);
    assert!(c.last.spacing);
    assert!(poll(lamps.as_mut()).is_pending());
    step(&mut c);
    assert!(matches!(poll(lamps.as_mut()), Poll::Ready(Ok(()))));
    assert_eq!(c.last.estimated_bytes, 5 * 32);
    assert_eq!(c.last.payload_bytes, 17);
    assert_eq!(c.waiting(), 0);
}

#[test]
fn adjacent_reads_share_one_reservation_even_if_the_first_request_is_dropped() {
    let (mut c, s) = Controller::new();
    let gate = s.gate(BuildingFormat::Mlt, 100..200);
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    let range = |offset| ByteRange { offset, length: 2 };
    let mut jobs = [102, 104, 100].map(|offset| Box::pin(gate.admit(range(offset), "mesh", 12)));
    for job in &mut jobs {
        assert!(poll(job.as_mut()).is_pending());
    }
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    assert_eq!(
        (
            c.last.released,
            c.last.released_bytes,
            c.last.estimated_bytes
        ),
        (3, 6, 96)
    );
    let [cancelled, last, first] = jobs;
    drop(cancelled);
    let budget = crate::ReadBudget::new(1, 12).unwrap();
    let budget = &budget;
    let read = |whole: ByteRange| async move {
        assert_eq!((whole.offset, whole.length), (100, 6));
        let slot = budget.reserve(12).await.unwrap();
        slot.read_batch_blocking(|bytes| {
            bytes.copy_from_slice(b"abcdef");
            Ok(())
        })
    };
    pollster::block_on(async {
        let tail = last.await.unwrap().batch.unwrap();
        assert_eq!(tail.slice("mesh", range(104), read).await.unwrap(), b"ef");
        drop(tail);
        let mut another = Box::pin(budget.reserve(1));
        assert!(poll(another.as_mut()).is_pending());
        let head = first.await.unwrap().batch.unwrap();
        assert!(head.slice("mesh", range(105), read).await.is_err());
        assert_eq!(head.slice("mesh", range(100), read).await.unwrap(), b"ab");
        drop(head);
        assert!(matches!(poll(another.as_mut()), Poll::Ready(Some(_))));
    });
    let stats = budget.stats();
    assert_eq!((stats.reads, stats.bytes, stats.peak_bytes), (1, 6, 12));
}

#[test]
fn coalescing_respects_archive_payload_and_memory_boundaries() {
    for (offset, archive, capacity, end) in [
        (103, "mesh", 8, 200),
        (101, "mesh", 8, 200),
        (102, "street", 8, 200),
        (102, "mesh", 7, 200),
        (102, "mesh", 8, 103),
    ] {
        let (mut c, s) = Controller::new();
        c.advance(limit(), 0, Duration::ZERO, [None, None]);
        let gate = s.gate(BuildingFormat::Mlt, 100..end);
        let mut a = Box::pin(gate.admit(payload(2), "mesh", capacity));
        let mut b = Box::pin(gate.admit(ByteRange { offset, length: 2 }, archive, capacity));
        assert!(poll(a.as_mut()).is_pending());
        assert!(poll(b.as_mut()).is_pending());
        c.advance(limit(), 0, Duration::ZERO, [None, None]);
        assert!(matches!(
            poll(a.as_mut()),
            Poll::Ready(Ok(Grant {
                batch: None,
                slot: None
            }))
        ));
        assert!(matches!(
            poll(b.as_mut()),
            Poll::Ready(Ok(Grant {
                batch: None,
                slot: None
            }))
        ));
        assert_eq!(c.last.released, 2);
    }
}

#[test]
fn no_neighbour_is_pulled_into_an_earlier_frame() {
    let (mut c, s) = Controller::new();
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    let gate = s.gate(BuildingFormat::Mvt, 100..200);
    let mut first = Box::pin(gate.admit(payload(7), "street", 64));
    let mut second = Box::pin(gate.admit(
        ByteRange {
            offset: 107,
            length: 4,
        },
        "street",
        64,
    ));
    assert!(poll(first.as_mut()).is_pending());
    assert!(poll(second.as_mut()).is_pending());
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    assert!(matches!(
        poll(first.as_mut()),
        Poll::Ready(Ok(Grant {
            batch: None,
            slot: None
        }))
    ));
    assert!(poll(second.as_mut()).is_pending());
    assert_eq!((c.last.released_bytes, c.last.waiting), (7, 1));
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    assert!(c.last.spacing);
    c.advance(limit(), 0, Duration::ZERO, [None, None]);
    assert!(matches!(
        poll(second.as_mut()),
        Poll::Ready(Ok(Grant {
            batch: None,
            slot: None
        }))
    ));
    assert_eq!((c.last.released_bytes, c.last.waiting), (4, 0));
}

#[test]
fn a_turn_leaves_one_burst_of_slack_for_an_earlier_skyline() {
    let eye = crate::preview::tests::midtown_eye();
    let (x, y) = earth3d_core::lon_lat_to_tile_xy(-73.988, 40.755, 16);
    let (u, v) = earth3d_core::lon_lat_to_tile_xy(-74.1, 40.6, 15);
    for (archive, length, cancel, enabled) in [
        ("mesh", 51, false, false),
        ("mesh", 50, false, true),
        ("mesh", 51, false, true),
        ("mesh", 51, true, true),
        ("neighbor", 51, false, true),
    ] {
        let (controller, s) = Controller::new();
        let mut c = controller.with_levels(Some((15, 16)));
        if enabled {
            c.reserve_skyline = SkylineReserve::All;
        }
        c.configure(CityStreaming {
            prioritize_view: true,
            bytes_per_second: std::num::NonZeroU64::new(100),
        });
        let step = |c: &mut Controller, ms| {
            c.advance(None, 0, Duration::from_millis(ms), [None, Some(&eye)]);
        };
        let gate = s.gate(BuildingFormat::Mlt, 100..300);
        step(&mut c, 0);
        let mut parent = Box::pin(TILE.scope((15, u, v), gate.admit(payload(100), "mesh", 0)));
        assert!(poll(parent.as_mut()).is_pending());
        step(&mut c, 0);
        let range = ByteRange {
            offset: 200,
            length,
        };
        let mut detail = Box::pin(TILE.scope((16, x, y), gate.admit(range, archive, 0)));
        assert!(poll(detail.as_mut()).is_pending());
        // At 500 ms, 75 B are available and another 50 B will accrue before
        // FIFO. Spending 50 B puts the 100 B parent exactly one burst behind.
        step(&mut c, 500);
        if !enabled || length == 50 || archive == "neighbor" {
            assert!(matches!(poll(detail.as_mut()), Poll::Ready(Ok(_))));
            assert_eq!(c.last.released_bytes, length);
            continue;
        }
        assert!(c.last.rate_limited && poll(detail.as_mut()).is_pending());
        assert_eq!(c.last.released_bytes, 0);
        if cancel {
            drop(parent);
            step(&mut c, 500);
            assert_eq!(c.last.cancelled, 1);
        } else {
            step(&mut c, 1000);
            assert!(matches!(poll(parent.as_mut()), Poll::Ready(Ok(_))));
            assert_eq!(c.last.released_bytes, 100);
            assert!(poll(detail.as_mut()).is_pending());
            step(&mut c, 1510);
        }
        assert!(matches!(poll(detail.as_mut()), Poll::Ready(Ok(_))));
        assert_eq!(c.last.released_bytes, 51);
    }
}

#[test]
fn a_large_parent_cannot_freeze_detail_for_its_whole_wait_window() {
    let (controller, s) = Controller::new();
    let mut c = controller.with_levels(Some((15, 16)));
    c.reserve_skyline = SkylineReserve::All;
    c.configure(CityStreaming {
        prioritize_view: true,
        bytes_per_second: std::num::NonZeroU64::new(100),
    });
    let eye = crate::preview::tests::midtown_eye();
    let step = |c: &mut Controller, ms| {
        c.advance(None, 0, Duration::from_millis(ms), [Some(&eye), None]);
    };
    let gate = s.gate(BuildingFormat::Mlt, 100..600);
    let read = |z, lon, lat, offset, length| {
        let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, z);
        Box::pin(TILE.scope((z, x, y), gate.wait(ByteRange { offset, length })))
    };
    step(&mut c, 0);
    let mut parent = read(15, -74.1, 40.6, 100, 250);
    assert!(poll(parent.as_mut()).is_pending());
    step(&mut c, 0);
    // The parent enters FIFO at 2.5 s. Until the final second the entire
    // balance is available for an in-view child.
    let mut detail = read(16, -73.988, 40.755, 350, 75);
    assert!(poll(detail.as_mut()).is_pending());
    step(&mut c, 500);
    assert!(matches!(poll(detail.as_mut()), Poll::Ready(Ok(()))));
    let mut next = read(16, -73.982, 40.761, 425, 100);
    assert!(poll(next.as_mut()).is_pending());
    step(&mut c, 1500);
    assert!(c.last.rate_limited && poll(next.as_mut()).is_pending());
    drop(parent);
    step(&mut c, 1500);
    assert!(matches!(poll(next.as_mut()), Poll::Ready(Ok(()))));
}
