//! An in-process S3 look-alike on a loopback port. It rejects any request whose signature
//! does not cover the path and query it actually received, so these tests fail when the URL
//! sent and the canonical request signed drift apart.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use super::super::sigv4::{RequestToSign, sigv4_signature};
use super::super::*;
use crate::manifest::hash_file_sha256;

const ACCESS: &str = "stub-access";
pub(crate) const SECRET: &str = "stub-secret";
const PAGE: usize = 2;

#[derive(Default)]
struct Shared {
    objects: BTreeMap<String, Vec<u8>>,
    /// `Content-Type` and `Cache-Control` each object was uploaded with.
    stored_headers: BTreeMap<String, (String, String)>,
    /// `METHOD key-or-query` of every accepted request, in arrival order.
    log: Vec<String>,
    /// Requests still to be answered with a server error instead of being served.
    server_errors_left: usize,
}

pub(crate) struct StubStore {
    port: u16,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).expect("utf-8 key")
}

fn md5_hex(body: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn list_response(shared: &Shared, query: &str) -> String {
    let param = |name: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| percent_decode(value))
    };
    let prefix = param("prefix").unwrap_or_default();
    let matching: Vec<(&String, &Vec<u8>)> = shared
        .objects
        .iter()
        .filter(|(key, _)| key.starts_with(&prefix))
        .collect();
    let mut xml = String::from("<?xml version=\"1.0\"?><ListBucketResult>");
    if param("delimiter").is_some() {
        let mut dirs: Vec<&str> = matching
            .iter()
            .filter_map(|(key, _)| key[prefix.len()..].split_once('/').map(|(dir, _)| dir))
            .collect();
        dirs.dedup();
        for dir in dirs {
            xml += &format!("<CommonPrefixes><Prefix>{prefix}{dir}/</Prefix></CommonPrefixes>");
        }
        return xml + "<IsTruncated>false</IsTruncated></ListBucketResult>";
    }
    // Tokens carry the characters that break a query string unless it is encoded.
    let start = param("continuation-token").map_or(0, |token| {
        token
            .trim_start_matches("t+/=")
            .parse::<usize>()
            .expect("token")
    });
    for (key, body) in matching.iter().skip(start).take(PAGE) {
        xml += &format!(
            "<Contents><Key>{}</Key><Size>{}</Size><ETag>&quot;{}&quot;</ETag></Contents>",
            xml_escape(key),
            body.len(),
            md5_hex(body)
        );
    }
    let next = start + PAGE;
    if next < matching.len() {
        xml += &format!(
            "<IsTruncated>true</IsTruncated><NextContinuationToken>t+/={next}</NextContinuationToken>"
        );
    } else {
        xml += "<IsTruncated>false</IsTruncated>";
    }
    xml + "</ListBucketResult>"
}

fn respond(stream: &mut TcpStream, status: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).expect("head");
    stream.write_all(body).expect("body");
}

fn handle(mut stream: TcpStream, shared: &Mutex<Shared>) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("request line");
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return;
    };
    let (method, target) = (method.to_string(), target.to_string());
    let mut headers = BTreeMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).expect("header");
        let Some((name, value)) = header.trim_end().split_once(':') else {
            break;
        };
        headers.insert(name.to_ascii_lowercase(), value.trim().to_string());
    }
    let length = headers
        .get("content-length")
        .map_or(0, |len| len.parse::<usize>().expect("length"));
    let mut body = vec![0_u8; length];
    reader.read_exact(&mut body).expect("request body");

    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let field = |name: &str| headers.get(name).cloned().unwrap_or_default();
    let request = RequestToSign {
        method: &method,
        host: &field("host"),
        canonical_uri: path,
        canonical_query: query,
        region: "auto",
        payload_sha256: &field("x-amz-content-sha256"),
    };
    let amz_date = field("x-amz-date");
    let expected = sigv4_signature(&request, SECRET, &amz_date[..8], &amz_date).expect("sign");
    if !field("authorization").ends_with(&format!("Signature={expected}")) {
        respond(
            &mut stream,
            "403 Forbidden",
            b"<Error><Code>SignatureDoesNotMatch</Code></Error>",
        );
        return;
    }

    let key = percent_decode(path.trim_start_matches("/bucket").trim_start_matches('/'));
    let mut shared = shared.lock().expect("lock");
    shared.log.push(format!(
        "{method} {}",
        if key.is_empty() { query } else { &key }
    ));
    if shared.server_errors_left > 0 {
        shared.server_errors_left -= 1;
        let body = b"<Error><Code>InternalError</Code></Error>";
        return respond(&mut stream, "500 Internal Server Error", body);
    }
    let sent = (field("content-type"), field("cache-control"));
    serve(
        &mut stream,
        &mut shared,
        (&method, key, query),
        (sent, body),
    );
}

