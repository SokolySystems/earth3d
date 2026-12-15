use super::*;

#[test]
fn follows_only_one_app_and_resumes_after_restart_with_a_new_release() {
    let mut f = Shared::indexed();
    let root = f.site._temp.path().to_owned();
    let library = Library::new(&root.join("library"), &root.join("keys"));
    f.library
        .follow_blocking(SIM, REGION, Vector, &f.base)
        .unwrap();
    library.set_interest_blocking(BAG, REGION, Vector).unwrap();
    assert!(library.interests_blocking(SIM).unwrap()[0].automatic);
    assert!(!library.interests_blocking(BAG).unwrap()[0].automatic);
    assert!(
        library
            .update_followed_blocking(BAG, REGION, &f.base, LENGTH, &AtomicBool::new(false))
            .unwrap()
            .is_none()
    );
    let first = f.auto(BYTES).unwrap().unwrap();
    assert_eq!(first.transferred_bytes, BYTES);
    assert!(library.open_blocking(SIM, REGION).is_err());
    let next = library
        .update_followed_blocking(SIM, REGION, &f.base, LENGTH, &AtomicBool::new(false))
        .unwrap()
        .unwrap();
    assert_eq!(next.transferred_bytes, LENGTH - BYTES);
    assert_eq!(next.next_bytes, None);
    assert_eq!(f.auto(LENGTH).unwrap().unwrap().transferred_bytes, 0);
    let mut bytes = fs::read(f.stored()).unwrap();
    bytes[BYTES as usize + 4] ^= 1;
    f.publish_indexed(&bytes, 3);
    let p = f.auto(BYTES - 1).unwrap().unwrap();
    assert_eq!(p.next_bytes, Some(BYTES));
    assert_eq!(
        library
            .open_blocking(SIM, REGION)
            .unwrap()
            .verified()
            .revision(),
        2
    );
    let p = f.auto(BYTES).unwrap().unwrap();
    assert_eq!(p.transferred_bytes, BYTES);
    assert_eq!(
        library
            .open_blocking(SIM, REGION)
            .unwrap()
            .verified()
            .revision(),
        3
    );
    assert_eq!(fs::read(f.stored()).unwrap(), bytes);
    assert!(library.interests_blocking(SIM).unwrap()[0].automatic);
}

#[test]
fn no_implicit_updates_after_local_requests_pause_cancellation_or_removal() {
    let f = Shared::indexed();
    let lib = &f.library;
    let subscribe = || lib.follow_blocking(SIM, REGION, Vector, &f.base).unwrap();
    let update = |base: &str, stop| {
        lib.update_followed_blocking(SIM, REGION, base, LENGTH, &AtomicBool::new(stop))
    };
    assert!(
        lib.follow_blocking(SIM, REGION, Vector, "http://publisher.test")
            .is_err()
    );
    subscribe();
    assert!(matches!(
        update(&f.base, true),
        Err(PublishError::DownloadCancelled)
    ));
    assert!(f.auto(0).unwrap().is_none());
    assert!(
        matches!(update("/missing",false), Err(PublishError::Release(msg)) if msg.contains("publisher changed"))
    );
    let file = f
        .site
        ._temp
        .path()
        .join("library/earth3d-v1/apps")
        .join(SIM)
        .join(REGION)
        .join("automatic.json");
    assert!(!fs::read_to_string(&file).unwrap().contains(&f.base));
    lib.unfollow_blocking(SIM, REGION).unwrap();
    assert!(f.auto(LENGTH).unwrap().is_none());
    assert!(lib.interests_blocking(SIM).unwrap()[0].pending);
    subscribe();
    lib.set_interest_blocking(SIM, REGION, Vector).unwrap();
    assert!(f.auto(LENGTH).unwrap().is_none());
    subscribe();
    assert!(lib.remove_blocking(SIM, REGION).unwrap());
    assert!(!file.exists());
    assert!(f.auto(LENGTH).unwrap().is_none());
    assert!(!f.part().exists());
    assert!(!f.stored().exists());
}
