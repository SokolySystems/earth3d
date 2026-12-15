//! Matched host device, terrain, projection, simulated clock and scene passes.

use super::*;

mod air;
mod cities;
mod city;
mod coverage;
mod landmark;
mod streets;

fn region() -> Region {
    let root = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_ROOT").unwrap());
    let trust = PathBuf::from(std::env::var_os("SIMULATE_EARTH3D_TRUST").unwrap());
    Region::open_blocking(&root, &trust, "nyc-midtown").unwrap()
}

#[test]
#[ignore = "requires a signed Midtown compact subscription with versioned meshes"]
fn budget_and_decoder_control_admission() {
    let region = region();
    let options = |budget, tier, preferred| NativeOptions {
        budget,
        tier,
        preferred,
    };
    let tier = CockpitDeviceTier::Desktop;
    let mesh = |budget: &ReadBudget| {
        region.select_format(&options(budget.clone(), tier, BuildingFormat::Mlt))
    };
    let budget = ReadBudget::new(2, 512 * 1024).unwrap();
    assert_eq!(mesh(&budget).unwrap(), BuildingFormat::Mvt);
    let too_small = ReadBudget::new(1, 1024).unwrap();
    assert!(matches!(
        mesh(&too_small),
        Err(PreviewError::RangeLimit { .. })
    ));
    let desktop = ReadBudget::for_tier(CockpitDeviceTier::Desktop);
    let expected = if cfg!(feature = "mlt") {
        BuildingFormat::Mlt
    } else {
        BuildingFormat::Mvt
    };
    assert_eq!(mesh(&desktop).unwrap(), expected);
    assert_eq!(
        region
            .select_format(&options(desktop.clone(), tier, BuildingFormat::Mvt))
            .unwrap(),
        BuildingFormat::Mvt
    );
    for tier in [CockpitDeviceTier::Browser, CockpitDeviceTier::Handheld] {
        assert_eq!(
            region
                .select_format(&options(desktop.clone(), tier, BuildingFormat::Mlt))
                .unwrap(),
            BuildingFormat::Mvt
        );
    }
    assert_eq!(desktop.stats(), ReadStats::default());
}

struct Sample {
    pixels: Vec<u8>,
    data: Value,
}

fn sample(map: &mut NativeScenery, gpu: &HostGpu, phase: Phase, first: u64) -> Sample {
    map.set_daylight(&phase.sky()).unwrap();
    let before = map.read_stats();
    let mut times = Vec::new();
    let mut uploads = 0u64;
    let mut max_upload = 0;
    let mut peak_pools = 0;
    let mut peak_vectors = 0;
    let mut draws = 0;
    let mut cpu = 0u128;
    for local in 0..phase.frames() {
        let ns = (first + local) * 1_000_000_000 / 60;
        let pose = phase.eye(local, ns);
        let start = Instant::now();
        map.render(Duration::from_nanos(ns), pose).unwrap();
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        times.push(start.elapsed().as_micros());
        let stats = map.frame_stats();
        let pools = map.scenery_stats().unwrap().pools;
        peak_pools = peak_pools.max(pools.bytes());
        peak_vectors = peak_vectors.max(pools.vectors);
        uploads = uploads.saturating_add(stats.upload_bytes);
        max_upload = max_upload.max(stats.upload_bytes);
        draws = draws.max(stats.draws);
        cpu += stats.cpu().as_micros();
    }
    let after = map.read_stats();
    assert_eq!(after.failed, 0);
    assert!(map.color_view().is_some());
    let pixels = map.read_rgba_blocking().unwrap();
    assert_eq!(pixels.len(), 640 * 360 * 4);
    let first_frame = times[0];
    times.sort_unstable();
    let percentile = |p: usize| times[(p * times.len()).div_ceil(100) - 1];
    let data = json!({
        "name":phase.name(),"frames":times.len(),"first_frame_us":first_frame,
        "p50_us":percentile(50),"p95_us":percentile(95),"p99_us":percentile(99),
        "max_us":times.last(),"over_60hz":times.iter().filter(|t| **t>16_666).count(),
        "mean_stage_cpu_us":cpu/phase.frames() as u128,"peak_draws":draws,
        "peak_pool_bytes":peak_pools,"peak_vector_slab_bytes":peak_vectors,
        "upload_bytes":uploads,"peak_upload_bytes":max_upload,
        "reads":after.reads.wrapping_sub(before.reads),"bytes":after.bytes.wrapping_sub(before.bytes)
    });
    Sample { pixels, data }
}

fn native_tier() -> CockpitDeviceTier {
    match std::env::var("SIMULATE_NATIVE_TIER").as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("desktop") => CockpitDeviceTier::Desktop,
        Ok("handheld") => CockpitDeviceTier::Handheld,
        Ok("browser") => CockpitDeviceTier::Browser,
        _ => panic!("SIMULATE_NATIVE_TIER must be desktop, handheld or browser"),
    }
}