/// Answers one authenticated request against the stored objects.
fn serve(
    stream: &mut TcpStream,
    shared: &mut Shared,
    (method, key, query): (&str, String, &str),
    (sent, body): ((String, String), Vec<u8>),
) {
    match method {
        "PUT" => {
            shared.stored_headers.insert(key.clone(), sent);
            shared.objects.insert(key, body);
            respond(stream, "200 OK", b"");
        }
        "DELETE" => {
            shared.objects.remove(&key);
            respond(stream, "204 No Content", b"");
        }
        "GET" if key.is_empty() => {
            let xml = list_response(shared, query);
            respond(stream, "200 OK", xml.as_bytes());
        }
        _ => match shared.objects.get(&key) {
            Some(found) => respond(stream, "200 OK", found),
            None => respond(
                stream,
                "404 Not Found",
                b"<Error><Code>NoSuchKey</Code></Error>",
            ),
        },
    }
}

impl StubStore {
    pub(crate) fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (thread_shared, thread_stop) = (Arc::clone(&shared), Arc::clone(&stop));
        let worker = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if thread_stop.load(Ordering::SeqCst) {
                    break;
                }
                handle(stream.expect("accept"), &thread_shared);
            }
        });
        Self {
            port,
            shared,
            stop,
            worker: Some(worker),
        }
    }

    pub(crate) fn client(&self, secret: &str) -> StoreClient {
        let cfg = R2Config {
            endpoint: format!("http://127.0.0.1:{}", self.port),
            bucket: "bucket".to_string(),
            prefix: String::new(),
            region: "auto".to_string(),
        };
        StoreClient::new(&cfg, StoreCredentials::new(ACCESS, secret)).expect("client")
    }

    pub(crate) fn seed(&self, key: &str) {
        self.put(key, b"old");
    }

    pub(crate) fn put(&self, key: &str, body: &[u8]) {
        self.shared
            .lock()
            .expect("lock")
            .objects
            .insert(key.to_string(), body.to_vec());
    }

    pub(crate) fn fail_next(&self, requests: usize) {
        self.shared.lock().expect("lock").server_errors_left = requests;
    }

    pub(crate) fn keys(&self) -> Vec<String> {
        self.shared
            .lock()
            .expect("lock")
            .objects
            .keys()
            .cloned()
            .collect()
    }

    pub(crate) fn stored_headers(&self, key: &str) -> Option<(String, String)> {
        let shared = self.shared.lock().expect("lock");
        shared.stored_headers.get(key).cloned()
    }

    pub(crate) fn log(&self) -> Vec<String> {
        self.shared.lock().expect("lock").log.clone()
    }
}

impl Drop for StubStore {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The accept loop only observes the flag when a connection arrives.
        drop(TcpStream::connect(("127.0.0.1", self.port)));
        if let Some(worker) = self.worker.take() {
            worker.join().expect("stub store thread");
        }
    }
}

pub(super) fn scratch(name: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("earth3d_{name}_{stamp}"));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

pub(super) fn planned(dir: &Path, key: &str, body: &[u8]) -> R2UploadItem {
    let local_path = dir.join(key.replace('/', "_"));
    std::fs::write(&local_path, body).expect("write");
    let (size_bytes, sha256_hex) = hash_file_sha256(&local_path).expect("hash");
    let (content_type, cache_control) = object_headers(key);
    R2UploadItem {
        key: key.to_string(),
        local_path,
        content_type: content_type.to_string(),
        cache_control: cache_control.to_string(),
        size_bytes,
        sha256_hex,
    }
}

