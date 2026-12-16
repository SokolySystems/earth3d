use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone)]
struct Source {
    calls: Arc<AtomicUsize>,
    status: u16,
}

#[async_trait::async_trait]
impl HttpClient for Source {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceFetchError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        match self.status {
            200 => Ok(url.as_bytes().to_vec()),
            404 => Err(SourceFetchError::not_found(url)),
            status => Err(SourceFetchError::http_response(
                url,
                status,
                std::io::Error::other("rejected read"),
            )),
        }
    }
}

fn pack(x: u32, status: u16, name: &str) -> (Pack, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let bounds = earth3d_core::tile_bounds(13, x, 3077);
    let window = Window::new(bounds, 13).unwrap().around(x, 3077, 0).unwrap();
    let loader = SharedLoader::new(Source {
        calls: calls.clone(),
        status,
    });
    (
        Pack {
            windows: vec![(13, window)],
            loader,
            prefix: format!("https://sim.earth3d/{name}/"),
        },
        calls,
    )
}

fn router(packs: Vec<Pack>) -> Router {
    Router {
        packs: packs.into(),
        catalog: CatalogTileLoader::new(Arc::new(CatalogScenery::new())),
    }
}

#[test]
fn gaps_and_invalid_paths_never_open_either_archive() {
    let (west, a) = pack(2415, 200, "west");
    let (east, b) = pack(2418, 200, "east");
    let route = router(vec![west, east]);
    let get = |path: &str| pollster::block_on(route.fetch(&format!("{PREFIX}{path}")));
    for path in [
        "13/2416/3077",
        "13/2415/3076",
        "12/2415/3077",
        "13/2418/3077?key=x",
        "../13/2418/3077",
        "13/02415/3077",
        "13/8192/3077",
        "13/2415/3077/",
    ] {
        assert!(get(path).unwrap_err().is_not_found());
    }
    assert_eq!(
        get("13/2418/3077").unwrap(),
        b"https://sim.earth3d/east/13/2418/3077"
    );
    assert_eq!(a.load(Ordering::Relaxed), 0);
    assert_eq!(b.load(Ordering::Relaxed), 1);
}

#[test]
fn overlaps_choose_one_owner_and_only_sparse_tiles_fall_through() {
    for status in [200, 404, 413, 416] {
        let (local, a) = pack(2415, status, "local");
        let (wide, b) = pack(2415, 200, "wide");
        let route = router(vec![local, wide]);
        let result = pollster::block_on(route.fetch(&format!("{PREFIX}13/2415/3077")));
        match status {
            200 => assert_eq!(result.unwrap(), b"https://sim.earth3d/local/13/2415/3077"),
            404 => assert_eq!(result.unwrap(), b"https://sim.earth3d/wide/13/2415/3077"),
            _ => assert!(!result.unwrap_err().is_not_found()),
        }
        assert_eq!(a.load(Ordering::Relaxed), 1);
        assert_eq!(b.load(Ordering::Relaxed), usize::from(status == 404));
    }
}

#[test]
fn secondary_eye_promotes_an_in_view_payload_and_aged_work_gets_its_turn() {
    use crate::{
        CityStreaming,
        transport::pacing::{Controller, TILE},
    };
    use maplibre::io::source_client::ByteRange;
    use std::task::{Context, Waker};
    let (controller, s) = Controller::new();
    let mut c = controller.with_levels(Some((15, 15)));
    c.configure(CityStreaming {
        prioritize_view: true,
        bytes_per_second: std::num::NonZeroU64::new(4),
    });
    let eye = crate::preview::tests::midtown_eye();
    let step =
        |c: &mut Controller, ms| c.advance(None, 0, Duration::from_millis(ms), [None, Some(&eye)]);
    let mut cx = Context::from_waker(Waker::noop());
    let gate = s.gate(BuildingFormat::Mvt, 100..200);
    let fetch = |lon, lat, length| {
        let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, 15);
        Box::pin(TILE.scope(
            (15, x, y),
            gate.wait(ByteRange {
                offset: 100,
                length,
            }),
        ))
    };
    step(&mut c, 0);
    let mut old = fetch(-74.1, 40.6, 4);
    let mut visible = fetch(-73.988, 40.755, 1);
    assert!(old.as_mut().poll(&mut cx).is_pending());
    assert!(visible.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 0);
    assert_eq!(c.last.promoted, 1);
    assert!(visible.as_mut().poll(&mut cx).is_ready());
    assert!(old.as_mut().poll(&mut cx).is_pending());
    let mut next = fetch(-73.982, 40.761, 1);
    assert!(next.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 1000);
    assert!(old.as_mut().poll(&mut cx).is_ready());
    assert!(next.as_mut().poll(&mut cx).is_pending());
    assert_eq!(c.last.promoted, 0);
}

