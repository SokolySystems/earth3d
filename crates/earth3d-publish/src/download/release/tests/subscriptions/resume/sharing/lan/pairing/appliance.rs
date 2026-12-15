use super::*;
use crate::library::lan::{Enrollment, LanError, MirrorLimits, Station};
mod tests;

fn config(bytes: u64) -> MirrorLimits {
    MirrorLimits {
        bind: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        lifetime: Duration::from_secs(30),
        rate: 32 << 20,
        bytes,
        block_timeout: TIMEOUT,
        conditions: IDLE,
    }
}

fn enroll(host: &Station, guest: &Station, approve: bool) -> Option<(Vec<u8>, Vec<u8>)> {
    let (server, _stop) = devices();
    let (client, _quit) = devices();
    let (tx, events) = mpsc::channel();
    let (reply, peer) = mpsc::channel();
    std::thread::scope(|s| {
        let worker = s.spawn(|| {
            server.enroll_blocking(host, Enrollment::Listen(config(1).bind), |e| {
                tx.send(e).unwrap()
            })
        });
        let addr = listening(&events);
        let request = s.spawn(move || {
            client.enroll_blocking(guest, Enrollment::Connect(addr), |e| reply.send(e).unwrap())
        });
        let a = compare(&events);
        let b = compare(&peer);
        assert_eq!(a.fingerprint(), b.fingerprint());
        if approve {
            a.approve()
        } else {
            drop(a)
        }
        b.approve();
        let stored = worker.join().unwrap();
        let reply = request.join().unwrap();
        assert_eq!(stored.is_ok(), approve);
        assert_eq!(reply.is_ok(), approve);
        stored.ok().zip(reply.ok())
    })
}
