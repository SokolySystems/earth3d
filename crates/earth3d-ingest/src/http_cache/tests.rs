use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Barrier};
use std::thread;

use super::HttpCache;

const CALLERS: usize = 16;
const BODY: &[u8] = b"one body for every caller";

/// Whether a whole request head arrived before the client closed the connection.
fn read_request(stream: &mut TcpStream) -> bool {
    let mut seen = Vec::new();
    let mut byte = [0_u8; 1];
    while !seen.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => seen.push(byte[0]),
            _ => break,
        }
    }
    seen.ends_with(b"\r\n\r\n")
}

/// Answers `CALLERS` requests only once every one of them has arrived, so all callers miss
/// the cache together and store the body at the same moment.
fn serve_all_at_once(listener: TcpListener) {
    let mut waiting = Vec::new();
    for stream in listener.incoming().take(CALLERS) {
        let mut stream = stream.expect("connection");
        read_request(&mut stream);
        waiting.push(stream);
    }
    let answers: Vec<_> = waiting
        .into_iter()
        .map(|mut stream| {
            thread::spawn(move || {
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    BODY.len()
                );
                stream.write_all(head.as_bytes()).expect("head");
                stream.write_all(BODY).expect("body");
            })
        })
        .collect();
    for answer in answers {
        answer.join().expect("answer");
    }
}

#[test]
fn callers_missing_on_one_url_together_all_get_the_body() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/tile.bin", listener.local_addr().expect("addr"));
    let server = thread::spawn(move || serve_all_at_once(listener));

    let dir = std::env::temp_dir().join(format!("earth3d_http_cache_{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let cache = HttpCache::new(&dir).expect("cache");
    let start = Arc::new(Barrier::new(CALLERS));
    let callers: Vec<_> = (0..CALLERS)
        .map(|_| {
            let (cache, url, start) = (cache.clone(), url.clone(), Arc::clone(&start));
            thread::spawn(move || {
                start.wait();
                cache.get_bytes(&url)
            })
        })
        .collect();
    for caller in callers {
        let bytes = caller
            .join()
            .expect("caller")
            .expect("every caller is served");
        assert_eq!(bytes, BODY);
    }
    server.join().expect("server");

    let left: Vec<_> = std::fs::read_dir(dir.join("http"))
        .expect("cache dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].ends_with(".bin"), "{left:?}");
    assert_eq!(cache.get_bytes(&url).expect("cached"), BODY);
    std::fs::remove_dir_all(&dir).ok();
}

/// Answers two requests, keeping each connection open for the next one, and returns how many
/// connections the client needed for them.
fn serve_two_keeping_alive(listener: &TcpListener) -> usize {
    let (mut connections, mut served) = (0_usize, 0_usize);
    while served < 2 {
        let (mut stream, _) = listener.accept().expect("connection");
        connections += 1;
        while served < 2 && read_request(&mut stream) {
            let head = format!(
                "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\n\r\n",
                BODY.len()
            );
            stream.write_all(head.as_bytes()).expect("head");
            stream.write_all(BODY).expect("body");
            served += 1;
        }
    }
    connections
}

#[test]
fn header_probes_in_a_row_share_one_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/tile.bin", listener.local_addr().expect("addr"));
    let server = thread::spawn(move || serve_two_keeping_alive(&listener));

    let dir = std::env::temp_dir().join(format!("earth3d_http_probe_{}", std::process::id()));
    let cache = HttpCache::new(&dir).expect("cache");
    for _ in 0..2 {
        let allowed = cache
            .response_header(
                &url,
                ("Origin", "https://viewer.example.test"),
                "Access-Control-Allow-Origin",
            )
            .expect("probe");
        assert_eq!(allowed.as_deref(), Some("*"));
    }
    assert_eq!(server.join().expect("server"), 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_unkept_fetch_leaves_nothing_in_the_cache() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/node", listener.local_addr().expect("address"));
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("connection");
        read_request(&mut stream);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            BODY.len()
        );
        stream.write_all(head.as_bytes()).expect("head");
        stream.write_all(BODY).expect("body");
    });
    let root = std::env::temp_dir().join(format!("earth3d_http_unkept_{}", std::process::id()));
    std::fs::remove_dir_all(&root).ok();
    let cache = HttpCache::new(&root).expect("cache");

    assert_eq!(cache.get_bytes_unkept(&url).expect("fetch"), BODY);
    server.join().expect("server");
    let kept = std::fs::read_dir(root.join("http")).map_or(0, Iterator::count);
    assert_eq!(kept, 0, "the body was written to the cache");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_body_cut_short_is_asked_for_again() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/tile", listener.local_addr().expect("address"));
    let server = thread::spawn(move || {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            BODY.len()
        );
        // The first answer promises the whole body and closes after half of it.
        for sent in [BODY.len() / 2, BODY.len()] {
            let (mut stream, _) = listener.accept().expect("connection");
            read_request(&mut stream);
            stream.write_all(head.as_bytes()).expect("head");
            stream.write_all(&BODY[..sent]).expect("body");
        }
    });
    let root = std::env::temp_dir().join(format!("earth3d_http_cut_{}", std::process::id()));
    std::fs::remove_dir_all(&root).ok();
    let cache = HttpCache::new(&root).expect("cache");

    assert_eq!(cache.get_bytes_unkept(&url).expect("second answer"), BODY);
    server.join().expect("server");
    std::fs::remove_dir_all(&root).ok();
}