#[test]
fn slow_backlog_keeps_the_new_view_responsive_without_starving_overscan() {
    use crate::{
        CityStreaming,
        transport::pacing::{Controller, TILE},
    };
    use maplibre::io::source_client::ByteRange;
    use std::task::{Context, Waker};
    let (controller, s) = Controller::new();
    let mut c = controller.with_levels(Some((15, 16)));
    c.configure(CityStreaming {
        prioritize_view: true,
        bytes_per_second: std::num::NonZeroU64::new(4),
    });
    let eye = crate::preview::tests::midtown_eye();
    let step =
        |c: &mut Controller, ms| c.advance(None, 0, Duration::from_millis(ms), [Some(&eye), None]);
    let mut cx = Context::from_waker(Waker::noop());
    let gate = s.gate(BuildingFormat::Mlt, 100..200);
    let fetch = |lon, lat, z, offset, length| {
        let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, z);
        Box::pin(TILE.scope((z, x, y), gate.wait(ByteRange { offset, length })))
    };
    step(&mut c, 0);
    let mut old = fetch(-74.1, 40.6, 15, 100, 4);
    let mut backlog = fetch(-74.2, 40.6, 15, 104, 40);
    assert!(old.as_mut().poll(&mut cx).is_pending());
    assert!(backlog.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 0);
    assert!(c.last.rate_limited);
    let mut detail = fetch(-73.988, 40.755, 16, 144, 4);
    let mut visible = fetch(-73.988, 40.755, 15, 148, 5);
    assert!(detail.as_mut().poll(&mut cx).is_pending());
    assert!(visible.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 1000);
    assert!(visible.as_mut().poll(&mut cx).is_ready());
    assert!(old.as_mut().poll(&mut cx).is_pending());
    assert_eq!((c.last.promoted, c.last.released_bytes), (1, 5));

    drop(backlog);
    assert!(detail.as_mut().poll(&mut cx).is_pending());
    let mut next = fetch(-73.982, 40.761, 15, 153, 4);
    assert!(next.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 8000);
    assert!(old.as_mut().poll(&mut cx).is_ready());
    assert!(next.as_mut().poll(&mut cx).is_pending());
    assert_eq!((c.last.cancelled, c.last.released_bytes), (1, 4));
    assert_eq!((c.last.promoted, c.last.waiting), (0, 2));
}

