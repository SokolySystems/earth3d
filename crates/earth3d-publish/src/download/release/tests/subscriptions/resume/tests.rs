use super::*;

#[test]
fn restart_resumes_at_exact_quota_and_never_exposes_partial_archives() {
    let f = Shared::indexed();
    let lib = &f.library;
    let first = f.step(BYTES + 1);
    assert_eq!(first.next_bytes, Some(BYTES));
    assert_eq!(first.transferred_bytes, BYTES);
    let storage = lib.storage_blocking().unwrap();
    assert_eq!(
        (storage.partial_bytes, storage.stored_bytes),
        (BYTES, BYTES)
    );
    assert_eq!(storage.subscriptions, 0);
    assert_eq!(storage.objects, 0);
    assert!(lib.open_blocking(SIM, REGION).is_err());
    assert!(!f.stored().exists());
    let second = f.step(BYTES);
    assert_eq!(second.plan.reused_bytes, BYTES);
    assert_eq!(second.next_bytes, Some(71));
    lib.set_quota_blocking(if cfg!(unix) {
        LENGTH
    } else {
        LENGTH + 2 * BYTES
    })
    .unwrap();
    let root = f.site._temp.path();
    let reopened = Library::new(&root.join("library"), &root.join("keys"));
    let last = reopened
        .sync_limited_blocking(SIM, REGION, Vector, f.source(), 71)
        .unwrap();
    assert_eq!(last.next_bytes, None);
    assert_eq!(last.transferred_bytes, 71);
    assert_eq!(last.plan.peak_bytes, last.plan.quota_bytes.unwrap());
    assert!(!f.part().exists());
    assert_eq!(
        reopened
            .open_blocking(SIM, REGION)
            .unwrap()
            .verified()
            .revision(),
        2
    );
    let adopted = reopened
        .sync_blocking(BAG, REGION, Vector, Source::Installed(SIM))
        .unwrap();
    assert_eq!(adopted.transfer_bytes, 0);
    assert_eq!(reopened.storage_blocking().unwrap().stored_bytes, LENGTH);
}

#[test]
fn corrupt_staging_is_rechecked_and_purge_discards_only_unreferenced_work() {
    let f = Shared::indexed();
    f.step(BYTES * 2);
    let mut bytes = fs::read(f.part()).unwrap();
    bytes[20] ^= 1;
    fs::write(f.part(), bytes).unwrap();
    let plan = f
        .library
        .plan_blocking(SIM, REGION, Vector, f.source())
        .unwrap();
    assert_eq!(plan.reused_bytes, BYTES);
    assert_eq!(plan.transfer_bytes, BYTES + 71);
    assert_eq!(f.library.purge_blocking().unwrap(), 2 * BYTES);
    assert!(!f.part().exists());
    assert_eq!(f.step(LENGTH).transferred_bytes, LENGTH);
    assert_eq!(f.library.purge_blocking().unwrap(), 0);
}

