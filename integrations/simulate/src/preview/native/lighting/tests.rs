use super::*;

fn band() -> CelestialTwilight {
    CelestialTwilight {
        night_end_deg: -6.0,
        day_start_deg: 2.0,
        night_brightness: 0.08,
    }
}

#[test]
fn local_east_maps_to_positive_x_and_north_to_negative_y() {
    let d = 0.5_f64.sqrt();
    let east = local_light(0.0, 0.0, [d, d, 0.0], band());
    let north = local_light(0.0, 0.0, [d, 0.0, d], band());
    assert_eq!((east.azimuth, east.polar), (270.0, 45.0));
    assert_eq!((north.azimuth, north.polar), (180.0, 45.0));
    assert_eq!(east.intensity, 0.5);
}

#[test]
fn the_same_sun_moves_below_the_opposite_horizon() {
    let sun = [1.0, 0.0, 0.0];
    let noon = local_light(0.0, 0.0, sun, band());
    let dusk = local_light(0.0, 92.0, sun, band());
    let midnight = local_light(0.0, 180.0, sun, band());
    assert_eq!(
        [noon.streets, dusk.streets, midnight.streets],
        [0.0, 0.5, 1.0]
    );
    assert_eq!(noon.polar, 0.0);
    assert!(noon.intensity < dusk.intensity && dusk.intensity < midnight.intensity);
    assert_eq!(midnight.polar, 180.0);
    assert_eq!(midnight.intensity, 0.96);
    assert_eq!(
        [noon.emission, dusk.emission, midnight.emission],
        [0.0, 0.5, 1.0]
    );
}
