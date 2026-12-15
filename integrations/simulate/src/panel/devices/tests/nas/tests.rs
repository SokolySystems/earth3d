use super::*;

#[test]
fn saved_updates_resume_from_enrolled_nas_without_publisher_payload() {
    let tmp = tempfile::tempdir().unwrap();
    replay(tmp.path(), 8, false, false);
}

#[test]
fn unavailable_nas_only_falls_back_for_the_remaining_verified_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    replay(tmp.path(), 12, true, false);
}

#[test]
#[ignore = "requires GPU access for the NAS and publisher source overlays"]
fn draw_nas_sources() {
    for fallback in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        replay(tmp.path(), EDGE, fallback, true);
    }
}

#[test]
fn revoking_host_access_before_dispatch_never_contacts_the_selected_nas() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_nas, client) = enroll(root);
    let (guest, base) = grid::publish_grid(root, 1);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    client
        .prefer_blocking(APP, "home", listener.local_addr().unwrap())
        .unwrap();
    guest
        .follow_blocking(APP, REGION, MapScope::Vector, &base)
        .unwrap();
    let mut ui = open_client(root, &guest);
    let job = pending(&mut ui);
    ui.set_local_network(None);
    let reply = job
        .run_blocking(
            &guest,
            None,
            ResourceAccess::Publisher {
                base: &base,
                transfer_bytes: MIB,
            },
        )
        .unwrap();
    assert!(reply.device_transfer.is_none());
    assert!(ui.finish(Ok(reply)).is_none());
    assert_eq!(ui.notice, "UPDATE INTERRUPTED");
    let mut ui = open_client(root, &guest);
    let job = pending(&mut ui);
    let reply = job
        .run_blocking(&guest, None, ResourceAccess::Offline)
        .unwrap();
    assert!(reply.device_transfer.is_none());
    assert!(ui.finish(Ok(reply)).is_none());
    assert_eq!(guest.storage_blocking().unwrap().stored_bytes, 0);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