#[test]
fn changed_middle_block_preserves_old_readers_and_needs_full_staging_space() {
    let mut f = Shared::indexed();
    f.step(LENGTH);
    let old = f.library.open_blocking(SIM, REGION).unwrap();
    let mut bytes = fs::read(f.stored()).unwrap();
    bytes[BYTES as usize] = 9;
    f.publish_indexed(&bytes, 3);
    let lib = &f.library;
    lib.set_quota_blocking(LENGTH + BYTES).unwrap();
    let plan = lib.plan_blocking(SIM, REGION, Vector, f.source()).unwrap();
    assert!(!plan.fits());
    assert_eq!(plan.peak_bytes, 2 * LENGTH);
    assert_eq!(plan.transfer_bytes, BYTES);
    assert!(lib.sync_blocking(SIM, REGION, Vector, f.source()).is_err());
    assert_eq!(
        lib.open_blocking(SIM, REGION)
            .unwrap()
            .verified()
            .revision(),
        2
    );
    lib.set_quota_blocking(3 * LENGTH).unwrap();
    assert_eq!(f.step(BYTES - 1).next_bytes, Some(BYTES));
    assert_eq!(
        lib.open_blocking(SIM, REGION)
            .unwrap()
            .verified()
            .revision(),
        2
    );
    assert_eq!(f.step(BYTES).next_bytes, None);
    let mut value = [0];
    old.read_range_blocking(ArtifactKind::Pmtiles, BYTES, &mut value)
        .unwrap();
    assert_eq!(value, [42]);
    let new = lib.open_blocking(SIM, REGION).unwrap();
    new.read_range_blocking(ArtifactKind::Pmtiles, BYTES, &mut value)
        .unwrap();
    assert_eq!(value, [9]);
    assert_eq!(new.verified().revision(), 3);
    bytes[32] ^= 1;
    fs::write(f.stored(), bytes).unwrap();
    assert!(lib.open_blocking(SIM, REGION).is_err());
    let repair = f.step(BYTES);
    assert_eq!(repair.transferred_bytes, BYTES);
    assert!(repair.next_bytes.is_none());
    assert!(lib.open_blocking(SIM, REGION).is_ok());
}

#[test]
fn legacy_archive_never_exceeds_the_remaining_budget() {
    let f = Shared::new();
    let pause = f.step(1);
    assert_eq!(pause.transferred_bytes, 0);
    assert_eq!(pause.next_bytes, Some(pause.plan.selected_bytes));
    assert_eq!(f.step(pause.plan.selected_bytes).next_bytes, None);
}

#[cfg(unix)]
#[test]
fn linked_staging_cannot_modify_other_files() {
    let f = Shared::indexed();
    let private = f.site._temp.path().join("private");
    fs::write(&private, b"unchanged").unwrap();
    let part = f.part();
    fs::create_dir_all(part.parent().unwrap()).unwrap();
    for hard in [false, true] {
        if hard {
            fs::hard_link(&private, &part).unwrap();
        } else {
            std::os::unix::fs::symlink(&private, &part).unwrap();
        }
        assert!(
            f.library
                .sync_blocking(SIM, REGION, Vector, f.source())
                .is_err()
        );
        assert_eq!(fs::read(&private).unwrap(), b"unchanged");
        fs::remove_file(&part).unwrap();
    }
}

pub(super) fn serve_blocking(
    listener: std::net::TcpListener,
    release: Vec<u8>,
    data: Vec<u8>,
    inject_faults: bool,
) -> Vec<Option<String>> {
    use std::io::{BufRead, BufReader, Write};
    let mut requests = Vec::new();
    for connection in listener.incoming() {
        let mut socket = connection.unwrap();
        let mut lines = BufReader::new(&socket).lines();
        let Some(line) = lines.next() else { break };
        let line = line.unwrap();
        let headers: Vec<_> = lines
            .map(|l| l.unwrap().to_lowercase())
            .take_while(|s| !s.is_empty())
            .collect();
        let mut status = "200 OK";
        let mut extra = String::new();
        let (bytes, declared) = if line.contains("/release.json ") {
            (release.as_slice(), release.len())
        } else {
            assert!(line.contains("/buildings.pmtiles "));
            assert!(headers.iter().any(|h| h == "accept-encoding: identity"));
            requests.push(headers.into_iter().find(|h| h.starts_with("range:")));
            let start = BYTES as usize;
            let rest = data.len() - start;
            match (inject_faults, requests.len()) {
                // Interrupt the body between two signed boundaries.
                (true, 1) => (&data[..start + 123], data.len()),
                // An origin ignoring Range may try to send the entire object.
                (true, 2) => (&data[..0], data.len()),
                (true, 3) => {
                    status = "206 Partial Content";
                    extra = format!("Content-Range: bytes 0-{}/{LENGTH}\r\n", rest - 1);
                    (&data[..0], rest)
                }
                _ => {
                    status = "206 Partial Content";
                    extra = format!(
                        "Content-Range: bytes {start}-{}/{LENGTH}\r\n",
                        data.len() - 1
                    );
                    (&data[start..], rest)
                }
            }
        };
        write!(
            socket,
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {declared}\r\n{extra}\r\n"
        )
        .unwrap();
        socket.write_all(bytes).unwrap();
    }
    requests
}