fn run(
    gpu: &HostGpu,
    region: &Region,
    workers: &tokio::runtime::Runtime,
    scenery: Arc<CatalogScenery>,
    requested: BuildingFormat,
    label: &str,
    out: &Path,
) -> (Vec<Sample>, Value) {
    let budget = ReadBudget::new(2, 2 * 1024 * 1024).unwrap();
    let mut map = region
        .native_scenery(
            gpu.clone(),
            workers.handle().clone(),
            [640, 360],
            scenery,
            NativeOptions {
                tier: native_tier(),
                preferred: requested,
                budget: budget.clone(),
            },
        )
        .unwrap();
    // Count pool allocations without changing drape quality or throttling admission.
    map.set_scenery_budget(Some(crate::SceneryBudget {
        resident_bytes: u64::MAX,
        upload_bytes: u64::MAX,
        reserved_bytes: 0,
        late_upload_reserve: 0,
        adaptive_drapes: false,
    }));
    let format = map.format();
    let zoom = map.pinned_building_zoom();
    let mut samples = vec![];
    let mut first = 0;
    for phase in PHASES {
        let captured = sample(&mut map, gpu, phase, first);
        image::save_buffer(
            out.join(format!("{label}-{}.png", phase.name())),
            &captured.pixels,
            640,
            360,
            image::ColorType::Rgba8,
        )
        .unwrap();
        samples.push(captured);
        first += phase.frames();
    }
    let stats = budget.stats();
    let shared_lights = format == BuildingFormat::Mlt && region.mesh_has_streets();
    let emission = (format == BuildingFormat::Mlt || label == "mvt")
        .then(|| compare_emission(&mut map, gpu, &samples, first, out, label));
    drop(map);
    assert_eq!(stats.failed, 0);
    assert!(stats.peak_reads <= 2 && stats.peak_bytes <= budget.capacity_bytes() as usize);
    let warm_bytes: u64 = samples
        .iter()
        .skip(1)
        .map(|s| s.data["upload_bytes"].as_u64().unwrap())
        .sum();
    let warm_peak = samples
        .iter()
        .skip(1)
        .map(|s| s.data["peak_upload_bytes"].as_u64().unwrap())
        .max()
        .unwrap();
    let report = json!({"pinned_building_zoom":zoom,"embedded_streets":shared_lights,"warm_upload_bytes":warm_bytes,"warm_peak_upload_bytes":warm_peak,
        "requested":format!("{requested:?}"),"selected":format!("{format:?}"),"emission":emission,
        "archive":summary(stats),"phases":samples.iter().map(|s|&s.data).collect::<Vec<_>>()});
    (samples, report)
}

// Keep the toggles outside the measured flight. Re-use the same loaded tiles
// and sun directions so ground shading cannot masquerade as light from walls.
fn compare_emission(
    map: &mut NativeScenery,
    gpu: &HostGpu,
    lit: &[Sample],
    mut first: u64,
    out: &Path,
    label: &str,
) -> Value {
    map.set_window_lights(false);
    let mut report = json!({});
    for i in [4, 5, 6] {
        let phase = PHASES[i];
        let ambient = sample(map, gpu, phase, first);
        first += phase.frames();
        image::save_buffer(
            out.join(format!(
                "{}ambient-{}.png",
                if label == "mvt" { "mvt-" } else { "" },
                phase.name()
            )),
            &ambient.pixels,
            640,
            360,
            image::ColorType::Rgba8,
        )
        .unwrap();
        let brighter = lit[i]
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .zip(ambient.pixels.as_chunks::<4>().0)
            .filter(|(a, b)| {
                a.iter()
                    .zip(*b)
                    .take(3)
                    .any(|(x, y)| x.saturating_sub(*y) > 24)
            })
            .count();
        report[phase.name()] = json!({"brighter_pixels":brighter, "ambient":ambient.data});
    }
    map.set_window_lights(true);
    let again = sample(map, gpu, Phase::Night, first);
    report["repeat_drift"] = json!(difference(&lit[6].pixels, &again.pixels));
    report["repeat"] = again.data;
    if std::env::var_os("SIMULATE_REQUIRE_STREETS").is_some() || require_embedded() {
        report["streets"] =
            streets::compare(map, gpu, lit, first + Phase::Night.frames(), out, label);
    }
    report
}

// Restrict the brightness comparison to visible buildings at the same pose.
// A dark sky or ground alone must never satisfy the night check.
fn night_ratio(view: &[Sample], blank: &[Sample]) -> f64 {
    let channels = |p: &[u8; 4]| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]);
    let mut day = 0;
    let mut night = 0;
    for ((lit, dark), base) in view[4]
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(view[6].pixels.as_chunks::<4>().0)
        .zip(blank[4].pixels.as_chunks::<4>().0)
    {
        if difference(lit, base) == 1 {
            day += channels(lit);
            night += channels(dark);
        }
    }
    assert!(day > 0);
    night as f64 / day as f64
}

