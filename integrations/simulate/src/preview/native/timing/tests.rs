use super::*;
use SceneryPace::{Full, Paced, Reduced};

const TARGET: Duration = Duration::from_millis(10);

fn feedback() -> Feedback {
    let mut f = Feedback::new(DrapeBudget {
        per_frame: 6,
        per_eye_frame: 5,
        moving_time: Duration::from_millis(3),
    });
    assert!(f.configure(Some(TARGET)));
    f
}

fn submit(f: &mut Feedback, range: std::ops::Range<u64>, ms: u64) {
    for frame in range {
        f.submitted(frame, Duration::from_millis(20 * frame));
        assert!(f.observe(frame, Duration::from_millis(ms)));
    }
}

#[test]
fn occasional_misses_and_idle_gaps_do_not_coalesce_into_sustained_pressure() {
    let mut f = feedback();
    submit(&mut f, 0..2, 80);
    submit(&mut f, 2..36, 10);
    submit(&mut f, 36..38, 11);
    assert_eq!(f.pace, Full);
    submit(&mut f, 60..61, 11);
    submit(&mut f, 61..76, 10);
    assert_eq!(f.pace, Full);
    assert!(f.changed_budget().is_none());
}

#[test]
fn pacing_precedes_resolution_and_a_new_tier_gets_a_fresh_window() {
    let mut f = feedback();
    submit(&mut f, 0..7, 13);
    assert_eq!(f.pace, Full);
    submit(&mut f, 7..8, 13);
    assert_eq!(f.pace, Paced);
    let paced = f.changed_budget().unwrap();
    assert_eq!((paced.per_frame, paced.per_eye_frame), (3, 3));
    assert_eq!(paced.moving_time, Duration::from_micros(1500));
    assert!(f.changed_budget().is_none());
    submit(&mut f, 8..15, 15);
    assert_eq!(f.pace, Paced);
    submit(&mut f, 15..16, 15);
    assert_eq!(f.pace, Reduced);
    let reduced = f.changed_budget().unwrap();
    assert_eq!(reduced.per_eye_frame, paced.per_eye_frame);
    submit(&mut f, 16..50, 35);
    assert_eq!(f.pace, Reduced);
    assert!(f.configure(None));
    let full = f.changed_budget().unwrap();
    assert_eq!(f.pace, Full);
    assert_eq!(full.per_eye_frame, 5);
    assert_eq!(full.moving_time, Duration::from_millis(3));
    assert!(!f.configure(Some(Duration::ZERO)));
}

#[test]
fn headroom_must_be_sustained_per_tier_and_pause_time_does_not_count() {
    let mut f = feedback();
    submit(&mut f, 0..16, 13);
    submit(&mut f, 16..146, 9);
    assert_eq!(f.pace, Reduced);
    submit(&mut f, 146..209, 7);
    submit(&mut f, 400..500, 8);
    assert_eq!(f.pace, Reduced);
    submit(&mut f, 500..501, 8);
    assert_eq!(f.pace, Paced);
    submit(&mut f, 501..601, 5);
    assert_eq!(f.pace, Paced);
    submit(&mut f, 601..602, 5);
    assert_eq!(f.pace, Full);
}

#[test]
fn delayed_samples_count_once_and_never_cross_configuration_or_workload_changes() {
    let mut f = feedback();
    for frame in 1..=10 {
        f.submitted(frame, Duration::from_millis(frame * 10));
    }
    assert!(!f.observe(2, TARGET));
    assert!(!f.observe(3, Duration::ZERO));
    assert!(f.observe(3, TARGET));
    assert!(!f.observe(3, TARGET));
    assert!(f.observe(6, TARGET));
    assert!(!f.observe(5, TARGET));
    assert!(!f.configure(Some(TARGET)));
    assert!(f.observe(7, TARGET));
    f.submitted(11, Duration::from_secs(1));
    assert!(!f.observe(10, TARGET));
    f.submitted(12, Duration::ZERO);
    assert!(!f.observe(11, TARGET));
    assert!(f.configure(Some(TARGET / 2)));
    assert!(!f.observe(12, TARGET));
    submit(&mut f, 20..27, 8);
    f.submitted(27, Duration::from_millis(540));
    f.submitted(28, Duration::from_millis(560));
    assert!(f.observe(27, TARGET));
    assert_eq!(f.pace, Paced);
    assert!(!f.observe(28, TARGET));
    f.submitted(u64::MAX, Duration::from_millis(580));
    f.submitted(0, Duration::from_millis(600));
    assert!(f.observe(u64::MAX, TARGET));
    assert!(f.observe(0, TARGET));
}
