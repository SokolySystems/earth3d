//! Optional one-block HTTPS exchange between paired local devices. The host
//! handles consent, out-of-band certificate exchange, listening and shutdown.
//! Constructing a pair does not bind, connect, advertise or persist an identity.

mod channel;
mod range;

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
        Ok(Self(rcgen::generate_simple_self_signed(vec![
            NAME.to_owned(),
        ])?))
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
        if confirmed_peer == self.certificate() {
            return Err(LanError::Denied);
        }
        let peer = CertificateDer::from(confirmed_peer.to_vec());
        let mut roots = RootCertStore::empty();
        roots.add(peer.clone())?;
        let verifier =
            WebPkiClientVerifier::builder_with_provider(Arc::new(roots.clone()), provider.clone())
                .build()?;
        let key = || PrivatePkcs8KeyDer::from(self.0.signing_key.serialize_der()).into();
        let chain = || vec![self.0.cert.der().clone()];
        let server = ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(verifier)
            .with_single_cert(chain(), key())?;
        let client = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots)
            .with_client_auth_cert(chain(), key())?;
        Ok(Pair {
            peer,
            client: Arc::new(client),
            server: Arc::new(server),
        })
    }
}

/// A mutually authenticated peer. No permission to read a library is implied.
pub struct Pair {
    peer: CertificateDer<'static>,
    client: Arc<ClientConfig>,
    server: Arc<ServerConfig>,
}

impl Pair {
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
            addr,
            timeout,
        })
    }

    /// Process exactly one request on a host-accepted local socket. Only call
    /// while sharing is enabled. Close the host listener and outstanding
    /// sockets on revocation. The allowance is debited before any payload I/O.
    ///
    /// # Errors
    ///
    /// Drops unpaired, malformed, late or unauthorized requests without sending
    /// archive bytes. A disconnected client does not refund the allowance.
    pub fn serve_one_blocking(
        &self,
        share: &mut LocalShare<'_>,
        stream: TcpStream,
        timeout: Duration,
    ) -> Result<u64, LanError> {
        let mut channel = Channel::new(stream, timeout)?;
        let mut tls = ServerConnection::new(self.server.clone())?;
        tls.complete_io(&mut channel)?;
        if tls.peer_certificates().and_then(|certs| certs.first()) != Some(&self.peer) {
            return Err(LanError::Denied);
        }
        let mut stream = StreamOwned::new(tls, channel);
        let request = range::header_blocking(&mut stream)?;
        let (id, block) = Block::parse(&request, share.size)?;
        let bytes = share.read_chunk_blocking(id, block.index)?;
        stream.write_all(block.response(share.size).as_bytes())?;
        stream.write_all(&bytes)?;
        stream.conn.send_close_notify();
        stream.flush()?;
        Ok(bytes.len() as u64)
    }
}

/// An opt-in direct HTTPS mirror with no DNS, redirects or proxy.
pub struct Mirror<'a> {
    pair: &'a Pair,
    addr: SocketAddr,
    timeout: Duration,
}

impl Mirror<'_> {
    fn request_blocking(&self, sha: &str, index: u64, dst: &mut [u8]) -> Result<usize, LanError> {
        let block = Block::new(sha, index, dst.len() as u64)?;
        let mut channel = Channel::connect_blocking(self.addr, self.timeout)?;
        let name = ServerName::try_from(NAME).map_err(|_| LanError::Denied)?;
        let mut tls = ClientConnection::new(self.pair.client.clone(), name)?;
        tls.complete_io(&mut channel)?;
        if tls.peer_certificates().and_then(|certs| certs.first()) != Some(&self.pair.peer) {
            return Err(LanError::Denied);
        }
        let mut stream = StreamOwned::new(tls, channel);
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
