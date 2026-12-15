//! Foreground NAS workers. All clients share one paced block queue and budget.
//! A fresh ephemeral exchange protects persistent certificates during enrollment.

use super::super::{Session, Station};
use super::*;
use rustls::pki_types::CertificateDer;

/// Choose one role for a one-time, explicitly confirmed enrollment.
pub enum Enrollment {
    /// Wait for one peer on a specific private address. Port zero selects a free port.
    Listen(SocketAddr),
    /// Request enrollment at an operator-supplied private address.
    Connect(SocketAddr),
}

/// The operator's aggregate service limits for one foreground run.
pub struct MirrorLimits {
    /// Private local address. Port zero selects a free port.
    pub bind: SocketAddr,
    /// Maximum authorized runtime.
    pub lifetime: Duration,
    /// Maximum time for one request including authentication and pacing.
    pub block_timeout: Duration,
    /// Aggregate allowed map bytes. Aborted sends are charged conservatively.
    pub bytes: u64,
    /// Aggregate map bytes per second.
    pub rate: u64,
    /// Positive host conditions required to begin service.
    pub conditions: Conditions,
}

/// Local-only counters. No file names, region IDs, peer identities or client addresses.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct MirrorStats {
    /// Bound private endpoint.
    pub address: SocketAddr,
    /// Fully served blocks.
    pub blocks: u64,
    /// Failed or rejected connections.
    pub rejected: u64,
    /// Reserved payload including interrupted sends.
    pub charged_bytes: u64,
    /// Successfully completed payload.
    pub completed_bytes: u64,
}

impl Device {
    /// Register two appliances. Both owners must confirm the full comparison
    /// and explicitly grant durable trust. Returns the peer's public certificate
    /// for the host to store under a local name. Does not grant map access.
    ///
    /// # Errors
    ///
    /// Rejects normal game invitations, unconfirmed handshakes and invalid peers.
    pub fn enroll_blocking(
        self,
        station: &Station,
        role: Enrollment,
        mut emit: impl FnMut(LinkEvent),
    ) -> Result<Vec<u8>, LanError> {
        self.shared.check()?;
        let (socket, server) = match role {
            Enrollment::Listen(address) => {
                let mut inbox = Inbox::bind_blocking(&self.shared, address)?;
                emit(LinkEvent::Listening(inbox.address()?));
                (inbox.accept_blocking(&self.shared, PROMPT)?, true)
            }
            Enrollment::Connect(address) => {
                channel::validate(address, HELLO)?;
                (
                    std::net::TcpStream::connect_timeout(&address, HELLO)?,
                    false,
                )
            }
        };
        self.shared.watch_blocking(&socket)?;
        let mut channel = Channel::new(socket, HELLO)?;
        let pair = self.compare_blocking(
            &mut channel,
            Identity::generate()?,
            server,
            None,
            b"E3DREG01",
            &mut emit,
        )?;
        let public = if server {
            let mut stream = pair.accept_blocking(channel)?;
            stream.sock.reset_deadline(HELLO);
            station.exchange_blocking(stream)?
        } else {
            let mut stream = pair.connect_blocking(channel)?;
            stream.sock.reset_deadline(HELLO);
            station.exchange_blocking(stream)?
        };
        self.shared.check()?;
        Ok(public)
    }

    /// Serve approved map layers to explicitly enrolled clients until revoked,
    /// out of budget, or expired. The host callback runs before the next block
    /// and at least once per idle second. Return false to stop. Use [LinkStop]
    /// to also interrupt a currently running request. No announcement is made.
    ///
    /// # Errors
    ///
    /// Rejects invalid settings or credentials, stale approvals and storage errors.
    pub fn serve_mirror_blocking(
        self,
        station: &Station,
        clients: Vec<Vec<u8>>,
        shares: Vec<LocalShare<'_>>,
        limits: MirrorLimits,
        mut permitted: impl FnMut(MirrorStats) -> bool,
    ) -> Result<MirrorStats, LanError> {
        let c = limits.conditions;
        if !(c.external_power && c.idle && c.unmetered)
            || limits.block_timeout.is_zero()
            || shares.len() > 128
            || !channel::local(limits.bind.ip())
        {
            return Err(LanError::Denied);
        }
        for (i, share) in shares.iter().enumerate() {
            if shares.iter().take(i).any(|s| s.sha256 == share.sha256) {
                return Err(LanError::Denied);
            }
            share.require_live_blocking()?;
        }
        let pins = clients.into_iter().map(CertificateDer::from).collect();
        let server = station.server(pins, self.provider.clone())?;
        let (mut session, control) =
            server.session(shares, limits.lifetime, limits.rate, limits.bytes)?;
        let mut inbox = Inbox::bind_blocking(&self.shared, limits.bind)?;
        let mut stats = MirrorStats {
            address: inbox.address()?,
            blocks: 0,
            rejected: 0,
            charged_bytes: 0,
            completed_bytes: 0,
        };
        let start = Instant::now();
        control.update(c);
        self.shared.serve(control)?;
        while session.remaining_bytes() > 0 && !self.shared.closed() && permitted(stats) {
            let left = limits.lifetime.saturating_sub(start.elapsed());
            if left.is_zero() {
                break;
            }
            let stream = match inbox.accept_blocking(&self.shared, left.min(Duration::from_secs(1)))
            {
                Err(LanError::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(_) if self.shared.closed() => break,
                result => result?,
            };
            if !permitted(stats) {
                break;
            }
            account_blocking(&mut session, stream, &limits, &mut stats)?;
        }
        Ok(stats)
    }
}

fn account_blocking(
    session: &mut Session<'_, '_>,
    stream: std::net::TcpStream,
    limits: &MirrorLimits,
    stats: &mut MirrorStats,
) -> Result<(), LanError> {
    let result = session.serve_one_blocking(stream, limits.block_timeout);
    stats.charged_bytes = limits.bytes - session.remaining_bytes();
    match result {
        Ok(n) => {
            stats.blocks = stats.blocks.wrapping_add(1);
            stats.completed_bytes += n;
        }
        Err(e @ LanError::Archive(_)) => return Err(e),
        Err(_) => stats.rejected = stats.rejected.wrapping_add(1),
    }
    Ok(())
}
