//! Hold the clock, facade lighting and camera constant when testing street lights.
use super::*;

pub(super) fn compare(
    map: &mut NativeScenery,
    gpu: &HostGpu,
    lit: &[Sample],
    mut first: u64,
    out: &Path,
    label: &str,
) -> Value {
    let mut report = json!({});
    map.set_street_lights(false);
    for i in [6, 5, 4] {
        let phase = PHASES[i];
        let dark = sample(map, gpu, phase, first);
        first += phase.frames();
        save(out, label, &format!("no-streets-{}", phase.name()), &dark);
        report[phase.name()] = json!({
            "changed":difference(&lit[i].pixels,&dark.pixels),
            "draws_on": lit[i].data["peak_draws"], "off": dark.data
        });
    }
    map.set_street_lights(true);
    let again = sample(map, gpu, Phase::Night, first);
    first += Phase::Night.frames();
    report["repeat_drift"] = json!(difference(&lit[6].pixels, &again.pixels));
    let down = sample(map, gpu, Phase::Streets, first);
    save(out, label, "streets", &down);
    map.set_street_lights(false);
    let dark = sample(map, gpu, Phase::Streets, first + Phase::Streets.frames());
    save(out, label, "no-streets", &dark);
    report["oblique"] = json!({"changed":difference(&down.pixels,&dark.pixels), "off":dark.data});
    report
}

fn save(out: &Path, label: &str, name: &str, frame: &Sample) {
    image::save_buffer(
        out.join(format!("{label}-{name}.png")),
        &frame.pixels,
        640,
        360,
        image::ColorType::Rgba8,
    )
    .unwrap();
}

pub(super) fn verify(report: &Value, pinned: bool) {
    let changed = |phase: &str| report[phase]["changed"].as_u64().unwrap();
    assert_eq!(changed("return"), 0);
    // Unoccluded viewport markers light up entire blocks behind the skyline.
    assert!((100..2000).contains(&changed("night")), "{report}");
    assert!((1..changed("night")).contains(&changed("dusk")));
    assert!(changed("oblique") > 100);
    let night = &report["night"];
    let off = &night["off"];
    assert!(night["draws_on"].as_u64().unwrap() > off["peak_draws"].as_u64().unwrap());
    if pinned {
        assert_eq!(report["repeat_drift"], 0);
        assert_eq!(off["reads"], 0);
        assert!(off["upload_bytes"].as_u64().unwrap() < 1024);
    }
}