#[test]
fn dropped_http_body_resumes_in_one_exact_range_and_rejects_bad_responses() {
    use std::net::{TcpListener, TcpStream};
    let f = Shared::indexed();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let release = fs::read(f.site.dist.join("release.json")).unwrap();
    let bytes = fs::read(f.site.dist.join("buildings.pmtiles")).unwrap();
    let worker = std::thread::Builder::new()
        .name("test-range-publisher".into())
        .spawn(move || serve_blocking(listener, release, bytes, true))
        .unwrap();
    let base = format!("http://{addr}");
    let sync = || {
        f.library
            .sync_blocking(SIM, REGION, Vector, Source::Publisher(&base))
    };
    for i in 0..3 {
        let error = sync().unwrap_err();
        if i > 0 {
            assert!(
                error.to_string().contains("invalid archive response"),
                "{error}"
            );
        }
        assert_eq!(fs::metadata(f.part()).unwrap().len(), BYTES);
        assert!(!f.stored().exists());
    }
    let result = sync().unwrap();
    drop(TcpStream::connect(addr).unwrap());
    let requests = worker.join().unwrap();
    let range = Some(format!("range: bytes={BYTES}-{}", LENGTH - 1));
    assert_eq!(requests, [None, range.clone(), range.clone(), range]);
    let traffic = f.library.delivery_traffic();
    assert_eq!(traffic.releases.requests, 4);
    assert_eq!((traffic.archives.requests, traffic.range_requests), (4, 3));
    assert_eq!(traffic.archives.failures, 3);
    assert_eq!(traffic.archives.body_bytes, LENGTH + 123);
    assert_eq!(result.transfer_bytes, LENGTH - BYTES);
    assert!(f.library.open_blocking(SIM, REGION).is_ok());
}

#[test]
fn signed_range_index_cannot_override_the_archive_digest() {
    let f = Shared::indexed();
    let path = f.site.dist.join("release.json");
    let envelope: Envelope = json(&fs::read(&path).unwrap()).unwrap();
    let mut payload: Payload = json(envelope.payload.as_bytes()).unwrap();
    let source = f.site.dist.join("buildings.pmtiles");
    let mut bytes = fs::read(&source).unwrap();
    bytes[BYTES as usize] = 7;
    fs::write(source, &bytes).unwrap();
    let failure = || {
        f.library
            .sync_blocking(SIM, REGION, Vector, f.source())
            .unwrap_err()
            .to_string()
    };
    assert!(failure().contains("chunk mismatch"));
    assert_eq!(fs::metadata(f.part()).unwrap().len(), BYTES);
    let resign = |data: &Payload| {
        let (envelope, _) = signature::sign_blocking(&f.site.key, encode(data).unwrap()).unwrap();
        fs::write(&path, encode(&envelope).unwrap()).unwrap();
    };
    payload.chunk_sha256_1mib.values_mut().next().unwrap()[1] =
        digest(&bytes[BYTES as usize..2 * BYTES as usize]);
    resign(&payload);
    assert!(failure().contains("archive digest mismatch"));
    assert!(!f.stored().exists());
    payload
        .chunk_sha256_1mib
        .values_mut()
        .next()
        .unwrap()
        .truncate(1);
    resign(&payload);
    assert!(failure().contains("invalid chunk index"));
    assert!(f.library.open_blocking(SIM, REGION).is_err());
}

