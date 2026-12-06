use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::*;
use crate::r2::tests::stub_store::{SECRET, StubStore};

const PUBLISHER: &str = "https://tiles.example.test/model";
const PREFIX: &str = "earth3d/mirrors/test-model/mesh/";

/// A publisher answering from a table, counting what it is asked for.
struct Publisher {
    files: BTreeMap<String, Vec<u8>>,
    asked: Mutex<Vec<String>>,
    /// Requests for a URL that fail before it is served.
    failing: Mutex<BTreeMap<String, u32>>,
}

impl Publisher {
    fn new() -> Self {
        let files = [
            ("a.b3dm", b"b3dm-coarse".to_vec()),
            ("cells/c1/tileset.json", br#"{"asset":{}}"#.to_vec()),
            ("cells/c1/u0.b3dm", b"b3dm-fine-0".to_vec()),
            ("cells/c1/u1.b3dm", b"b3dm-fine-1".to_vec()),
            ("cells/c1/u2.glb", b"glTF-fine-2".to_vec()),
        ];
        Self {
            files: files
                .into_iter()
                .map(|(rel, body)| (format!("{PUBLISHER}/{rel}"), body))
                .collect(),
            asked: Mutex::new(Vec::new()),
            failing: Mutex::new(BTreeMap::new()),
        }
    }

    fn fail(&self, rel: &str, times: u32) {
        let mut failing = self.failing.lock().expect("lock");
        failing.insert(format!("{PUBLISHER}/{rel}"), times);
    }

    fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        self.asked.lock().expect("lock").push(url.to_string());
        if let Some(left) = self.failing.lock().expect("lock").get_mut(url)
            && *left > 0
        {
            *left -= 1;
            return Err("HTTP 503".to_string());
        }
        self.files.get(url).cloned().ok_or("HTTP 404".to_string())
    }

    fn asked(&self) -> Vec<String> {
        let mut asked = self.asked.lock().expect("lock").clone();
        asked.sort();
        asked
    }

