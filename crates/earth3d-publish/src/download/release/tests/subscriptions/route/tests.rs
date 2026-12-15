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
    let open = || f.library.open_route_blocking(SIM, &local(), options);
    let (offline, maps) = open().unwrap();
    assert_eq!(maps.len(), offline.regions.len());
    for (map, region) in maps.iter().zip(&offline.regions) {
        assert_eq!(map.verified().id(), region.release_id);
        assert_eq!(map.verified().scope(), region.scope);
    }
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
    assert!(open().is_err());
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
    let catalog = f
        .library
        .catalog_blocking(Some(Path::new(&f.base)))
        .unwrap();
    let signed = catalog.iter().find(|r| r.region == SECOND).unwrap();
    assert_eq!(
        signed.footprint,
        [
            [-73.85, 40.90],
            [-73.65, 40.90],
            [-73.65, 40.70],
            [-73.85, 40.90]
        ]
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

#[test]
fn ground_subscriptions_are_independent_of_cities_but_require_a_complete_pair() {
    use MapScope::Ground;
    let mut f = Shared::new();
    let path = f.site.dist.join("manifest.json");
    let mut manifest: RegionManifest = json(&fs::read(&path).unwrap()).unwrap();
    manifest.artifacts.clear();
    f.site.policy["layers"] = json!({});
    for (kind, name) in [
        (ArtifactKind::TerrainPmtiles, "terrain.pmtiles"),
        (ArtifactKind::ImageryPmtiles, "imagery.pmtiles"),
    ] {
        manifest.artifacts.push(archive(&f.site.dist, kind, name));
        f.site.policy["layers"][name] =
            json!({"origin":"generated","uses":["offline"],"share_alike":false});
        let raw = serde_json::to_vec(&manifest).unwrap();
        fs::write(&path, &raw).unwrap();
        f.site.policy["manifest_sha256"] = json!(digest(&raw));
        if kind == ArtifactKind::TerrainPmtiles {
            assert!(f.site.sign().is_err());
        }
    }
    f.site.policy["layers"]["terrain.pmtiles"]["uses"] = json!(["stream"]);
    assert!(f.site.sign().is_err());
    f.site.policy["layers"]["terrain.pmtiles"]["uses"] = json!(["offline"]);
    f.site.sign().unwrap();
    assert!(f.site.install(Vector, None).is_err());
    let opts = Options {
        fit_quota: true,
        ..narrow()
    };
    let plan = f.plan_route(&local(), opts);
    assert_eq!(plan.regions[0].scope, Ground);
    assert!(plan.ground_gaps.is_empty());
    assert_eq!(plan.vector_gaps[0].end_m, plan.length_m);
    f.library
        .set_quota_blocking(plan.selected_bytes - 1)
        .unwrap();
    assert!(!f.plan_route(&local(), opts).fits);
    assert!(f.install_route(opts, u64::MAX).is_err());
    f.library.set_quota_blocking(plan.selected_bytes).unwrap();
    assert!(f.install_route(opts, u64::MAX).unwrap().installed);
    fs::remove_dir_all(&f.base).unwrap();
    let cross = f
        .library
        .sync_blocking(BAG, REGION, Ground, Source::Installed(SIM))
        .unwrap();
    assert_eq!(cross.reused_bytes, plan.selected_bytes);
    let map = f.library.open_blocking(BAG, REGION).unwrap();
    let docs = map.documents().unwrap();
    let urls = docs.entry.urls.unwrap();
    assert!(urls.pmtiles.is_none() && urls.style.is_some() && urls.tilejson.is_some());
    assert_eq!(docs.style["terrain"]["source"], "ground");
    assert_eq!(docs.style["sources"]["ground"]["encoding"], "terrarium");
    assert_eq!(
        docs.style["sources"]["ground"]["url"],
        format!("pmtiles://.{}", urls.terrain_pmtiles.unwrap())
    );
    assert_eq!(
        docs.tilejson["pmtiles"],
        format!(".{}", urls.imagery_pmtiles.unwrap())
    );
    let offline = f
        .library
        .route_blocking(BAG, &local(), opts, RouteSource::Installed)
        .unwrap();
    assert!(offline.ground_gaps.is_empty());
    assert_eq!(offline.vector_gaps[0].start_m, 0.);
    assert_eq!(offline.vector_gaps[0].end_m, offline.length_m);
}

#[test]
fn quota_recomputes_ground_gaps_after_city_downgrade() {
    let f = super::super::tests::with_ground();
    let vector = f
        .library
        .plan_blocking(SIM, REGION, Vector, f.source())
        .unwrap();
    assert!(f.plan_route(&local(), narrow()).ground_gaps.is_empty());
    f.library.set_quota_blocking(vector.selected_bytes).unwrap();
    let fit = f.plan_route(
        &local(),
        Options {
            fit_quota: true,
            ..narrow()
        },
    );
    assert_eq!(fit.regions[0].scope, Vector);
    assert!(fit.vector_gaps.is_empty());
    assert_eq!(fit.ground_gaps[0].end_m, fit.length_m);
}

#[test]
fn removing_one_region_retains_its_siblings_vector_but_removing_the_app_releases_it() {
    let f = Shared::new();
    f.neighbor([-74., 40.70, -73.85, 40.81], Vec::new());
    let plan = f.install_route(Options::default(), u64::MAX).unwrap();
    let lib = &f.library;
    let report = lib.app_storage_blocking(SIM).unwrap();
    assert_eq!(report.usage.selected_bytes, plan.selected_bytes);
    assert_eq!(report.usage.exclusive_bytes, plan.selected_bytes);
    assert_eq!(report.usage.shared_bytes, 0);
    assert_eq!(report.regions.len(), 2);
    let vector = lib
        .plan_blocking(SIM, REGION, Vector, f.source())
        .unwrap()
        .selected_bytes;
    for row in &report.regions {
        assert_eq!(row.usage.shared_bytes, vector);
        assert_eq!(row.usage.exclusive_bytes, row.usage.selected_bytes - vector);
    }
    assert_eq!(report.regions[0].interest.region, REGION);
    let first = report.regions[0].usage.exclusive_bytes;
    lib.remove_blocking(SIM, REGION).unwrap();
    assert_eq!(
        lib.app_storage_blocking(SIM)
            .unwrap()
            .storage
            .reclaimable_bytes,
        first
    );
    assert_eq!(lib.purge_blocking().unwrap(), first);
    let remaining = lib.app_storage_blocking(SIM).unwrap();
    assert_eq!(remaining.regions[0].usage.shared_bytes, 0);
    assert_eq!(remaining.usage.exclusive_bytes, plan.selected_bytes - first);
    lib.open_blocking(SIM, SECOND).unwrap();
}

#[test]
fn app_view_excludes_foreign_interests_and_predicts_purge_across_games() {
    let f = Shared::new();
    let lib = &f.library;
    let all = lib.sync_blocking(SIM, REGION, Compact, f.source()).unwrap();
    let bag = lib
        .sync_blocking(BAG, REGION, Vector, Source::Installed(SIM))
        .unwrap();
    lib.set_interest_blocking(BAG, "private-place", Compact)
        .unwrap();
    lib.set_interest_blocking(SIM, REGION, Vector).unwrap();
    lib.set_quota_blocking(0).unwrap();
    let report = lib.app_storage_blocking(SIM).unwrap();
    assert_eq!(report.storage.quota_bytes, Some(0));
    assert_eq!(report.storage.stored_bytes, all.selected_bytes);
    assert_eq!(report.regions.len(), 1);
    let target = &report.regions[0].interest;
    assert!(target.pending);
    assert_eq!(target.scope, Vector);
    assert_eq!(target.active.as_ref().unwrap().scope, Compact);
    assert_eq!(report.usage.shared_bytes, bag.selected_bytes);
    assert_eq!(report.regions[0].usage.shared_bytes, bag.selected_bytes);
    let encoded = serde_json::to_string(&report).unwrap();
    assert!(!encoded.contains(BAG) && !encoded.contains("private-place"));
    assert!(lib.app_storage_blocking("../outside").is_err());
    lib.remove_blocking(SIM, REGION).unwrap();
    let exclusive = all.selected_bytes - bag.selected_bytes;
    assert_eq!(report.usage.exclusive_bytes, exclusive);
    assert_eq!(lib.purge_blocking().unwrap(), exclusive);
    assert_eq!(
        lib.app_storage_blocking(BAG).unwrap().usage.exclusive_bytes,
        bag.selected_bytes
    );
    assert!(lib.app_storage_blocking(SIM).unwrap().regions.is_empty());
}

#[test]
fn catalog_projects_only_trusted_distinct_offline_tiers_and_never_opens_payloads() {
    let f = Shared::new();
    let index = Some(Path::new(&f.base));
    let lib = &f.library;
    let mut catalog = lib.catalog_blocking(index).unwrap();
    let offer = catalog.pop().unwrap();
    assert_eq!(offer.region, REGION);
    assert_eq!(
        offer.tiers.iter().map(|t| t.scope).collect::<Vec<_>>(),
        [Vector, Compact]
    );
    assert!(lib.catalog_blocking(None).unwrap().is_empty());
    assert!(!f.site._temp.path().join("library").exists());
    let plan = lib.sync_blocking(SIM, REGION, Vector, f.source()).unwrap();
    assert_eq!(offer.tiers[0].archive_bytes, plan.selected_bytes);
    fs::remove_file(f.site.dist.join("landmarks.pmtiles")).unwrap();
    assert_eq!(lib.catalog_blocking(index).unwrap().len(), 1);
    assert_eq!(lib.catalog_blocking(None).unwrap()[0].tiers.len(), 2);
    fs::remove_file(&f.site.trust).unwrap();
    assert!(lib.catalog_blocking(index).unwrap().is_empty());
    assert!(lib.catalog_blocking(None).unwrap().is_empty());
    assert_eq!(lib.storage_blocking().unwrap().subscriptions, 1);
}

#[test]
fn local_geojson_keeps_elevation_and_matches_the_audited_track_without_private_fields() {
    use crate::library::route::{read_geojson_blocking, samples};
    let f = Shared::new();
    let path = f.site._temp.path().join("plan.geojson");
    let line = json!({"type":"LineString","coordinates":[[-74.,40.75,900.],[-73.95,40.75,480.]]});
    let feature = json!({"type":"Feature","geometry":line,"properties":{"pilot":"private-name"}});
    for route in [line, feature] {
        fs::write(&path, route.to_string()).unwrap();
        let points = read_geojson_blocking(&path).unwrap();
        assert_eq!(points[1].altitude_m, Some(480.));
        let report = f.plan_route(&points, narrow());
        let track = samples(&points).unwrap();
        assert_eq!(track.last().unwrap().distance_m, report.length_m);
        assert!(
            !serde_json::to_string(&report)
                .unwrap()
                .contains("private-name")
        );
    }
    for malformed in [
        json!([]),
        json!([[0., 0.], [0.]]),
        json!([[0., 0.], [180.1, 0.]]),
        json!([[0., 0.], [0., 0., 0., 0.]]),
    ] {
        fs::write(
            &path,
            json!({"type":"LineString","coordinates":malformed}).to_string(),
        )
        .unwrap();
        assert!(read_geojson_blocking(&path).is_err());
    }
}
