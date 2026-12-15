use super::*;
use crate::library::{
    LocalMirror,
    lan::{Conditions, Identity, Pair, Session},
};
use std::{net::TcpListener, time::Duration};

mod tests;

const IDLE: Conditions = Conditions {
    external_power: true,
    unmetered: true,
    idle: true,
};
const TIMEOUT: Duration = Duration::from_secs(5);

fn provider() -> std::sync::Arc<rustls::crypto::CryptoProvider> {
    #[allow(
        deprecated,
        reason = "use the LAN build's ring backend without global defaults"
    )]
    let ring = rustls::crypto::ring::default_provider();
    std::sync::Arc::new(ring)
}

fn paired(a: &Identity, b: &Identity) -> Pair {
    a.pair(b.certificate(), provider()).unwrap()
}

struct WakeAccept<'a> {
    addr: std::net::SocketAddr,
    accepted: &'a std::sync::atomic::AtomicBool,
}

impl Drop for WakeAccept<'_> {
    fn drop(&mut self) {
        // A client regression can reject a request before opening a socket.
        // Release the scoped accept worker even if the client panics.
        if !self.accepted.load(std::sync::atomic::Ordering::Acquire) {
            std::net::TcpStream::connect_timeout(&self.addr, TIMEOUT).ok();
        }
    }
}

fn exchange_blocking<T>(
    server: &mut Session<'_, '_>,
    client: &Pair,
    request: impl FnOnce(&mut dyn LocalMirror) -> T,
) -> (T, Result<u64, crate::library::lan::LanError>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let mut mirror = client.mirror(addr, TIMEOUT).unwrap();
    let accepted = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        let worker = s.spawn(|| {
            let (stream, _) = listener.accept().unwrap();
            accepted.store(true, std::sync::atomic::Ordering::Release);
            server.serve_one_blocking(stream, TIMEOUT)
        });
        let wake = WakeAccept {
            addr,
            accepted: &accepted,
        };
        let result = request(&mut mirror);
        drop(wake);
        (result, worker.join().unwrap())
    })
}
mod pairing;
