use super::*;

#[test]
#[ignore = "requires a GPU, loopback and signed NYC–Boston ground and city subscriptions"]
fn night_flight_with_background_install() {
    let (out, workers, gpu, ground, cities) = fixture();
    for preferred in [BuildingFormat::Mvt, BuildingFormat::Mlt] {
        if !cfg!(feature = "mlt") && preferred == BuildingFormat::Mlt {
            continue;
        }
        let mut result =
            json!({"gpu":gpu.adapter.get_info().name,"attribution":cities.attribution()});
        let mut reference = None;
        for (name, ceiling) in [
            ("offline", 0),
            ("ordinary", 625_000),
            ("constrained", 62_500),
        ] {
            let options = NativeOptions {
                tier: CockpitDeviceTier::Desktop,
                preferred,
                budget: ReadBudget::new(2, 2 << 20).unwrap(),
            };
            let mut map = cities
                .native_scenery_with_budget(
                    gpu.clone(),
                    workers.handle().clone(),
                    SIZE,
                    ground.scenery.clone(),
                    options,
                    Some(pacing::LIMIT),
                )
                .unwrap();
            assert_eq!(map.format(), preferred);
            assert!(map.set_city_streaming(CityStreaming {
                bytes_per_second: NonZeroU64::new(RATE),
                prioritize_view: true,
            }));
            map.set_daylight(&Phase::Night.sky_at(MIDTOWN.0[0], MIDTOWN.0[1]))
                .unwrap();
            let (data, pixels) = replay_blocking(&mut map, &gpu, ceiling);
            let frames = data["frames"].as_array().unwrap();
            if ceiling > 0 {
                assert!(
                    frames
                        .iter()
                        .any(|f| f["active"] == true && f["rate"] == 62_500)
                );
                assert!(
                    data["elapsed_us"].as_u64().unwrap() * ceiling
                        >= (data["bytes"].as_u64().unwrap() - 16384) * 1_000_000
                );
            }
            assert_eq!(frames.last().unwrap()["waiting"], 0);
            let drift = difference(reference.get_or_insert_with(|| pixels.clone()), &pixels);
            result[name] = data;
            result[name]["drift"] = json!(drift);
            let file = out.join(format!("flight-download-{preferred:?}-{name}.png"));
            image::save_buffer(file, &pixels, SIZE[0], SIZE[1], image::ColorType::Rgba8).unwrap();
        }
        let file = out.join(format!("flight-download-{preferred:?}.json"));
        std::fs::write(file, serde_json::to_vec_pretty(&result).unwrap()).unwrap();
        assert!(result["ordinary"]["drift"].as_u64().unwrap() < 1000);
        assert!(result["constrained"]["drift"].as_u64().unwrap() < 1000);
    }
}
