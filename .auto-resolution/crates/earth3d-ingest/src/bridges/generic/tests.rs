use super::*;

fn water_crossing(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| {
            let u = (i as f32) / ((len - 1) as f32);
            if (0.2..0.8).contains(&u) { 0.0 } else { 4.0 }
        })
        .collect()
}

/// Water to both sides of every station: the structure crosses it.
fn open_water(_station: usize, _reach_m: f64) -> Option<[f32; 2]> {
    Some([0.0, 0.0])
}

/// Water on one hand and the bank on the other: the structure follows a shore.
fn shore(_station: usize, _reach_m: f64) -> Option<[f32; 2]> {
    Some([0.0, 6.0])
}

/// Low ground under the axis from one raised end to the other, as under a trestle built just off
/// a river bank.
fn low_between_banks(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| if i < 8 || i + 8 >= len { 5.0 } else { 0.5 })
        .collect()
}

#[test]
fn long_water_crossing_is_cable_stayed() {
    assert_eq!(
        classify_style(&water_crossing(60), 1200.0, &open_water),
        BridgeStyle::CableStayed
    );
}

#[test]
fn long_trestle_following_a_shore_stays_beam() {
    let profile = low_between_banks(120);
    assert_eq!(classify_style(&profile, 2400.0, &shore), BridgeStyle::Beam);
    assert_eq!(
        classify_style(&profile, 2400.0, &open_water),
        BridgeStyle::CableStayed,
        "the same profile over open water is a crossing"
    );
}

#[test]
fn a_channel_narrower_than_its_flank_reach_is_not_open_water() {
    // Both banks of a narrow channel followed lengthwise lie within the reach of the flanks.
    let banks_beside = |_: usize, reach_m: f64| {
        Some(if reach_m > 100.0 {
            [6.0, 6.0]
        } else {
            [0.0, 0.0]
        })
    };
    assert_eq!(
        classify_style(&low_between_banks(120), 2400.0, &banks_beside),
        BridgeStyle::Beam
    );
}

#[test]
fn water_in_patches_a_girder_clears_stays_beam() {
    let profile: Vec<f32> = (0..60)
        .map(|i| {
            if matches!(i, 8..=19 | 24..=35 | 40..=51) {
                0.0
            } else {
                4.0
            }
        })
        .collect();
    assert_eq!(
        classify_style(&profile, 1200.0, &open_water),
        BridgeStyle::Beam
    );
}

#[test]
fn water_without_a_far_bank_stays_beam() {
    let profile: Vec<f32> = (0..60).map(|i| if i < 10 { 4.0 } else { 0.0 }).collect();
    assert_eq!(
        classify_style(&profile, 1200.0, &open_water),
        BridgeStyle::Beam
    );
}

#[test]
fn unsampled_flanks_do_not_raise_towers() {
    assert_eq!(
        classify_style(&water_crossing(60), 1200.0, &|_, _| None),
        BridgeStyle::Beam
    );
}

#[test]
fn short_water_crossing_stays_beam_on_piers() {
    assert_eq!(
        classify_style(&water_crossing(20), 300.0, &open_water),
        BridgeStyle::Beam
    );
}

#[test]
fn deep_dry_gorge_is_arch() {
    let profile: Vec<f32> = (0..30)
        .map(|i| {
            let u = (i as f32) / 29.0;
            120.0 - 4.0 * u * (1.0 - u) * 80.0
        })
        .collect();
    assert_eq!(
        classify_style(&profile, 300.0, &open_water),
        BridgeStyle::Arch
    );
}

#[test]
fn flat_land_overpass_is_beam() {
    assert_eq!(
        classify_style(&[12.0; 40], 900.0, &open_water),
        BridgeStyle::Beam
    );
}