    fn items(&self) -> Vec<CopyItem> {
        self.files
            .keys()
            .map(|url| CopyItem {
                url: url.clone(),
                key: format!(
                    "{PREFIX}{}",
                    url.trim_start_matches(&format!("{PUBLISHER}/"))
                ),
            })
            .collect()
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("earth3d_rehost_{name}_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn quick() -> CopyOptions {
    CopyOptions {
        workers: 3,
        attempts: 3,
        backoff: Duration::ZERO,
        deadline: None,
    }
}

fn run(
    publisher: &Publisher,
    sink: &dyn ObjectSink,
    options: CopyOptions,
) -> Result<CopyReport, PublishError> {
    let present = sink.list_blocking(PREFIX).expect("listing");
    copy_missing_blocking(
        &publisher.items(),
        &present,
        (&|url| publisher.fetch(url), sink),
        options,
        &|_, _| {},
    )
}

#[test]
fn a_copy_stores_every_file_unchanged_and_a_second_run_asks_the_publisher_for_nothing() {
    let (scratch, publisher) = (Scratch::new("twice"), Publisher::new());
    let sink = DirectorySink::new(&scratch.0);
    let first = run(&publisher, &sink, quick()).expect("copy");
    assert_eq!(
        (first.planned, first.present, first.copied, first.remaining),
        (5, 0, 5, 0)
    );
    assert_eq!(first.copied_bytes, 11 * 4 + 12);
    assert!(first.is_complete());
    for (url, body) in &publisher.files {
        let rel = url.trim_start_matches(&format!("{PUBLISHER}/"));
        let stored = std::fs::read(scratch.0.join(PREFIX).join(rel)).expect("stored");
        assert_eq!(&stored, body, "{rel}");
    }
    assert_eq!(publisher.asked().len(), 5);

    let second = run(&publisher, &sink, quick()).expect("copy");
    assert_eq!(
        (second.present, second.copied, second.copied_bytes),
        (5, 0, 0)
    );
    assert_eq!(publisher.asked().len(), 5, "nothing was downloaded again");
}

#[test]
fn a_copy_that_failed_part_way_goes_on_with_only_the_files_that_are_missing() {
    let (scratch, publisher) = (Scratch::new("resume"), Publisher::new());
    let sink = DirectorySink::new(&scratch.0);
    publisher.fail("cells/c1/u1.b3dm", u32::MAX);
    let one_at_a_time = CopyOptions {
        workers: 1,
        ..quick()
    };
    let failed = run(&publisher, &sink, one_at_a_time);
    assert!(
        matches!(
            &failed,
            Err(PublishError::Rehost { url, attempts: 3, reason, .. })
                if url.ends_with("u1.b3dm") && reason == "HTTP 503"
        ),
        "{failed:?}"
    );
    let stored = sink.list_blocking(PREFIX).expect("listing");
    let expected: HashSet<String> = ["a.b3dm", "cells/c1/tileset.json", "cells/c1/u0.b3dm"]
        .iter()
        .map(|rel| format!("{PREFIX}{rel}"))
        .collect();
    assert_eq!(stored, expected, "what was copied before the failure stays");

    publisher.fail("cells/c1/u1.b3dm", 0);
    publisher.asked.lock().expect("lock").clear();
    let resumed = run(&publisher, &sink, quick()).expect("copy");
    assert_eq!((resumed.present, resumed.copied), (3, 2));
    assert_eq!(
        publisher.asked(),
        [
            format!("{PUBLISHER}/cells/c1/u1.b3dm"),
            format!("{PUBLISHER}/cells/c1/u2.glb")
        ]
    );
}

#[test]
fn a_file_that_fails_twice_is_copied_on_the_third_try() {
    let (scratch, publisher) = (Scratch::new("retry"), Publisher::new());
    publisher.fail("a.b3dm", 2);
    let report = run(&publisher, &DirectorySink::new(&scratch.0), quick()).expect("copy");
    assert_eq!(report.copied, 5);
    let tries = publisher
        .asked()
        .iter()
        .filter(|url| url.ends_with("/a.b3dm"))
        .count();
    assert_eq!(tries, 3);
}

#[test]
fn a_passed_deadline_leaves_the_rest_for_a_later_run() {
    let (scratch, publisher) = (Scratch::new("deadline"), Publisher::new());
    let sink = DirectorySink::new(&scratch.0);
    let late = CopyOptions {
        deadline: Some(Instant::now()),
        ..quick()
    };
    let report = run(&publisher, &sink, late).expect("copy");
    assert_eq!((report.copied, report.remaining), (0, 5));
    assert!(!report.is_complete());
    assert!(publisher.asked().is_empty());
}

#[test]
fn a_body_that_is_not_the_named_file_is_never_stored() {
    let (scratch, mut publisher) = (Scratch::new("garbage"), Publisher::new());
    publisher.files.insert(
        format!("{PUBLISHER}/a.b3dm"),
        b"<html>Service unavailable</html>".to_vec(),
    );
    let sink = DirectorySink::new(&scratch.0);
    let failed = run(&publisher, &sink, quick());
    assert!(
        matches!(&failed, Err(PublishError::Rehost { reason, .. }) if reason.contains("not a .b3dm file")),
        "{failed:?}"
    );
    let stored = sink.list_blocking(PREFIX).expect("listing");
    assert!(!stored.contains(&format!("{PREFIX}a.b3dm")));
}

#[test]
fn a_half_written_file_of_an_interrupted_run_is_not_taken_for_a_stored_object() {
    let scratch = Scratch::new("part");
    let dir = scratch.0.join(PREFIX);
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("a.b3dm.part"), b"b3d").expect("part");
    let sink = DirectorySink::new(&scratch.0);
    assert!(sink.list_blocking(PREFIX).expect("listing").is_empty());
    assert!(
        DirectorySink::new(&scratch.0.join("absent"))
            .list_blocking(PREFIX)
            .expect("listing")
            .is_empty()
    );
}

#[test]
fn files_reach_the_store_with_their_type_and_a_long_cache_life_and_are_skipped_when_listed() {
    let (store, publisher) = (StubStore::start(), Publisher::new());
    let client = store.client(SECRET);
    // More files than one page of the stub's listing, so skipping reads every page.
    store.put(&format!("{PREFIX}cells/c1/u0.b3dm"), b"b3dm-fine-0");
    store.put(&format!("{PREFIX}cells/c1/u1.b3dm"), b"b3dm-fine-1");
    store.put(&format!("{PREFIX}cells/c1/u2.glb"), b"glTF-fine-2");
    let report = run(&publisher, &client, quick()).expect("copy");
    assert_eq!((report.present, report.copied), (3, 2));
    assert_eq!(
        publisher.asked(),
        [
            format!("{PUBLISHER}/a.b3dm"),
            format!("{PUBLISHER}/cells/c1/tileset.json")
        ]
    );
    let long = "public, max-age=31536000, immutable".to_string();
    assert_eq!(
        store.stored_headers(&format!("{PREFIX}a.b3dm")),
        Some(("application/octet-stream".to_string(), long.clone()))
    );
    assert_eq!(
        store.stored_headers(&format!("{PREFIX}cells/c1/tileset.json")),
        Some(("application/json".to_string(), long))
    );
    assert_eq!(
        client.get_object(&format!("{PREFIX}a.b3dm")).expect("get"),
        b"b3dm-coarse"
    );
    assert_eq!(store.keys().len(), 5);
}

#[test]
fn content_types_follow_the_extension_and_keys_the_registry_id_and_role() {
    let types =
        ["x/p-1.b3dm", "x/t.glb", "x/tileset.json", "x/t.cmpt"].map(|key| rehost_headers(key).0);
    assert_eq!(
        types,
        [
            "application/octet-stream",
            "model/gltf-binary",
            "application/json",
            "application/octet-stream"
        ]
    );
    assert_eq!(rehost_headers("x/t.glb").1, CACHE_REHOSTED);
    assert_eq!(
        rehost_prefix("/earth3d/", "test-model", "mesh"),
        "earth3d/mirrors/test-model/mesh/"
    );
    assert_eq!(
        rehost_prefix("", "test-model", "mesh"),
        "mirrors/test-model/mesh/"
    );
    assert!(crate::region_list::RESERVED_SLUGS.contains(&REHOST_DIR));
}
