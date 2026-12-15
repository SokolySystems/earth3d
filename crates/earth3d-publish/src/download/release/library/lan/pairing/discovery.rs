//! One-way, opt-in IPv4 announcements. No directory lookup, peer responses
//! or background worker. The certificate is a commitment to the invitation,
//! never an authority for the selected release.

use super::{
    Device, Identity, Inbox, Joined, LanError, LinkEvent, LocalShare, PROMPT, Shared, channel,
};
use mio::{Events, Interest, Poll, Token, Waker};
use rcgen::SigningKey;
use rustls::pki_types::CertificateDer;
use sha2::{Digest, Sha256};
use socket2::{Domain, Socket, Type};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, UdpSocket},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
mod tests;

const GROUP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 43, 51), 49351);
const MAGIC: &[u8; 8] = b"E3DFIND1";
const MAX_PACKET: usize = 1024;
const MAX_RESULTS: usize = 4;
const WINDOW: Duration = Duration::from_millis(2250);
const INTERVAL: Duration = Duration::from_secs(1);
const VALID_FOR: Duration = Duration::from_secs(30);

/// An untrusted discovery result with a short-lived certificate pin. Use
/// [Device::join_nearby_blocking] to enforce the pin when connecting.
#[derive(Clone)]
pub struct Nearby {
    address: SocketAddr,
    pin: [u8; 32],
    received: Instant,
}

impl Nearby {
    /// Ephemeral local endpoint, displayed before connecting.
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Whether the invitation can still be selected without repeating discovery.
    #[must_use]
    pub fn selectable(&self) -> bool {
        self.received.elapsed() <= VALID_FOR
    }

    /// Short human-readable selector only. Both owners must still verify
    /// the complete pairing fingerprint before any transfer.
    #[must_use]
    pub fn code(&self) -> String {
        code(&self.pin)
    }
}

fn code(pin: &[u8; 32]) -> String {
    let [a, b, c, d, ..] = *pin;
    format!("{a:02X}{b:02X}{c:02X}{d:02X}")
}

fn epoch() -> Result<u64, LanError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| LanError::Denied)
}

fn packet(identity: &Identity, addr: SocketAddrV4, now: u64) -> Result<Vec<u8>, LanError> {
    let cert = identity.certificate();
    let len = u16::try_from(cert.len()).map_err(|_| LanError::Denied)?;
    let mut bytes = Vec::with_capacity(MAX_PACKET);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&addr.ip().octets());
    bytes.extend_from_slice(&addr.port().to_be_bytes());
    bytes.extend_from_slice(&now.to_be_bytes());
    bytes.extend_from_slice(&len.to_be_bytes());
    bytes.extend_from_slice(cert);
    let signature = identity.0.signing_key.sign(&bytes)?;
    bytes.extend_from_slice(&signature);
    if bytes.len() > MAX_PACKET {
        return Err(LanError::Denied);
    }
    Ok(bytes)
}

fn parse(bytes: &[u8], source: SocketAddr, now: u64) -> Option<Nearby> {
    if bytes.len() > MAX_PACKET || !channel::local(source.ip()) {
        return None;
    }
    let (ip, rest) = bytes.strip_prefix(MAGIC)?.split_first_chunk::<4>()?;
    let (port, rest) = rest.split_first_chunk::<2>()?;
    let (stamp, rest) = rest.split_first_chunk::<8>()?;
    let (len, rest) = rest.split_first_chunk::<2>()?;
    let address = SocketAddr::new(Ipv4Addr::from(*ip).into(), u16::from_be_bytes(*port));
    if address.ip() != source.ip()
        || address.port() == 0
        || u64::from_be_bytes(*stamp).abs_diff(now) > 5
    {
        return None;
    }
    let (der, signature) = rest.split_at_checked(usize::from(u16::from_be_bytes(*len)))?;
    let cert = CertificateDer::from(der);
    let signed = bytes.get(..bytes.len() - signature.len())?;
    webpki::EndEntityCert::try_from(&cert)
        .ok()?
        .verify_signature(webpki::ring::ECDSA_P256_SHA256, signed, signature)
        .ok()?;
    Some(Nearby {
        address,
        pin: Sha256::digest(der).into(),
        received: Instant::now(),
    })
}

fn outbound_blocking(ip: Ipv4Addr) -> Result<UdpSocket, LanError> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
    socket.bind(&SocketAddr::from((ip, 0)).into())?;
    socket.set_multicast_if_v4(&ip)?;
    socket.set_multicast_ttl_v4(if ip.is_loopback() { 0 } else { 1 })?;
    socket.set_multicast_loop_v4(true)?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

