use super::CityLight;

#[test]
fn dusk_brightens_lamps_without_intermediate_overshoot() {
    let gain = |e| CityLight::at_elevation(e, -6., 2.);
    assert_eq!(gain(20.).emission, 0.);
    assert_eq!(gain(-2.).streets, 0.5);
    assert_eq!(gain(-20.).emission, 1.);
    let mut previous = gain(5.);
    for i in 0..1500 {
        let current = gain(5. - f64::from(i) / 100.);
        assert!(current.daylight <= previous.daylight);
        assert!(current.streets >= previous.streets);
        assert!(current.emission >= previous.emission);
        assert!((current.emission + current.daylight - 1.).abs() <= 1. / 2048.);
        assert!((current.streets + current.daylight - 1.).abs() <= 1. / 128.);
        previous = current;
    }
}

#[test]
fn unknown_or_reversed_sky_does_not_light_the_city() {
    for (e, n, d) in [
        (f64::NAN, -6., 2.),
        (0., 0., 0.),
        (-90., 2., -6.),
        (1., -6., f64::INFINITY),
    ] {
        let light = CityLight::at_elevation(e, n, d);
        assert_eq!(
            (light.daylight, light.emission, light.streets),
            (1., 0., 0.)
        );
    }
}