#[test]
fn paused_bytes_never_authorize_an_update_after_publisher_revocation() {
    let f = Shared::indexed();
    assert_eq!(f.step(BYTES).transferred_bytes, BYTES);
    f.site.rotate();
    let (_, key) = signature::sign_blocking(&f.site.key, "replacement".to_owned()).unwrap();
    f.site.trust(&[&key], 1);
    assert!(
        f.library
            .sync_blocking(SIM, REGION, Vector, f.source())
            .is_err()
    );
    let status = f.library.storage_blocking().unwrap();
    assert_eq!(status.partial_bytes, BYTES);
    assert_eq!(status.subscriptions, 0);
    assert!(!f.stored().exists());
}

#[test]
fn another_application_can_finish_an_indexed_transfer_without_changing_the_first_target() {
    use crate::library::RefreshSource::{Publisher, Shared as Local};
    let f = Shared::indexed();
    let first = f.step(BYTES);
    assert_eq!(first.next_bytes, Some(BYTES));
    let root = f.site._temp.path();
    let lib = Library::new(&root.join("library"), &root.join("keys"));
    let target = lib.interests_blocking(SIM).unwrap().pop().unwrap();
    assert!(target.pending && target.active.is_none());
    lib.set_interest_blocking(BAG, REGION, Vector).unwrap();
    let offline = || {
        lib.refresh_blocking(BAG, REGION, Local, 0)
            .unwrap()
            .unwrap()
            .progress
    };
    assert!(offline().is_none());
    let finished = lib
        .refresh_blocking(BAG, REGION, Publisher(&f.base), LENGTH - BYTES)
        .unwrap()
        .unwrap()
        .progress
        .unwrap();
    assert_eq!(finished.transferred_bytes, LENGTH - BYTES);
    assert_eq!(finished.plan.reused_bytes, BYTES);
    assert!(lib.subscriptions_blocking(SIM).unwrap().is_empty());
    assert!(lib.interests_blocking(SIM).unwrap()[0].pending);
    fs::remove_dir_all(&f.site.dist).unwrap();
    let adopted = lib
        .refresh_blocking(SIM, REGION, Local, 0)
        .unwrap()
        .unwrap()
        .progress
        .unwrap();
    assert_eq!(adopted.transferred_bytes, 0);
    assert_eq!(adopted.plan.reused_bytes, LENGTH);
    assert!(!lib.interests_blocking(SIM).unwrap()[0].pending);
    let stats = lib.storage_blocking().unwrap();
    assert_eq!(
        (stats.stored_bytes, stats.partial_bytes, stats.subscriptions),
        (LENGTH, 0, 2)
    );
}

#[test]
fn partial_bytes_and_missing_installed_files_never_inflate_available_scenery() {
    let f = Shared::indexed();
    let lib = &f.library;
    f.step(BYTES);
    let pending = lib.app_storage_blocking(SIM).unwrap();
    assert_eq!(pending.storage.partial_bytes, BYTES);
    assert_eq!(pending.storage.reclaimable_bytes, BYTES);
    assert!(pending.regions[0].interest.pending);
    assert!(pending.regions[0].interest.active.is_none());
    assert_eq!(pending.usage.selected_bytes, 0);
    assert_eq!(pending.usage.missing_objects, 0);
    f.step(LENGTH);
    assert_eq!(
        lib.app_storage_blocking(SIM).unwrap().usage.exclusive_bytes,
        LENGTH
    );
    fs::remove_file(f.stored()).unwrap();
    let broken = lib.app_storage_blocking(SIM).unwrap();
    assert_eq!(broken.usage.selected_bytes, 0);
    assert_eq!(broken.usage.missing_objects, 1);
    assert_eq!(broken.regions[0].usage.missing_objects, 1);
    assert!(lib.open_blocking(SIM, REGION).is_err());
    f.step(LENGTH);
    let restored = lib.app_storage_blocking(SIM).unwrap();
    assert_eq!(restored.usage.missing_objects, 0);
    assert_eq!(restored.usage.selected_bytes, LENGTH);
}
