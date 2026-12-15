use super::*;
use crate::panel::grid::{REGION, publish_grid};

fn panel(lib: &Library, index: Option<&Path>) -> ResourcePanel {
    let mut ui = ResourcePanel::default();
    ui.set_update_access(true);
    let job = ui.reload().unwrap();
    assert!(
        ui.finish(job.run_blocking(lib, index, ResourceAccess::Offline))
            .is_none()
    );
    ui
}

fn run(ui: &mut ResourcePanel, now: Instant) -> PanelJob {
    match ui.poll_updates(now) {
        UpdatePoll::Run(job) => job,
        _ => panic!("expected a queued update"),
    }
}

fn wake(ui: &mut ResourcePanel) -> Instant {
    match ui.poll_updates(Instant::now()) {
        UpdatePoll::Wake(at) => at,
        _ => panic!("expected a scheduled check"),
    }
}

fn publisher(base: &str) -> ResourceAccess<'_> {
    ResourceAccess::Publisher {
        base,
        transfer_bytes: 1 << 20,
    }
}

#[test]
fn single_opt_in_resumes_across_windows_and_offline_pause_survives_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let (lib, base) = publish_grid(tmp.path(), 8);
    let index = Some(Path::new(&base));
    let mut ui = panel(&lib, index);
    assert!(matches!(ui.poll_updates(Instant::now()), UpdatePoll::Idle));
    ui.draw([1120, 680], None, true).unwrap();
    let job = ui.click([952., 202.]).unwrap();
    assert!(
        ui.finish(job.run_blocking(&lib, index, publisher(&base)))
            .is_none()
    );
    assert_eq!(lib.storage_blocking().unwrap().stored_bytes, 0);
    let first = run(&mut ui, Instant::now());
    assert!(matches!(ui.poll_updates(Instant::now()), UpdatePoll::Idle));
    assert!(
        ui.finish(first.run_blocking(&lib, index, publisher(&base)))
            .is_none()
    );
    assert!(ui.notice.contains("RESUMING"), "{}", ui.notice);
    assert!(lib.open_blocking(APP, REGION).is_err());
    assert!(wake(&mut ui) <= Instant::now() + RESUME);
    drop(ui);
    let mut ui = panel(&lib, index);
    let second = run(&mut ui, Instant::now());
    assert!(
        ui.finish(second.run_blocking(&lib, index, publisher(&base)))
            .is_none()
    );
    assert!(lib.open_blocking(APP, REGION).is_ok());
    let next = wake(&mut ui);
    assert!(next > Instant::now() + Duration::from_secs(5 * 3600));
    let check = run(&mut ui, next);
    assert!(
        ui.finish(check.run_blocking(&lib, index, publisher(&base)))
            .is_none()
    );
    assert!(ui.notice.contains(" 0 B TRANSFERRED"));
    ui.set_update_access(false);
    ui.draw([1120, 680], None, false).unwrap();
    let stop = ui.click([952., 202.]).unwrap();
    assert!(
        ui.finish(stop.run_blocking(&lib, None, ResourceAccess::Offline))
            .is_none()
    );
    let mut reopened = panel(&lib, None);
    assert!(matches!(reopened.poll_updates(next), UpdatePoll::Idle));
    assert!(lib.open_blocking(APP, REGION).is_ok());
}

#[test]
fn an_interrupted_worker_can_be_stopped_even_if_the_host_goes_offline() {
    let tmp = tempfile::tempdir().unwrap();
    let (lib, base) = publish_grid(tmp.path(), 1);
    lib.follow_blocking(APP, REGION, MapScope::Vector, &base)
        .unwrap();
    let mut ui = panel(&lib, None);
    let task = run(&mut ui, Instant::now());
    ui.draw([1120, 680], None, true).unwrap();
    assert_eq!(ui.hits.len(), 1);
    assert!(ui.click([125., 641.]).is_none());
    ui.set_update_access(false);
    assert!(
        ui.finish(task.run_blocking(&lib, None, publisher(&base)))
            .is_none()
    );
    let pause = run(&mut ui, Instant::now());
    assert!(
        ui.finish(pause.run_blocking(&lib, None, ResourceAccess::Offline))
            .is_none()
    );
    ui.set_update_access(true);
    assert!(matches!(ui.poll_updates(Instant::now()), UpdatePoll::Idle));
    assert!(!lib.interests_blocking(APP).unwrap()[0].automatic);
    assert_eq!(lib.storage_blocking().unwrap().stored_bytes, 0);
}

