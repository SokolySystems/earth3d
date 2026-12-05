use super::*;

fn water_crossing(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| {
            let u = (i as f32) / ((len - 1) as f32);
            if (0.2..0.8).contains(&u) { 0.0 } else { 4.0 }
        })
        .collect()
}

#[test]
fn long_water_crossing_is_cable_stayed() {
    assert_eq!(
        classify_style(&water_crossing(60), 1200.0),
        BridgeStyle::CableStayed
    );
}

#[test]
fn short_water_crossing_stays_beam_on_piers() {
    assert_eq!(
        classify_style(&water_crossing(20), 300.0),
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
    assert_eq!(classify_style(&profile, 300.0), BridgeStyle::Arch);
}

#[test]
fn flat_land_overpass_is_beam() {
    assert_eq!(classify_style(&[12.0; 40], 900.0), BridgeStyle::Beam);
}