#[test]
#[ignore = "requires a GPU and signed nyc-midtown subscription"]
fn native_building_comparison() {
    let mut region = region();
    let out = PathBuf::from(std::env::var_os("SIMULATE_VISUAL_OUT_DIR").unwrap());
    let gpu = host();
    let workers = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let (scenery, ground) = benchmark_ground(&region);
    let draw = |r: &Region, requested, label: &str| {
        run(&gpu, r, &workers, scenery.clone(), requested, label, &out)
    };
    let (vectors, mvt) = draw(&region, BuildingFormat::Mvt, "mvt");
    let (meshes, mlt) = draw(&region, BuildingFormat::Mlt, "mlt");
    region.layer["layout"] = json!({"visibility":"none"});
    let (blank, control) = draw(&region, BuildingFormat::Mvt, "control");
    let mut comparisons = vec![];
    for (i, phase) in PHASES.iter().enumerate() {
        let v = &vectors[i].pixels;
        let m = &meshes[i].pixels;
        let b = &blank[i].pixels;
        comparisons.push(json!({"name":phase.name(),"mvt_visible":difference(v,b),
            "mlt_visible":difference(m,b),"different":difference(v,m)}));
    }
    let ratios = [night_ratio(&vectors, &blank), night_ratio(&meshes, &blank)];
    let drift =
        [&vectors, &meshes, &blank].map(|frames| difference(&frames[0].pixels, &frames[4].pixels));
    let report = json!({"ground":ground,"tier":format!("{:?}", native_tier()),
        "return_drift":{"mvt":drift[0],"mesh_request":drift[1],"control":drift[2]},"night_to_day_rgb":{"mvt":ratios[0],"mesh_request":ratios[1]},
        "release":region.release_id(),"attribution":region.attribution(),
        "adapter":gpu.adapter.get_info().name,"viewport":[640,360],"simulation_hz":60,
        "mvt":mvt,"mesh_request":mlt,"control":control,"comparisons":comparisons});
    std::fs::write(
        out.join("native.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    assert!(ratios.iter().all(|r| (0.0..0.6).contains(r)), "{ratios:?}");
    if ground["source"] == "pmtiles" {
        assert!(drift.iter().all(|v| *v < 1000), "return drift: {drift:?}");
        verify_vector_cache(&mvt);
    }
    assert_eq!(control["archive"]["reads"], 0);
    assert!(mvt["archive"]["reads"].as_u64().unwrap() > 0);
    for i in [0, 1, 2, 4] {
        assert!(
            comparisons[i]["mvt_visible"].as_u64().unwrap() > 2000,
            "{comparisons:?}"
        );
        assert!(
            comparisons[i]["mlt_visible"].as_u64().unwrap() > 2000,
            "{comparisons:?}"
        );
    }
    for field in ["mvt_visible", "mlt_visible"] {
        assert_eq!(comparisons[3][field], 0);
    }
    verify_formats(&mvt, &mlt, &comparisons, ground["source"] == "pmtiles");
    if std::env::var_os("SIMULATE_REQUIRE_COMPACT").is_some() {
        assert_eq!(ground["dem_zoom"], 13);
        assert_ne!(native_tier(), CockpitDeviceTier::Desktop);
        // A finer covering can reduce traffic by clipping the distant skyline.
        let flyby = &comparisons[1];
        for field in ["mvt_visible", "mlt_visible"] {
            assert!(flyby[field].as_u64().unwrap() > 80_000, "{flyby}");
        }
        verify_compact(&mvt);
        verify_compact(&mlt);
    }
}

fn verify_compact(run: &Value) {
    assert_eq!(run["selected"], "Mvt");
    assert_eq!(run["pinned_building_zoom"], 14);
    let returned = &run["phases"][4];
    assert!(
        returned["peak_upload_bytes"].as_u64().unwrap() < 12 << 20,
        "{returned}"
    );
    assert!(
        returned["upload_bytes"].as_u64().unwrap() < 22 << 20,
        "{returned}"
    );
    assert!(returned["bytes"].as_u64().unwrap() < 1 << 20, "{returned}");
    assert!(returned["reads"].as_u64().unwrap() <= 10, "{returned}");
    let pool_mib = match native_tier() {
        CockpitDeviceTier::Browser => 144,
        _ => 64,
    };
    for phase in run["phases"].as_array().unwrap() {
        let vector = phase["peak_vector_slab_bytes"].as_u64().unwrap();
        let pools = phase["peak_pool_bytes"].as_u64().unwrap();
        assert!((1..24 << 20).contains(&vector), "{phase}");
        assert!((vector..pool_mib << 20).contains(&pools), "{phase}");
    }
}

fn verify_vector_cache(mvt: &Value) {
    let phases = &mvt["phases"];
    let returned = &phases[4];
    if native_tier() == CockpitDeviceTier::Desktop {
        assert_eq!(returned["reads"], 0);
        if require_embedded() {
            // Turning the head must not rewrite a dense Midtown block as
            // adjacent terrain leaves or returns to the frame.
            let turn = &phases[2];
            assert!(
                turn["peak_upload_bytes"].as_u64().unwrap() < 2 << 20,
                "{turn}"
            );
        }
    } else {
        // Both constrained tiers put MapLibre under low memory pressure. An
        // out-of-coverage excursion may evict buildings, but coming back must
        // cost no more archive I/O than a single cold load of the same view.
        for field in ["bytes", "reads"] {
            assert!(
                returned[field].as_u64().unwrap() <= phases[0][field].as_u64().unwrap(),
                "{returned}"
            );
        }
    }
    for i in [5, 6] {
        assert_eq!(phases[i]["reads"], 0);
        assert!(phases[i]["upload_bytes"].as_u64().unwrap() < 1 << 20);
    }
}

fn require_embedded() -> bool {
    std::env::var_os("SIMULATE_REQUIRE_EMBEDDED_STREETS").is_some()
}

fn verify_formats(mvt: &Value, mlt: &Value, comparisons: &[Value], pinned: bool) {
    let first = &comparisons[0];
    let require_windows = std::env::var_os("SIMULATE_REQUIRE_WINDOWS").is_some();
    let vector_windows = std::env::var_os("SIMULATE_REQUIRE_VECTOR_WINDOWS").is_some();
    verify_emission(mvt, vector_windows, pinned);
    if require_embedded() {
        assert_eq!(
            mlt["embedded_streets"], true,
            "expected a shared mesh and street layer source"
        );
    }
    if mlt["selected"] == "Mlt" {
        verify_emission(mlt, require_windows, pinned);
        verify_mesh_uploads(mlt, pinned);
        if mlt["embedded_streets"] == true && pinned && mlt["emission"]["streets"].is_object() {
            // A second Midtown footprint source would cost about 1.5 MB more.
            let archive = &mlt["archive"];
            assert!(archive["bytes"].as_u64().unwrap() < 3 << 20, "{archive}");
        }
        assert!(first["different"].as_u64().unwrap() > 1000);
    } else {
        assert!(!require_windows, "mesh window test requires MLT");
        assert!(comparisons[6]["different"].as_u64().unwrap() < 1000);
        assert!(first["different"].as_u64().unwrap() < 1000);
    }
}

fn verify_emission(run: &Value, required: bool, pinned: bool) {
    let report = &run["emission"];
    if let Some(streets) = report.get("streets") {
        streets::verify(streets, pinned);
    }
    let brighter = |phase: &str| report[phase]["brighter_pixels"].as_u64().unwrap();
    if required {
        assert!(brighter("night") > 1000 && brighter("night") > brighter("dusk"));
        assert!(brighter("dusk") > 0);
        let night = &run["phases"][6];
        let ambient = &report["night"]["ambient"];
        assert_eq!(night["peak_draws"], ambient["peak_draws"]);
        if pinned {
            assert_eq!(night["reads"], 0);
            assert_eq!(
                night["upload_bytes"].as_u64().unwrap(),
                ambient["upload_bytes"].as_u64().unwrap() + 16
            );
        }
    }
    if pinned {
        assert_eq!(brighter("return"), 0);
        assert_eq!(report["repeat_drift"], 0);
        for stats in [&report["night"]["ambient"], &report["repeat"]] {
            assert_eq!(stats["reads"], 0);
            assert!(stats["upload_bytes"].as_u64().unwrap() < 1 << 20);
        }
    }
}

fn verify_mesh_uploads(mlt: &Value, pinned: bool) {
    // The moving camera and the warm twilight transitions must not
    // continuously re-upload the same buildings under pool pressure.
    for (i, limit) in [(1, 64 << 20), (5, 1 << 20), (6, 1 << 20)] {
        let phase = &mlt["phases"][i];
        assert!(phase["upload_bytes"].as_u64().unwrap() < limit, "{phase}");
    }
    if pinned {
        // Include view changes and the entire return. A single global
        // mesh re-ground would exceed the peak even if the flyby is quiet.
        assert!(
            mlt["warm_peak_upload_bytes"].as_u64().unwrap() < 8 << 20,
            "{mlt}"
        );
        assert!(
            mlt["warm_upload_bytes"].as_u64().unwrap() < 48 << 20,
            "{mlt}"
        );
    }
}