#[test]
fn a_broken_source_backs_off_without_starving_another_region_or_spinning() {
    let tmp = tempfile::tempdir().unwrap();
    let (lib, base) = publish_grid(tmp.path(), 1);
    for id in ["absent", REGION] {
        lib.follow_blocking(APP, id, MapScope::Vector, &base)
            .unwrap();
    }
    let mut ui = panel(&lib, None);
    let fail = run(&mut ui, Instant::now());
    assert!(
        ui.finish(fail.run_blocking(&lib, None, publisher(&base)))
            .is_some()
    );
    let good = run(&mut ui, Instant::now());
    assert!(
        ui.finish(good.run_blocking(&lib, None, publisher(&base)))
            .is_none()
    );
    assert!(lib.open_blocking(APP, REGION).is_ok());
    let when = wake(&mut ui);
    assert!(when <= Instant::now() + BACKOFF);
    assert!(when > Instant::now() + RESUME);
    lib.remove_blocking(APP, "absent").unwrap();
    let stale = run(&mut ui, when);
    assert!(
        ui.finish(stale.run_blocking(&lib, None, publisher(&base)))
            .is_none()
    );
    assert!(wake(&mut ui) > when);
}

#[test]
#[ignore = "requires the signed NYC Midtown library, trust directory and a GPU"]
fn midtown_follows_mesh_and_reuses_the_viewers_vector_archive() {
    use crate::panel::tests::{capture_blocking, midtown_index_blocking};
    use earth3d_publish::library::Source;
    let tmp = tempfile::tempdir().unwrap();
    let (keys, index) = midtown_index_blocking(tmp.path());
    let region = "nyc-midtown";
    let base = index.to_str().unwrap();
    let path = tmp.path().join("games");
    let lib = Library::new(&path, &keys);
    let viewer = lib
        .sync_blocking("viewer", region, MapScope::Vector, Source::Publisher(base))
        .unwrap();
    std::fs::remove_file(index.join(region).join("buildings.pmtiles")).unwrap();
    let access = || ResourceAccess::Publisher {
        base,
        transfer_bytes: 16 << 20,
    };
    let mut ui = panel(&lib, Some(&index));
    ui.draw([1120, 680], None, true).unwrap();
    ui.click([520., 338.]);
    assert_eq!(ui.tier, Some(MapScope::Compact));
    capture_blocking(
        ui.draw([1280, 800], None, true).unwrap(),
        "midtown-follow.png",
    );
    ui.draw([1120, 680], None, true).unwrap();
    let follow = ui.click([958., 200.]).unwrap();
    assert!(
        ui.finish(follow.run_blocking(&lib, Some(&index), access()))
            .is_none()
    );
    drop(ui);
    let mut ui = panel(&lib, Some(&index));
    let job = run(&mut ui, Instant::now());
    capture_blocking(
        ui.draw([1280, 800], None, true).unwrap(),
        "midtown-running.png",
    );
    assert!(
        ui.finish(job.run_blocking(&lib, Some(&index), access()))
            .is_none()
    );
    let map = lib.open_blocking(APP, region).unwrap();
    assert_eq!(map.verified().scope(), MapScope::Compact);
    let status = lib.app_storage_blocking(APP).unwrap();
    assert_eq!(status.usage.shared_bytes, viewer.selected_bytes);
    assert_eq!(status.usage.selected_bytes, status.storage.stored_bytes);
    assert!(status.regions[0].interest.automatic);
    capture_blocking(
        ui.draw([1280, 800], None, true).unwrap(),
        "midtown-updated.png",
    );
    std::fs::remove_file(index.join(region).join("landmarks.pmtiles")).unwrap();
    let next = wake(&mut ui);
    let check = run(&mut ui, next);
    assert!(
        ui.finish(check.run_blocking(&lib, Some(&index), access()))
            .is_none()
    );
    assert!(ui.notice.contains("0 B TRANSFERRED"));
    lib.remove_blocking("viewer", region).unwrap();
    assert!(
        !crate::Region::open_blocking(&path, &keys, region)
            .unwrap()
            .attribution()
            .is_empty()
    );
}

#[test]
fn closing_while_a_stop_is_queued_persists_the_users_choice() {
    let tmp = tempfile::tempdir().unwrap();
    let (lib, base) = publish_grid(tmp.path(), 1);
    lib.follow_blocking(APP, REGION, MapScope::Vector, &base)
        .unwrap();
    let mut ui = panel(&lib, None);
    let task = run(&mut ui, Instant::now());
    ui.draw([1120, 680], None, true).unwrap();
    ui.click([125., 641.]);
    ui.set_update_access(false);
    task.run_blocking(&lib, None, publisher(&base)).unwrap();
    ui.flush_update_stop_blocking(&lib).unwrap();
    drop(ui);
    assert!(matches!(
        panel(&lib, None).poll_updates(Instant::now()),
        UpdatePoll::Idle
    ));
    assert_eq!(lib.storage_blocking().unwrap().stored_bytes, 0);
}