pub(super) fn invite_blocking(
    shared: &Shared,
    share: &LocalShare<'_>,
    identity: &Identity,
    inbox: &mut Inbox,
    emit: &mut impl FnMut(LinkEvent),
) -> Result<TcpStream, LanError> {
    let address = inbox.address()?;
    let SocketAddr::V4(v4) = address else {
        return Err(LanError::Denied);
    };
    let socket = outbound_blocking(*v4.ip())?;
    let start = Instant::now();
    let mut announce = Some(LinkEvent::Visible(
        address,
        code(&Sha256::digest(identity.certificate()).into()),
    ));
    loop {
        if start.elapsed() >= PROMPT {
            return Err(io::Error::from(io::ErrorKind::TimedOut).into());
        }
        share.require_live_blocking()?;
        let bytes = packet(identity, v4, epoch()?)?;
        shared.check()?;
        socket.send_to(&bytes, GROUP)?;
        if let Some(event) = announce.take() {
            emit(event);
        }
        let wait = INTERVAL.min(PROMPT.saturating_sub(start.elapsed()));
        match inbox.accept_blocking(shared, wait) {
            Err(LanError::Io(e)) if e.kind() == io::ErrorKind::TimedOut => {}
            result => return result,
        }
    }
}

fn inbound_blocking(interface: Ipv4Addr) -> Result<UdpSocket, LanError> {
    if !channel::local(interface.into()) {
        return Err(LanError::Denied);
    }
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
    socket.set_reuse_address(true)?;
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    socket.set_reuse_port(true)?;
    #[cfg(target_os = "linux")]
    socket.set_multicast_all_v4(false)?;
    #[cfg(windows)]
    let bind = SocketAddr::from((Ipv4Addr::UNSPECIFIED, GROUP.port()));
    #[cfg(not(windows))]
    let bind = SocketAddr::V4(GROUP);
    socket.bind(&bind.into())?;
    socket.join_multicast_v4(GROUP.ip(), &interface)?;
    Ok(socket.into())
}

impl Device {
    /// Passively collect up to four temporary LAN offers on one local interface
    /// for 2.25 seconds after explicit consent. No probes or replies are sent.
    ///
    /// # Errors
    ///
    /// Fails if listener setup fails, permission is withdrawn or the interface is invalid.
    pub fn find_blocking(
        self,
        interface: Ipv4Addr,
        emit: impl FnMut(LinkEvent),
    ) -> Result<(), LanError> {
        self.shared.check()?;
        let socket = inbound_blocking(interface)?;
        self.collect_blocking(socket, interface, emit)
    }

    fn collect_blocking(
        &self,
        socket: UdpSocket,
        interface: Ipv4Addr,
        mut emit: impl FnMut(LinkEvent),
    ) -> Result<(), LanError> {
        socket.set_nonblocking(true)?;
        let mut udp = mio::net::UdpSocket::from_std(socket);
        let mut poll = Poll::new()?;
        let wake = Arc::new(Waker::new(poll.registry(), Token(1))?);
        self.shared.listen(wake)?;
        poll.registry()
            .register(&mut udp, Token(0), Interest::READABLE)?;
        let mut events = Events::with_capacity(2);
        let mut buf = [0; MAX_PACKET + 1];
        let mut seen = Vec::with_capacity(MAX_RESULTS);
        let mut remaining = 128_u16;
        let start = Instant::now();
        emit(LinkEvent::Searching);
        while seen.len() < MAX_RESULTS && remaining > 0 {
            self.shared.check()?;
            let wait = WINDOW.saturating_sub(start.elapsed());
            if wait.is_zero() {
                break;
            }
            match udp.recv_from(&mut buf) {
                Ok((n, addr)) => {
                    remaining -= 1;
                    if addr.ip().is_loopback() == interface.is_loopback()
                        && let Some(data) = buf.get(..n)
                        && let Some(found) = parse(data, addr, epoch()?)
                        && !seen.contains(&found.pin)
                    {
                        seen.push(found.pin);
                        emit(LinkEvent::Found(found));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if let Err(e) = poll.poll(&mut events, Some(wait))
                        && e.kind() != io::ErrorKind::Interrupted
                    {
                        return Err(e.into());
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        self.shared.check()
    }

    /// Connect to a selected result, requiring exactly its advertised certificate
    /// before showing the two-device comparison.
    ///
    /// # Errors
    ///
    /// Rejects stale results and certificate changes as well as all failures of
    /// [Device::join_blocking]. Never silently retries without the pin.
    pub fn join_nearby_blocking(
        self,
        found: Nearby,
        block_timeout: Duration,
        emit: impl FnMut(LinkEvent),
    ) -> Result<Joined, LanError> {
        if !found.selectable() {
            return Err(LanError::Denied);
        }
        self.connect_blocking(found.address, Some(found.pin), block_timeout, emit)
    }
}
