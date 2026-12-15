use super::*;
use std::{net::TcpListener, sync::mpsc};

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;

fn device() -> (Device, super::super::LinkStop) {
    Device::new(crate::library::lan::test_provider())
}

#[test]
fn discovery_packets_verify_with_the_e3dfind1_wire_algorithm() {
    let identity = Identity::generate().unwrap();
    let listener = TcpListener::bind((LOCAL, 0)).unwrap();
    let SocketAddr::V4(addr) = listener.local_addr().unwrap() else {
        panic!("IPv4 expected")
    };
    let bytes = packet(&identity, addr, epoch().unwrap()).unwrap();
    let cert = CertificateDer::from(identity.certificate());
    let (signed, signature) = bytes.split_at(8 + 4 + 2 + 8 + 2 + cert.len());
    assert!(signed.starts_with(b"E3DFIND1"));
    webpki::EndEntityCert::try_from(&cert)
        .unwrap()
        .verify_signature(webpki::ring::ECDSA_P256_SHA256, signed, signature)
        .unwrap();
}

#[test]
fn signed_invitation_rejects_changed_expired_truncated_and_redirected_packets() {
    let identity = Identity::generate().unwrap();
    let local = UdpSocket::bind((LOCAL, 0)).unwrap().local_addr().unwrap();
    let SocketAddr::V4(addr) = local else {
        panic!("IPv4 expected")
    };
    let now = epoch().unwrap();
    let mut bytes = packet(&identity, addr, now).unwrap();
    let candidate = parse(&bytes, local, now).unwrap();
    assert_eq!(candidate.address(), local);
    assert_eq!(
        candidate.code(),
        code(&Sha256::digest(identity.certificate()).into())
    );
    assert!(parse(&bytes, local, now + 6).is_none());
    assert!(parse(&bytes, local, now - 6).is_none());
    assert!(
        parse(
            &bytes,
            SocketAddr::from(([192, 168, 1, 5], addr.port())),
            now
        )
        .is_none()
    );
    for i in 0..bytes.len() {
        assert!(parse(&bytes[..i], local, now).is_none());
        bytes[i] ^= 1;
        assert!(parse(&bytes, local, now).is_none());
        bytes[i] ^= 1;
    }
    bytes.push(1);
    assert!(parse(&bytes, local, now).is_none());
}

#[test]
fn listener_ignores_bad_packets_deduplicates_and_stops_at_the_result_limit() {
    let (search, _control) = device();
    let recv = UdpSocket::bind((LOCAL, 0)).unwrap();
    let send = UdpSocket::bind((LOCAL, 0)).unwrap();
    let addr = recv.local_addr().unwrap();
    let SocketAddr::V4(source) = send.local_addr().unwrap() else {
        panic!("IPv4 expected")
    };
    let mut expected = Vec::new();
    send.send_to(&[0; MAX_PACKET + 1], addr).unwrap();
    for _ in 0..=MAX_RESULTS {
        let identity = Identity::generate().unwrap();
        let data = packet(&identity, source, epoch().unwrap()).unwrap();
        expected.push(code(&Sha256::digest(identity.certificate()).into()));
        send.send_to(&data, addr).unwrap();
        send.send_to(&data, addr).unwrap();
    }
    let mut results = Vec::new();
    search
        .collect_blocking(recv, LOCAL, |event| {
            if let LinkEvent::Found(c) = event {
                results.push(c.code())
            }
        })
        .unwrap();
    assert_eq!(results, expected[..MAX_RESULTS]);
}

#[test]
fn revocation_wakes_a_waiting_search_and_never_yields_a_peer() {
    let (search, control) = device();
    let recv = UdpSocket::bind((LOCAL, 0)).unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|s| {
        let worker =
            s.spawn(|| search.collect_blocking(recv, LOCAL, |event| tx.send(event).unwrap()));
        assert!(matches!(
            rx.recv_timeout(WINDOW).unwrap(),
            LinkEvent::Searching
        ));
        control.stop();
        assert!(matches!(worker.join().unwrap(), Err(LanError::Denied)));
        assert!(rx.try_recv().is_err());
    });
    assert!(matches!(
        search.find_blocking(LOCAL, |_| panic!("cancelled")),
        Err(LanError::Denied)
    ));
    assert!(matches!(
        inbound_blocking(Ipv4Addr::UNSPECIFIED),
        Err(LanError::Denied)
    ));
}

#[test]
fn changed_peer_certificate_is_rejected_before_confirmation() {
    let listener = TcpListener::bind((LOCAL, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let SocketAddr::V4(v4) = addr else {
        panic!("IPv4 expected")
    };
    let identity = Identity::generate().unwrap();
    let now = epoch().unwrap();
    let found = parse(&packet(&identity, v4, now).unwrap(), addr, now).unwrap();
    let (guest, _control) = device();
    std::thread::scope(|s| {
        let work =
            s.spawn(|| guest.join_nearby_blocking(found, WINDOW, |_| panic!("unconfirmed peer")));
        let (conn, _) = listener.accept().unwrap();
        let (other, _end) = device();
        let mut channel = super::super::Channel::new(conn.try_clone().unwrap(), WINDOW).unwrap();
        let result = other.compare_blocking(
            &mut channel,
            Identity::generate().unwrap(),
            true,
            None,
            super::super::MAGIC,
            &mut drop,
        );
        assert!(result.is_err());
        assert!(matches!(work.join().unwrap(), Err(LanError::Denied)));
        conn.shutdown(std::net::Shutdown::Both).ok();
    });
}

#[test]
#[ignore = "requires IPv4 multicast on loopback"]
fn multicast_on_loopback_never_routes_off_the_host() {
    let recv = inbound_blocking(LOCAL).unwrap();
    let send = outbound_blocking(LOCAL).unwrap();
    assert_eq!(send.multicast_ttl_v4().unwrap(), 0);
    let SocketAddr::V4(addr) = send.local_addr().unwrap() else {
        panic!("IPv4 expected")
    };
    let identity = Identity::generate().unwrap();
    let bytes = packet(&identity, addr, epoch().unwrap()).unwrap();
    send.send_to(&bytes, GROUP).unwrap();
    recv.set_read_timeout(Some(WINDOW)).unwrap();
    let mut buf = [0; MAX_PACKET];
    let (n, from) = recv.recv_from(&mut buf).unwrap();
    assert_eq!(from, SocketAddr::V4(addr));
    assert_eq!(&buf[..n], &bytes);
    assert!(parse(&buf[..n], from, epoch().unwrap()).is_some());
}
