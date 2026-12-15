//! Optional one-block HTTPS exchange between paired local devices. The host
//! handles consent, out-of-band certificate exchange, listening and shutdown.
//! Constructing a pair does not bind, connect, advertise or persist an identity.

mod channel;
mod pairing;
pub use pairing::{
    Approval, Device, Enrollment, Joined, LinkEvent, LinkStop, MirrorLimits, MirrorStats, Nearby,
    OfferLimits,
};
mod range;
mod registry;
pub use registry::{DeviceRegistry, PreferredMirror};
mod session;
mod station;
pub use station::Station;

pub use session::{Conditions, Control, Session};

use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::Arc,
    time::Duration,
};

use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName},
    server::WebPkiClientVerifier,
};

use super::{LocalMirror, LocalShare, PublishError};
use channel::Channel;
use range::Block;

const NAME: &str = "earth3d.invalid";

#[cfg(test)]
pub(crate) fn test_provider() -> std::sync::Arc<rustls::crypto::CryptoProvider> {
    #[allow(
        deprecated,
        reason = "use the LAN build's ring backend without global defaults"
    )]
    let ring = rustls::crypto::ring::default_provider();
    std::sync::Arc::new(ring)
}

/// Errors stay local. Never serialize paths, keys, peer details or library errors.
#[derive(Debug, thiserror::Error)]
pub enum LanError {
    /// Could not generate an ephemeral identity.
    #[error("local certificate generation failed")]
    Certificate(#[from] rcgen::Error),
    /// Invalid TLS configuration or handshake.
    #[error("local TLS failed")]
    Tls(#[from] rustls::Error),
    /// Invalid peer trust configuration.
    #[error("invalid client verifier")]
    Verifier(#[from] rustls::server::VerifierBuilderError),
    /// Unpaired certificate, destination outside local address space or invalid request.
    #[error("local mirror request denied")]
    Denied,
    /// Socket, timeout or stream failure.
    #[error("local mirror I/O failed")]
    Io(#[from] io::Error),
    /// A selected block could not be authorized or verified.
    #[error("local block unavailable")]
    Archive(#[from] PublishError),
}

/// Ephemeral local TLS identity. Only its public certificate may leave the device.
pub struct Identity(rcgen::CertifiedKey<rcgen::KeyPair>);

impl Identity {
    /// Generate a fresh key for this pairing session.
    ///
    /// # Errors
    ///
    /// Fails if certificate generation fails.
    pub fn generate() -> Result<Self, LanError> {
        // E3DFIND1 receivers verify P-256 signatures regardless of the
        // certificate library's preferred algorithm for new TLS identities.
        let signing_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
        let cert =
            rcgen::CertificateParams::new(vec![NAME.to_owned()])?.self_signed(&signing_key)?;
        Ok(Self(rcgen::CertifiedKey { cert, signing_key }))
    }

    /// Public certificate for authenticated out-of-band exchange with one peer.
    #[must_use]
    pub fn certificate(&self) -> &[u8] {
        self.0.cert.der().as_ref()
    }

    /// Trust only the certificate explicitly confirmed by the device owner.
    /// Never accept a certificate based solely on network discovery.
    ///
    /// # Errors
    ///
    /// Rejects invalid TLS credentials and self-pairing.
    pub fn pair(
        &self,
        confirmed_peer: &[u8],
        provider: Arc<rustls::crypto::CryptoProvider>,
    ) -> Result<Pair, LanError> {
        Station::from_identity(self).pair(confirmed_peer, provider)
    }
}

struct Server {
    pins: Vec<CertificateDer<'static>>,
    config: Arc<ServerConfig>,
}

/// A mutually authenticated peer. No permission to read a library is implied.
pub struct Pair {
    peer: CertificateDer<'static>,
    client: Arc<ClientConfig>,
    server: Server,
}

impl Server {
    fn accept_blocking(
        &self,
        mut channel: Channel,
    ) -> Result<StreamOwned<ServerConnection, Channel>, LanError> {
        let mut tls = ServerConnection::new(self.config.clone())?;
        tls.complete_io(&mut channel)?;
        if !tls
            .peer_certificates()
            .and_then(|certs| certs.first())
            .is_some_and(|leaf| self.pins.contains(leaf))
        {
            return Err(LanError::Denied);
        }
        Ok(StreamOwned::new(tls, channel))
    }
}

impl Pair {
    fn accept_blocking(
        &self,
        channel: Channel,
    ) -> Result<StreamOwned<ServerConnection, Channel>, LanError> {
        self.server.accept_blocking(channel)
    }

    fn connect_blocking(
        &self,
        mut channel: Channel,
    ) -> Result<StreamOwned<ClientConnection, Channel>, LanError> {
        let name = ServerName::try_from(NAME).map_err(|_| LanError::Denied)?;
        let mut tls = ClientConnection::new(self.client.clone(), name)?;
        tls.complete_io(&mut channel)?;
        if tls.peer_certificates().and_then(|certs| certs.first()) != Some(&self.peer) {
            return Err(LanError::Denied);
        }
        Ok(StreamOwned::new(tls, channel))
    }

    /// Use a numeric local address and total deadline per block. The first
    /// connection is deferred until a signed, eligible block is requested.
    ///
    /// # Errors
    ///
    /// Rejects non-local destinations or an empty deadline.
    pub fn mirror(&self, addr: SocketAddr, timeout: Duration) -> Result<Mirror<'_>, LanError> {
        channel::validate(addr, timeout)?;
        Ok(Mirror {
            pair: self,
            link: None,
            addr,
            timeout,
        })
    }
}

/// An opt-in direct HTTPS mirror with no DNS, redirects or proxy.
pub struct Mirror<'a> {
    pair: &'a Pair,
    link: Option<&'a pairing::Shared>,
    addr: SocketAddr,
    timeout: Duration,
}

impl Mirror<'_> {
    fn request_blocking(&self, sha: &str, index: u64, dst: &mut [u8]) -> Result<usize, LanError> {
        let block = Block::new(sha, index, dst.len() as u64)?;
        let channel = Channel::connect_blocking(self.addr, self.timeout)?;
        if let Some(stop) = self.link {
            stop.watch_blocking(channel.stream())?;
        }
        let mut stream = self.pair.connect_blocking(channel)?;
        stream.write_all(block.request(sha).as_bytes())?;
        stream.flush()?;
        block.validate_response(&range::header_blocking(&mut stream)?)?;
        let mut received = 0;
        while let Some(tail) = dst.get_mut(received..)
            && !tail.is_empty()
        {
            match stream.read(tail) {
                Ok(0) | Err(_) => break,
                Ok(n) => received += n,
            }
        }
        Ok(received)
    }
}

impl LocalMirror for Mirror<'_> {
    fn read_blocking(&mut self, sha256: &str, index: u64, dst: &mut [u8]) -> usize {
        self.request_blocking(sha256, index, dst)
            .unwrap_or_default()
    }
}
