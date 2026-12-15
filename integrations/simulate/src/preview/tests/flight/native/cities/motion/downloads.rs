//! Only the synthetic signed archive is exposed to the loopback client.
//! Keep measured submissions separate from blocking screenshot readbacks.

use super::*;
use crate::{
    FlightDownloads,
    panel::grid::{REGION, publish_grid},
    resources::APP,
};
use earth3d_publish::download::release::MapScope;
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    thread,
};

mod tests;

const TARGET: Duration = Duration::from_nanos(16_666_667);
const FRAMES: u64 = 30 + 2 * SPAN;

fn serve_blocking(listener: &TcpListener, base: &str, file: &str) -> u64 {
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let mut input = BufReader::new(&stream);
    let mut line = String::new();
    input.read_line(&mut line).unwrap();
    assert_eq!(line, format!("GET /{REGION}/{file} HTTP/1.1\r\n"));
    loop {
        line.clear();
        assert!(input.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
    }
    let body = std::fs::read(Path::new(base).join(REGION).join(file)).unwrap();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(&body).unwrap();
    body.len() as u64
}

struct Wake(std::net::SocketAddr);

impl Drop for Wake {
    fn drop(&mut self) {
        TcpStream::connect(self.0).ok();
    }
}

fn replay_blocking(map: &mut NativeScenery, gpu: &HostGpu, ceiling: u64) -> (Value, Vec<u8>) {
    if ceiling == 0 {
        let mut frames = Vec::new();
        for i in 0..FRAMES {
            let mut frame = render(map, gpu, i);
            frame["resident"] = json!(map.scenery_stats().unwrap().resident_bytes);
            frames.push(frame);
        }
        assert_eq!(map.read_stats().failed, 0);
        return (json!({"frames":frames}), map.read_rgba_blocking().unwrap());
    }
    let tmp = tempfile::tempdir().unwrap();
    let (library, base) = publish_grid(tmp.path(), 4);
    let library = library.with_download_limit(NonZeroU64::new(ceiling).unwrap());
    let bandwidth = library.download_bandwidth();
    let mut controller = FlightDownloads::new(&library, TARGET);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let publisher = format!("http://{addr}");
    thread::scope(|scope| {
        let job = scope.spawn(|| {
            let _wake = Wake(addr);
            let start = Instant::now();
            let step = library
                .sync_limited_blocking(
                    APP,
                    REGION,
                    MapScope::Vector,
                    earth3d_publish::library::Source::Publisher(&publisher),
                    u64::MAX,
                )
                .unwrap();
            (step.transferred_bytes, start.elapsed())
        });
        serve_blocking(&listener, &base, "release.json");
        let bytes = serve_blocking(&listener, &base, "buildings.pmtiles");
        let mut frames = Vec::new();
        for i in 0..FRAMES {
            let mut frame = render(map, gpu, i);
            let us = frame["us"].as_u64().unwrap();
            controller.after_frame(map, Duration::from_micros(us));
            let rate = bandwidth.limit().unwrap().get();
            assert!(rate <= ceiling);
            frame["rate"] = json!(rate);
            frame["active"] = json!(!job.is_finished());
            frame["resident"] = json!(map.scenery_stats().unwrap().resident_bytes);
            frames.push(frame);
        }
        let pixels = map.read_rgba_blocking().unwrap();
        let (got, elapsed) = job.join().unwrap();
        assert_eq!(bytes, got);
        assert_eq!(library.delivery_traffic().archives.body_bytes, bytes);
        assert!(library.open_blocking(APP, REGION).is_ok());
        assert_eq!(map.read_stats().failed, 0);
        assert!(bandwidth.wait_time() > Duration::ZERO);
        let report = json!({"frames":frames,"bytes":got,"elapsed_us":elapsed.as_micros(),
            "wait_us":bandwidth.wait_time().as_micros(),"ceiling":ceiling});
        (report, pixels)
    })
}
