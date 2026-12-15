use super::*;
use crate::preview::tests::midtown_eye;

#[test]
fn only_visible_effects_request_depth() {
    let eye = midtown_eye();
    let mut frame = WeatherRenderFrame::CLEAR;
    assert!(parameters(&frame, &eye, 1.).is_none());
    frame.visibility_m = f32::NAN;
    assert!(parameters(&frame, &eye, 0.).is_none());
    frame.in_cloud_fraction = 0.5;
    let cloud = parameters(&frame, &eye, 1.).unwrap();
    frame.sim_time_s = 10.;
    assert_eq!(parameters(&frame, &eye, 1.), Some(cloud));
    frame.in_cloud_fraction = 0.;
    frame.precip_kind = 1;
    frame.precip_rate_mm_h = 20.;
    frame.wind_relative_camera_m_s = [f32::NAN, f32::INFINITY, 0.];
    let wet = parameters(&frame, &eye, 0.).unwrap();
    assert!(wet.iter().all(|x| x.is_finite()));
    frame.sim_time_s = 11.;
    assert_ne!(parameters(&frame, &eye, 0.), Some(wet));
}