#[test]
fn adjacent_levels_only_serve_coordinates_inside_their_own_window() {
    let (mut city, calls) = pack(2415, 200, "compact");
    let bounds = earth3d_core::tile_bounds(14, 4831, 6154);
    city.windows.push((
        14,
        Window::new(bounds, 14)
            .unwrap()
            .around(4831, 6154, 0)
            .unwrap(),
    ));
    let route = router(vec![city]);
    let get = |path: &str| pollster::block_on(route.fetch(&format!("{PREFIX}{path}")));
    for path in ["13/2415/3077", "14/4831/6154"] {
        let bytes = get(path).unwrap();
        assert_eq!(
            bytes,
            format!("https://sim.earth3d/compact/{path}").as_bytes()
        );
    }
    for path in [
        "14/2415/3077",
        "13/4831/6154",
        "15/4831/6154",
        "14/4830/6154",
    ] {
        assert!(get(path).unwrap_err().is_not_found());
    }
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[test]
fn overscan_cannot_cut_in_front_of_aged_detail() {
    check_aged_detail(false);
}

#[test]
fn aged_detail_yields_to_one_visible_coarser_read_only_on_admission() {
    check_aged_detail(true);
}

fn check_aged_detail(visible: bool) {
    use crate::{
        CityStreaming, SceneryBudget,
        transport::pacing::{Controller, TILE},
    };
    use maplibre::io::source_client::ByteRange;
    use std::task::{Context, Poll, Waker};
    let mut cx = Context::from_waker(Waker::noop());
    let budget = SceneryBudget {
        resident_bytes: u64::MAX,
        reserved_bytes: 0,
        upload_bytes: 384,
        late_upload_reserve: 64,
        adaptive_drapes: false,
    };
    let (controller, s) = Controller::new();
    let mut c = controller.with_levels(Some((15, 16)));
    c.configure(CityStreaming {
        prioritize_view: true,
        bytes_per_second: std::num::NonZeroU64::new(4),
    });
    let eye = crate::preview::tests::midtown_eye();
    let step = |c: &mut Controller, ms, overage| {
        c.advance(
            Some(budget),
            overage,
            Duration::from_millis(ms),
            [None, Some(&eye)],
        );
    };
    let gate = s.gate(BuildingFormat::Mlt, 100..200);
    let read = |lon, lat, z, offset, length| {
        let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, z);
        Box::pin(TILE.scope((z, x, y), gate.wait(ByteRange { offset, length })))
    };
    step(&mut c, 0, 0);
    let mut detail = read(-73.988, 40.755, 16, 100, 4);
    assert!(detail.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 0, 0);

    if !visible {
        let mut away = read(-74.1, 40.6, 15, 104, 4);
        assert!(away.as_mut().poll(&mut cx).is_pending());
        step(&mut c, 1000, 0);
        assert!(matches!(detail.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
        assert!(away.as_mut().poll(&mut cx).is_pending());
        return;
    }

    // The detail now fits and has aged out of view sorting. A cancelled
    // coarse read must not use the single chance to protect the skyline.
    let mut cancelled = read(-73.988, 40.755, 15, 104, 6);
    assert!(cancelled.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 1000, 0);
    assert!(c.last.rate_limited);
    assert_eq!(c.last.released, 0);
    drop(cancelled);
    let mut parent = read(-73.988, 40.755, 15, 110, 5);
    assert!(parent.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 1000, 1);
    assert!(c.last.recovery);
    assert_eq!(c.last.cancelled, 1);
    step(&mut c, 1000, 0);
    assert!(matches!(parent.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    assert!(detail.as_mut().poll(&mut cx).is_pending());
    assert_eq!((c.last.promoted, c.last.released_bytes), (1, 5));

    let mut more = read(-73.982, 40.761, 15, 115, 4);
    assert!(more.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 1500, 0);
    step(&mut c, 2000, 0);
    assert!(matches!(detail.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    assert!(more.as_mut().poll(&mut cx).is_pending());
    assert_eq!((c.last.promoted, c.last.released_bytes), (0, 4));
    step(&mut c, 3000, 0);
    assert!(matches!(more.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
}

#[test]
fn one_visible_skyline_can_start_early_without_borrowing_bandwidth() {
    use crate::{
        CityStreaming,
        transport::pacing::{Controller, TILE},
    };
    use maplibre::io::source_client::ByteRange;
    use std::task::{Context, Poll, Waker};

    let (controller, sender) = Controller::new();
    let mut c = controller.with_levels(Some((15, 16)));
    c.configure(CityStreaming {
        prioritize_view: true,
        bytes_per_second: std::num::NonZeroU64::new(100),
    });
    let eye = crate::preview::tests::midtown_eye();
    let mut cx = Context::from_waker(Waker::noop());
    let step = |c: &mut Controller, ms| {
        c.advance(None, 0, Duration::from_millis(ms), [None, Some(&eye)]);
    };
    let gate = sender.gate(BuildingFormat::Mlt, 100..800);
    let read = |z, lon, lat, offset, length| {
        let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, z);
        Box::pin(TILE.scope((z, x, y), gate.wait(ByteRange { offset, length })))
    };
    step(&mut c, 0);
    // Equal screen coverage isolates transfer cost from the geometric ranking.
    let mut dense = read(15, -73.988, 40.755, 100, 100);
    let mut cancelled = read(15, -73.988, 40.755, 200, 50);
    let mut distant = read(15, -74.1, 40.6, 250, 5);
    let mut child = read(16, -73.988, 40.755, 255, 10);
    let mut first = read(15, -73.988, 40.755, 265, 40);
    for job in [
        &mut dense,
        &mut cancelled,
        &mut distant,
        &mut child,
        &mut first,
    ] {
        assert!(job.as_mut().poll(&mut cx).is_pending());
    }
    step(&mut c, 0);
    assert!(c.last.rate_limited);
    assert_eq!(c.last.released, 0);
    drop(cancelled);
    step(&mut c, 149);
    assert_eq!((c.last.cancelled, c.last.released), (1, 0));
    step(&mut c, 150);
    assert!(matches!(first.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    assert_eq!((c.last.promoted, c.last.released_bytes), (1, 40));
    let mut another = read(15, -73.988, 40.755, 305, 40);
    assert!(another.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 550);
    assert_eq!(c.last.released, 0);
    step(&mut c, 1150);
    assert!(matches!(dense.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    for job in [&mut another, &mut child, &mut distant] {
        assert!(job.as_mut().poll(&mut cx).is_pending());
    }
}

#[test]
fn cold_skyline_weighs_remaining_wait_and_transfer_savings() {
    use crate::{
        CityStreaming,
        transport::pacing::{Controller, TILE},
    };
    use maplibre::io::source_client::ByteRange;
    use std::task::{Context, Poll, Waker};

    let eye = crate::preview::tests::midtown_eye();
    let (x, y) = earth3d_core::lon_lat_to_tile_xy(-73.988, 40.755, 15);
    let mut cx = Context::from_waker(Waker::noop());
    // At 80 B/s the opening credit covers 20 B. A 30 B head still
    // waits 125 ms, even though it fits in half a second of bandwidth.
    for (head, other, elapsed_ms, expected) in [
        (30, 10, 0, 10),
        (30, 10, 1, 0),
        (29, 9, 0, 0),
        (30, 11, 0, 0),
        (30, 39, 0, 0),
    ] {
        let (controller, sender) = Controller::new();
        let mut c = controller.with_levels(Some((15, 16)));
        c.configure(CityStreaming {
            prioritize_view: true,
            bytes_per_second: std::num::NonZeroU64::new(80),
        });
        let gate = sender.gate(BuildingFormat::Mlt, 100..800);
        let read = |offset, length| {
            Box::pin(TILE.scope((15, x, y), gate.wait(ByteRange { offset, length })))
        };
        let step = |c: &mut Controller, ms| {
            c.advance(None, 0, Duration::from_millis(ms), [None, Some(&eye)]);
        };
        step(&mut c, 0);
        let mut first = read(100, head);
        let mut next = read(200, other);
        assert!(first.as_mut().poll(&mut cx).is_pending());
        assert!(next.as_mut().poll(&mut cx).is_pending());
        step(&mut c, elapsed_ms);
        assert!(first.as_mut().poll(&mut cx).is_pending());
        assert_eq!(c.last.released_bytes, expected);
        if expected == 0 {
            assert!(next.as_mut().poll(&mut cx).is_pending());
        } else {
            assert!(matches!(next.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
        }
    }
}

#[test]
fn aged_skyline_favors_the_view_only_within_its_own_deadline() {
    use crate::{
        CityStreaming,
        transport::pacing::{Controller, TILE},
    };
    use maplibre::io::source_client::ByteRange;
    use std::task::{Context, Poll, Waker};

    for same_batch in [true, false] {
        let (controller, sender) = Controller::new();
        let mut c = controller.with_levels(Some((15, 16)));
        c.configure(CityStreaming {
            prioritize_view: true,
            bytes_per_second: std::num::NonZeroU64::new(40),
        });
        let mut cx = Context::from_waker(Waker::noop());
        let eye = crate::preview::tests::midtown_eye();
        let step = |c: &mut Controller, ms| {
            c.advance(None, 0, Duration::from_millis(ms), [Some(&eye), None])
        };
        let gate = sender.gate(BuildingFormat::Mlt, 100..200);
        let read = |lon, lat, offset| {
            let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, 15);
            Box::pin(TILE.scope((15, x, y), gate.wait(ByteRange { offset, length: 40 })))
        };
        step(&mut c, 0);
        let mut outside = read(-74.1, 40.6, 100);
        let mut visible = read(-73.988, 40.755, 140);
        assert!(outside.as_mut().poll(&mut cx).is_pending());
        if !same_batch {
            step(&mut c, 0);
        }
        assert!(visible.as_mut().poll(&mut cx).is_pending());
        step(&mut c, 10);
        assert_eq!(c.last.released, 0);
        // Idle credit admits exactly one intact read even after a long pause.
        step(&mut c, 3000);
        let (first, second) = if same_batch {
            (&mut visible, &mut outside)
        } else {
            (&mut outside, &mut visible)
        };
        assert!(matches!(first.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
        assert!(second.as_mut().poll(&mut cx).is_pending());
        assert_eq!(c.last.promoted, usize::from(same_batch));
        step(&mut c, 4000);
        assert!(matches!(second.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    }
}
