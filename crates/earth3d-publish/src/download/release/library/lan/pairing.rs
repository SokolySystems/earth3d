//! A direct, one-peer invitation. The initial exchange contains only ephemeral
//! public certificates. Both owners must compare the same ordered fingerprint
//! out of band before the archive endpoint becomes usable.

mod discovery;
pub use discovery::Nearby;
mod appliance;
pub use appliance::{Enrollment, MirrorLimits, MirrorStats};
mod inbox;
mod stop;
pub(super) use stop::Shared;

use super::{Channel, Conditions, Identity, LanError, LocalShare, Pair, channel};
use inbox::Inbox;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{IpAddr, SocketAddr},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
pub use stop::LinkStop;

const PROMPT: Duration = Duration::from_secs(90);
const HELLO: Duration = Duration::from_secs(5);
const MAGIC: &[u8; 8] = b"E3DPAIR1";

/// User-visible invitation progress. Never persist certificates or approvals.
pub enum LinkEvent {
    /// Give this temporary local endpoint to the intended recipient.
    Listening(SocketAddr),
    /// The temporary invitation code and endpoint are visible on the selected LAN.
    Visible(SocketAddr, String),
    /// The local discovery listener is ready. No connection is initiated.
    Searching,
    /// One short-lived candidate. Authentication still requires both approvals.
    Found(Nearby),
    /// Ask the owner to compare every group on the two screens.
    Compare(Approval),
    /// Sending is authorized for one verified archive.
    Serving,
    /// Cumulative successfully sent payload for this invitation.
    Sent(u64),
}

/// One prompt for one connection. Drop it to decline.
pub struct Approval {
    fingerprint: String,
    answer: Option<mpsc::SyncSender<bool>>,
}

impl Approval {
    /// Human comparison value for both ephemeral certificates in role order.
    #[must_use]
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Use only following an explicit match confirmation on this device.
    pub fn approve(mut self) {
        if let Some(answer) = self.answer.take() {
            answer.try_send(true).ok();
        }
    }
}

impl Drop for Approval {
    fn drop(&mut self) {
        if let Some(answer) = self.answer.take() {
            answer.try_send(false).ok();
        }
    }
}

/// Positive host conditions, local address and limits for an approved offer.
/// The archive's session byte cap is independently enforced by [LocalShare].
pub struct OfferLimits {
    /// Specific private or loopback address. Wildcards are rejected.
    pub address: IpAddr,
    /// Current power, network and flight conditions.
    pub conditions: Conditions,
    /// Maximum duration of the active service, excluding pairing.
    pub lifetime: Duration,
    /// Maximum archive bytes per second.
    pub rate: u64,
    /// Deadline per accepted request, including TLS and pacing.
    pub block_timeout: Duration,
}