#[test]
fn publish_uploads_the_manifest_last_and_removes_only_its_own_orphans() {
    let store = StubStore::start();
    let dir = scratch("stub_sync");
    for key in [
        "earth3d/nyc/3dtiles/tiles/0.glb",
        "earth3d/nyc/3dtiles/tiles/old 7.glb",
        "earth3d/nyc/3dtiles/tiles/old&8.glb",
        "earth3d/nyc/buildings.3tz",
        "earth3d/nyc-harbor/manifest.json",
        "earth3d/data/catalog.json",
    ] {
        store.seed(key);
    }
    let items = [
        planned(&dir, "earth3d/nyc/manifest.json", b"{}"),
        planned(&dir, "earth3d/nyc/3dtiles/tileset.json", b"{}"),
        planned(&dir, "earth3d/nyc/buildings.pmtiles", b"tiles"),
        planned(&dir, "earth3d/nyc/3dtiles/tiles/0.glb", b"glb"),
    ];

    let report =
        sync_to_store(&store.client(SECRET), &items, &["earth3d/nyc/".to_string()]).expect("sync");

    assert_eq!(report.uploaded, 4);
    assert_eq!(
        report.deleted,
        [
            "earth3d/nyc/3dtiles/tiles/old 7.glb",
            "earth3d/nyc/3dtiles/tiles/old&8.glb",
            "earth3d/nyc/buildings.3tz",
        ]
    );
    assert_eq!(
        store.keys(),
        [
            "earth3d/data/catalog.json",
            "earth3d/nyc-harbor/manifest.json",
            "earth3d/nyc/3dtiles/tiles/0.glb",
            "earth3d/nyc/3dtiles/tileset.json",
            "earth3d/nyc/buildings.pmtiles",
            "earth3d/nyc/manifest.json",
        ]
    );
    let log = store.log();
    let puts: Vec<&str> = log.iter().filter_map(|l| l.strip_prefix("PUT ")).collect();
    assert_eq!(puts.len(), 4);
    assert_eq!(
        puts[2..],
        [
            "earth3d/nyc/3dtiles/tileset.json",
            "earth3d/nyc/manifest.json",
        ],
        "tiles before the tileset that names them, the manifest last"
    );
    let first_delete = log
        .iter()
        .position(|l| l.starts_with("DELETE"))
        .expect("deletes");
    let last_put = log
        .iter()
        .rposition(|l| l.starts_with("PUT"))
        .expect("puts");
    assert!(
        last_put < first_delete,
        "nothing is deleted before every upload landed"
    );
    // Four objects under the prefix when the publish starts, at two per page: the listing
    // took two signed pages.
    assert_eq!(log.iter().filter(|l| l.contains("list-type=2")).count(), 2);
    assert_eq!(
        store
            .client(SECRET)
            .get_object("earth3d/nyc/manifest.json")
            .expect("get"),
        b"{}"
    );
    drop(std::fs::remove_dir_all(&dir));
}

#[test]
fn a_failed_upload_deletes_nothing_and_reports_the_store_error_code() {
    let store = StubStore::start();
    let dir = scratch("stub_denied");
    store.seed("earth3d/nyc/old.glb");
    let items = [planned(&dir, "earth3d/nyc/manifest.json", b"{}")];

    let err = sync_to_store(
        &store.client("wrong-secret"),
        &items,
        &["earth3d/nyc/".to_string()],
    )
    .expect_err("signature must be refused");

    let text = err.to_string();
    assert!(text.contains("HTTP 403 (SignatureDoesNotMatch)"), "{text}");
    assert!(!text.contains("wrong-secret"));
    assert_eq!(store.keys(), ["earth3d/nyc/old.glb"]);
    assert!(store.log().is_empty());
    drop(std::fs::remove_dir_all(&dir));
}

#[test]
fn directories_under_a_prefix_are_listed_by_name() {
    let store = StubStore::start();
    for key in [
        "earth3d/data/catalog.json",
        "earth3d/nyc/manifest.json",
        "earth3d/nyc/a.glb",
        "other/x/manifest.json",
    ] {
        store.seed(key);
    }
    assert_eq!(
        store
            .client(SECRET)
            .list_directories("earth3d/")
            .expect("dirs"),
        ["data", "nyc"]
    );
    assert_eq!(
        store
            .client(SECRET)
            .list_objects("earth3d/nyc/")
            .expect("objects")
            .len(),
        2
    );
}

#[test]
fn an_upload_outlasts_passing_server_errors_and_reports_lasting_ones() {
    let store = StubStore::start();
    let client = store.client(SECRET);

    store.fail_next(2);
    client
        .put_bytes_blocking("a.glb", ("model/gltf-binary", "no-cache"), b"body")
        .expect("the third try is served");
    assert_eq!(store.keys(), ["a.glb"]);
    assert_eq!(store.log(), ["PUT a.glb", "PUT a.glb", "PUT a.glb"]);

    store.fail_next(usize::MAX);
    let err = client
        .put_bytes_blocking("b.glb", ("model/gltf-binary", "no-cache"), b"body")
        .expect_err("a store that keeps failing is reported");
    assert!(
        err.to_string().contains("HTTP 500 (InternalError)"),
        "{err}"
    );
    assert_eq!(store.log().len(), 7, "four tries and no more");
    assert_eq!(store.keys(), ["a.glb"]);
}
