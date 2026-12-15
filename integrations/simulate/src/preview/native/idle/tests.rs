use super::*;
use crate::preview::tests::midtown_eye;

#[test]
fn frustum_and_pose_are_compared_without_trusting_the_cached_hash() {
    let eye = midtown_eye();
    let mut other = eye;
    other.external_view.frustum.left += 0.001;
    assert!(!same_eye(&eye, &other));
    other = eye;
    other.external_view.view.w.x += 0.001;
    assert!(!same_eye(&eye, &other));
    other = eye;
    other.anchor.altitude_msl_m += 0.001;
    assert!(!same_eye(&eye, &other));
}

#[test]
fn keep_full_rate_through_settling_then_bound_the_age_of_each_image() {
    let ms = Duration::from_millis;
    let check = |now, max| reusable(ms(now), ms(0), ms(290), ms(max));
    assert!(!check(299, 100));
    assert!(check(300, 11));
    assert!(!check(300, 10));
    assert!(!check(300, 0));
    assert!(check(389, 500));
    assert!(!check(390, 500));
}