/// One-use worker. Retain the returned stop handle on the host thread.
pub struct Device {
    shared: Arc<stop::Shared>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl Device {
    /// Prepare a cancellable exchange without opening a socket.
    #[must_use]
    pub fn new(provider: Arc<rustls::crypto::CryptoProvider>) -> (Self, LinkStop) {
        let shared = Arc::new(stop::Shared::default());
        (
            Self {
                shared: shared.clone(),
                provider,
            },
            LinkStop(shared),
        )
    }

    /// Invite one recipient after the owner has approved the displayed scope.
    /// Run on a blocking worker. Dropping the stop handle closes the invitation.
    ///
    /// # Errors
    ///
    /// Rejects unavailable conditions, malformed handshakes, declined or expired
    /// prompts, unpaired requests and revoked selections.
    pub fn offer_blocking(
        self,
        share: LocalShare<'_>,
        limits: OfferLimits,
        emit: impl FnMut(LinkEvent),
    ) -> Result<u64, LanError> {
        self.invite_blocking(share, limits, false, emit)
    }

    /// Invite one peer and explicitly allow a temporary LAN announcement.
    /// Reveals the IPv4 endpoint and an ephemeral public certificate to the
    /// local network. Never enable this for an address-only invitation.
    ///
    /// # Errors
    ///
    /// Same as [Self::offer_blocking]. Fails if multicast is unavailable.
    pub fn offer_visible_blocking(
        self,
        share: LocalShare<'_>,
        limits: OfferLimits,
        emit: impl FnMut(LinkEvent),
    ) -> Result<u64, LanError> {
        self.invite_blocking(share, limits, true, emit)
    }

    fn invite_blocking(
        self,
        share: LocalShare<'_>,
        limits: OfferLimits,
        visible: bool,
        mut emit: impl FnMut(LinkEvent),
    ) -> Result<u64, LanError> {
        let conditions = limits.conditions;
        if !conditions.external_power
            || !conditions.unmetered
            || !conditions.idle
            || limits.lifetime.is_zero()
            || limits.block_timeout.is_zero()
            || limits.rate == 0
        {
            return Err(LanError::Denied);
        }
        share.require_live_blocking()?;
        let mut inbox = Inbox::open_blocking(&self.shared, limits.address)?;
        let identity = Identity::generate()?;
        let stream = if visible {
            discovery::invite_blocking(&self.shared, &share, &identity, &mut inbox, &mut emit)?
        } else {
            emit(LinkEvent::Listening(inbox.address()?));
            inbox.accept_blocking(&self.shared, PROMPT)?
        };
        let peer = stream.peer_addr()?.ip();
        let mut hello = Channel::new(stream, HELLO)?;
        self.shared.watch_blocking(hello.stream())?;
        let pair = self.compare_blocking(&mut hello, identity, true, None, MAGIC, &mut emit)?;
        let mut ready = pair.accept_blocking(hello)?;
        self.shared.check()?;
        share.require_live_blocking()?;
        let sha = share.sha256.clone();
        let (mut session, control) = pair.session(share, limits.lifetime, limits.rate)?;
        let end = Instant::now()
            .checked_add(limits.lifetime)
            .ok_or(LanError::Denied)?;
        control.update(conditions);
        ready.write_all(sha.as_bytes())?;
        ready.conn.send_close_notify();
        ready.flush()?;
        self.shared.serve(control)?;
        drop(ready);
        emit(LinkEvent::Serving);
        let mut sent = 0;
        while session.remaining_bytes() > 0 && !self.shared.closed() {
            let left = end.saturating_duration_since(Instant::now());
            let stream = match inbox.accept_blocking(&self.shared, left) {
                Err(LanError::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => break,
                Err(_) if self.shared.closed() => break,
                other => other?,
            };
            if stream.peer_addr()?.ip() != peer {
                continue;
            }
            let count = session.serve_one_blocking(stream, limits.block_timeout)?;
            sent += count;
            emit(LinkEvent::Sent(sent));
        }
        Ok(sent)
    }

    /// Join an owner-provided local address. No archive request is issued.
    /// The returned mirror is scoped to the authenticated offer and endpoint.
    ///
    /// # Errors
    ///
    /// Rejects non-local addresses, invalid credentials, cancellation, missing
    /// approval, or a sender that does not confirm readiness.
    pub fn join_blocking(
        self,
        address: SocketAddr,
        block_timeout: Duration,
        emit: impl FnMut(LinkEvent),
    ) -> Result<Joined, LanError> {
        self.connect_blocking(address, None, block_timeout, emit)
    }

    fn connect_blocking(
        self,
        address: SocketAddr,
        pin: Option<[u8; 32]>,
        block_timeout: Duration,
        mut emit: impl FnMut(LinkEvent),
    ) -> Result<Joined, LanError> {
        channel::validate(address, block_timeout)?;
        self.shared.check()?;
        let stream = std::net::TcpStream::connect_timeout(&address, HELLO)?;
        self.shared.watch_blocking(&stream)?;
        let mut hello = Channel::new(stream, HELLO)?;
        let pair = self.compare_blocking(
            &mut hello,
            Identity::generate()?,
            false,
            pin,
            MAGIC,
            &mut emit,
        )?;
        let mut ready = pair.connect_blocking(hello)?;
        let mut sha = [0; 64];
        ready.read_exact(&mut sha)?;
        self.shared.check()?;
        if !sha.iter().all(u8::is_ascii_hexdigit) {
            return Err(LanError::Denied);
        }
        Ok(Joined {
            device: self,
            pair,
            address,
            sha,
            block_timeout,
        })
    }

    fn compare_blocking(
        &self,
        channel: &mut Channel,
        identity: Identity,
        sender: bool,
        pin: Option<[u8; 32]>,
        purpose: &[u8; 8],
        emit: &mut impl FnMut(LinkEvent),
    ) -> Result<Pair, LanError> {
        let local = identity.certificate();
        let len = u16::try_from(local.len()).map_err(|_| LanError::Denied)?;
        channel.write_all(purpose)?;
        channel.write_all(&len.to_be_bytes())?;
        channel.write_all(local)?;
        let mut magic = [0; MAGIC.len()];
        let mut size = [0; 2];
        channel.read_exact(&mut magic)?;
        channel.read_exact(&mut size)?;
        let n = usize::from(u16::from_be_bytes(size));
        if &magic != purpose || !(1..=4096).contains(&n) {
            return Err(LanError::Denied);
        }
        let mut peer = vec![0; n];
        channel.read_exact(&mut peer)?;
        if pin.is_some_and(|expected| expected != <[u8; 32]>::from(Sha256::digest(&peer))) {
            return Err(LanError::Denied);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.shared.prompt(tx.clone())?;
        let ordered = if sender {
            [local, peer.as_slice()]
        } else {
            [peer.as_slice(), local]
        };
        let mut hash = Sha256::new();
        hash.update(purpose);
        for cert in ordered {
            hash.update(Sha256::digest(cert));
        }
        let fingerprint = hash
            .finalize()
            .as_chunks::<2>()
            .0
            .iter()
            .take(8)
            .map(|[a, b]| format!("{a:02X}{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        emit(LinkEvent::Compare(Approval {
            fingerprint,
            answer: Some(tx),
        }));
        if rx.recv_timeout(PROMPT) != Ok(true) {
            return Err(LanError::Denied);
        }
        self.shared.check()?;
        channel.reset_deadline(PROMPT + HELLO);
        identity.pair(&peer, self.provider.clone())
    }
}

/// A recipient can request only the archive advertised inside the authenticated channel.
pub struct Joined {
    device: Device,
    pair: Pair,
    address: SocketAddr,
    sha: [u8; 64],
    block_timeout: Duration,
}

impl super::LocalMirror for Joined {
    fn cancelled(&self) -> bool {
        self.device.shared.closed()
    }

    fn offers(&self, sha: &str) -> bool {
        sha.as_bytes() == self.sha && !self.device.shared.closed()
    }
    fn read_blocking(&mut self, sha: &str, index: u64, dst: &mut [u8]) -> usize {
        if !self.offers(sha) {
            return 0;
        }
        let Ok(mut mirror) = self.pair.mirror(self.address, self.block_timeout) else {
            return 0;
        };
        mirror.link = Some(&self.device.shared);
        mirror.read_blocking(sha, index, dst)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.shared.stop();
    }
}
