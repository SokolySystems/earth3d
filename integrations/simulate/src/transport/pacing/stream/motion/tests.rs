use super::*;
use crate::{
    BuildingFormat, CityStreaming, SkylineReserve,
    preview::tests::midtown_heading,
    transport::{
        ByteRange,
        pacing::{Controller, TILE},
    },
};
use std::task::{Context, Poll, Waker};

#[test]
fn protect_only_parents_entering_either_eye_and_release_on_reversal() {
    for (headings, primary, approaching) in [
        ([0., 5., 10.], true, true),
        ([0., 5., 10.], false, true),
        ([10., 5., 0.], false, false),
        ([10., 10., 10.], true, false),
        ([0., 0., 10.], true, false),
        ([0., 0.01, 0.02], false, false),
    ] {
        let (controller, s) = Controller::new();
        let mut c = controller.with_levels(Some((15, 16)));
        c.reserve_skyline = SkylineReserve::Approaching;
        c.configure(CityStreaming {
            prioritize_view: true,
            bytes_per_second: std::num::NonZeroU64::new(100),
        });
        let still = midtown_heading(0.);
        let advance = |c: &mut Controller, ms, angle| {
            let eye = midtown_heading(angle);
            let eyes = if primary {
                [Some(&eye), Some(&still)]
            } else {
                [Some(&still), Some(&eye)]
            };
            c.advance(None, 0, Duration::from_millis(ms), eyes);
        };
        let gate = s.gate(BuildingFormat::Mlt, 100..300);
        let read = |z, lon, lat, offset, length| {
            let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, z);
            Box::pin(TILE.scope((z, x, y), gate.wait(ByteRange { offset, length })))
        };
        let mut cx = Context::from_waker(Waker::noop());
        advance(&mut c, 0, 0.);
        let mut parent = read(15, -73.944, 40.746, 100, 100);
        assert!(parent.as_mut().poll(&mut cx).is_pending());
        advance(&mut c, 0, 0.);
        let mut detail = read(16, -73.988, 40.755, 200, 75);
        assert!(detail.as_mut().poll(&mut cx).is_pending());
        // The eastern parent remains offscreen. The visible child first
        // fits at 500 ms and would exhaust the entire 75 B balance.
        for (ms, heading) in [400, 450, 500].into_iter().zip(headings) {
            advance(&mut c, ms, heading);
        }
        assert!(parent.as_mut().poll(&mut cx).is_pending());
        assert_eq!(c.last.skyline_hold, approaching, "{headings:?}");
        if approaching {
            assert!(detail.as_mut().poll(&mut cx).is_pending());
            assert_eq!(c.last.released_bytes, 0);
            advance(&mut c, 550, 5.);
            assert!(!c.last.skyline_hold);
        }
        assert!(matches!(detail.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
        assert_eq!(c.last.released_bytes, 75);
    }
}

#[test]
fn motion_requires_continuous_samples_in_one_eye_and_a_reachable_boundary() {
    for (ms, middle, last, horizon, arriving) in [
        (50, [0.5, 0.], [0.25, 0.], 0.05, true),
        (50, [0.5, 0.], [0.25, 0.], 0.049, false),
        (50, [0., 0.5], [0.25, 0.], 1., false),
        (50, [0.5, 0.], [0., 0.25], 1., false),
        (50, [0.5, 0.], [0., 0.], 1., false),
        (0, [0.5, 0.], [0.25, 0.], 1., false),
        (251, [0.5, 0.], [0.25, 0.], 1., false),
    ] {
        let mut motion = Approach::default();
        motion.observe(Duration::ZERO, [0.75, 0.75], horizon);
        motion.observe(Duration::from_millis(50), middle, horizon);
        assert!(!motion.arriving);
        motion.observe(Duration::from_millis(50 + ms), last, horizon);
        assert_eq!(motion.arriving, arriving, "{ms} {middle:?} {last:?}");
    }
}

#[test]
fn large_camera_steps_break_the_forecast() {
    let mut motion = Approach::default();
    for (ms, gap) in [(0, 2.), (50, 1.5), (100, 0.5), (150, 0.25)] {
        motion.observe(Duration::from_millis(ms), [gap, 0.], 1.);
        assert!(!motion.arriving);
    }
    motion.observe(Duration::from_millis(200), [0.125, 0.], 1.);
    assert!(motion.arriving);
}
