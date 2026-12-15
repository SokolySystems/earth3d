use super::*;
use MapScope::{Compact, Vector};

#[test]
fn shared_vector_is_charged_once_and_pause_keeps_both_receipts_inactive() {
    let f = Shared::new();
    let dir = f.neighbor([-74., 40.70, -73.85, 40.81], Vec::new());
    fs::remove_file(dir.join("buildings.pmtiles")).unwrap();
    let options = Options::default();
    let plan = f.plan_route(&local(), options);
    assert!(!f.site._temp.path().join("library").exists());
    assert_eq!(plan.regions.len(), 2);
    assert!(plan.gaps.is_empty());
    let first = plan.regions[0].transfer_bytes;
    let second = fs::metadata(dir.join("landmarks.pmtiles")).unwrap().len();
    assert_eq!(plan.selected_bytes, first + second);
    let paused = f.install_route(options, first).unwrap();
    assert_eq!(paused.next_bytes, Some(second));
    assert_eq!(paused.transferred_bytes, first);
    assert!(f.library.subscriptions_blocking(SIM).unwrap().is_empty());
    let done = f.install_route(options, second).unwrap();
    assert_eq!(done.reused_bytes, first);
    assert_eq!(done.transferred_bytes, second);
    assert!(done.installed);
    assert_eq!(f.library.storage_blocking().unwrap().objects, 3);
    let weaker = Options {
        approach: Vector,
        ..options
    };
    let repeat = f.install_route(weaker, 0).unwrap();
    assert!(
        repeat
            .regions
            .iter()
            .all(|r| r.scope == Compact && r.requested == Vector)
    );
    fs::remove_dir_all(&f.base).unwrap();
    let audit = || {
        f.library
            .route_blocking(SIM, &local(), options, RouteSource::Installed)
    };
    let offline = audit().unwrap();
    assert_eq!(offline.reused_bytes, plan.selected_bytes);
    assert_eq!(offline.regions.len(), 2);
    assert!(offline.installed);
    let path = fs::read_dir(f.site._temp.path().join("library/earth3d-v1/objects"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(path, b"corrupt").unwrap();
    assert!(audit().is_err());
}

#[test]
fn combined_quota_precedes_fetch_and_fitting_keeps_vectors_and_existing_detail() {
    let f = Shared::new();
    f.neighbor([-74., 40.70, -73.85, 40.81], Vec::new());
    let options = Options::default();
    let plan = f.plan_route(&local(), options);
    let limit = plan.regions[0].transfer_bytes + 1;
    f.library.set_quota_blocking(limit).unwrap();
    for id in [REGION, SECOND] {
        assert!(
            f.library
                .plan_blocking(SIM, id, Compact, f.source())
                .unwrap()
                .fits()
        );
    }
    assert!(!f.plan_route(&local(), options).fits);
    assert!(
        f.install_route(options, u64::MAX)
            .unwrap_err()
            .to_string()
            .contains("quota")
    );
    assert_eq!(f.library.storage_blocking().unwrap().objects, 0);
    let fit = Options {
        fit_quota: true,
        ..options
    };
    let plan = f.plan_route(&local(), fit);
    assert!(plan.fits);
    assert_eq!(plan.regions[0].scope, Compact);
    assert_eq!(plan.regions[1].scope, Vector);
    assert_eq!(plan.regions[1].transfer_bytes, 0);
    let done = f.install_route(fit, limit).unwrap();
    assert_eq!(plan.transfer_bytes, done.transferred_bytes);
    assert!(done.installed);
    let next = f.plan_route(&local(), fit);
    assert_eq!(next.transfer_bytes, 0);
    assert_eq!(next.regions[0].existing, Some(Compact));
    assert_eq!(next.regions[0].scope, Compact);
}

#[test]
fn centreline_gaps_exclude_nearby_regions_and_use_signed_clip_instead_of_box() {
    let f = Shared::new();
    let line = |height| [fix(-74.4, 40.75, height), fix(-73.5, 40.75, height)];
    let cruise = f.plan_route(&line(6000.), narrow());
    assert_eq!(cruise.regions[0].scope, Vector);
    assert_eq!(cruise.gaps.len(), 2);
    let covered = cruise.gaps[1].start_m - cruise.gaps[0].end_m;
    assert!((10_000.0..10_300.).contains(&covered));
    let low = f.plan_route(&line(900.), narrow());
    assert_eq!(low.regions[0].scope, Compact);
    let outside = [fix(-73.8, 40.75, 400.), fix(-73.7, 40.75, 400.)];
    f.neighbor(
        [-73.85, 40.70, -73.65, 40.90],
        vec![
            [-73.85, 40.90],
            [-73.65, 40.90],
            [-73.65, 40.70],
            [-73.85, 40.90],
        ],
    );
    let short = [outside[0], fix(-73.75, 40.75, 400.)];
    assert!(f.plan_route(&short, narrow()).regions.is_empty());
    let corridor = Options {
        corridor_m: 6_000.,
        ..narrow()
    };
    let near = f.plan_route(&short, corridor);
    assert_eq!(near.regions.len(), 1);
    assert_eq!(near.regions[0].region, SECOND);
    assert_eq!(near.gaps[0].start_m, 0.);
    assert_eq!(near.gaps[0].end_m, near.length_m);
}

#[test]
fn date_line_merges_both_signed_sides_with_no_transpacific_detour() {
    let mut f = Shared::new();
    f.neighbor([-180., -0.2, -179.8, 0.2], Vec::new());
    let path = f.site.dist.join("manifest.json");
    let mut manifest: RegionManifest = json(&fs::read(&path).unwrap()).unwrap();
    manifest.bounds = [179.8, -0.2, 180., 0.2];
    let raw = serde_json::to_vec(&manifest).unwrap();
    f.site.policy["manifest_sha256"] = json!(digest(&raw));
    fs::write(path, raw).unwrap();
    f.site.sign().unwrap();
    let route = [fix(179.9, 0., 3000.), fix(-179.9, 0., 3000.)];
    let result = f.plan_route(&route, narrow());
    assert_eq!(result.regions.len(), 2);
    assert!((result.length_m - 22_263.898).abs() < 0.01);
    assert!(result.gaps.is_empty());
}

#[test]
fn invalid_geometry_or_untrusted_index_never_activates_a_region() {
    let f = Shared::new();
    let plan = |points: &[Waypoint]| {
        f.library
            .route_blocking(SIM, points, narrow(), RouteSource::Plan(Path::new(&f.base)))
    };
    let a = local()[0];
    for b in [
        a,
        fix(181., 40., 10.),
        fix(-74., 91., 0.),
        fix(-73., 40., f64::NAN),
    ] {
        assert!(plan(&[a, b]).is_err());
    }
    f.site.rotate();
    f.site.sign().unwrap();
    assert!(plan(&local()).is_err());
    assert!(f.install_route(narrow(), u64::MAX).is_err());
    assert_eq!(f.library.storage_blocking().unwrap().objects, 0);
}
