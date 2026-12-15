//! Persistent identities are exclusive to separately enrolled mirror endpoints.
//! Nothing in the game's one-off invitation path writes credentials to disk.

use super::*;
use std::{fs, path::Path};

/// A private appliance identity. Only the public certificate crosses the paired channel.
pub struct Station {
    leaf: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
}

impl Station {
    pub(super) fn from_identity(identity: &Identity) -> Self {
        Self {
            leaf: identity.0.cert.der().clone(),
            key: PrivatePkcs8KeyDer::from(identity.0.signing_key.serialize_der()),
        }
    }

    /// Generate a new identity in a private directory controlled by this user.
    /// A file that already exists is never replaced.
    ///
    /// # Errors
    ///
    /// Fails on key generation, an inaccessible parent, or any existing entry.
    pub fn create_blocking(path: &Path) -> Result<Self, LanError> {
        let station = Self::from_identity(&Identity::generate()?);
        let dir = path.parent().ok_or(LanError::Denied)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        let n = u16::try_from(station.leaf.len()).map_err(|_| LanError::Denied)?;
        file.write_all(&n.to_be_bytes())?;
        file.write_all(&station.leaf)?;
        file.write_all(station.key.secret_pkcs8_der())?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path).map_err(|e| e.error)?;
        Ok(station)
    }

    /// Open an enrolled endpoint. On Unix the identity file must be owner-only.
    ///
    /// # Errors
    ///
    /// Rejects links, non-files, invalid bounds, or a mismatched key.
    pub fn open_blocking(
        path: &Path,
        provider: &rustls::crypto::CryptoProvider,
    ) -> Result<Self, LanError> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() || meta.len() > 8192 {
            return Err(LanError::Denied);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(LanError::Denied);
            }
        }
        let mut file = fs::File::open(path)?.take(8193);
        let mut size = [0; 2];
        file.read_exact(&mut size)?;
        let n = usize::from(u16::from_be_bytes(size));
        if !(1..=4096).contains(&n) {
            return Err(LanError::Denied);
        }
        let mut leaf = vec![0; n];
        file.read_exact(&mut leaf)?;
        let mut key = Vec::new();
        file.read_to_end(&mut key)?;
        let station = Self {
            leaf: leaf.into(),
            key: key.into(),
        };
        rustls::sign::CertifiedKey::from_der(
            vec![station.leaf.clone()],
            station.key.clone_key().into(),
            provider,
        )?
        .keys_match()?;
        Ok(station)
    }

    fn trust(&self, peers: &[CertificateDer<'static>]) -> Result<RootCertStore, LanError> {
        if !(1..=32).contains(&peers.len()) {
            return Err(LanError::Denied);
        }
        let mut roots = RootCertStore::empty();
        for (i, cert) in peers.iter().enumerate() {
            if cert == &self.leaf || cert.len() > 4096 || peers.iter().take(i).any(|p| p == cert) {
                return Err(LanError::Denied);
            }
            roots.add(cert.clone())?;
        }
        Ok(roots)
    }

    pub(super) fn server(
        &self,
        pins: Vec<CertificateDer<'static>>,
        provider: Arc<rustls::crypto::CryptoProvider>,
    ) -> Result<Server, LanError> {
        let roots = self.trust(&pins)?;
        let verifier =
            WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                .build()?;
        let config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(verifier)
            .with_single_cert(vec![self.leaf.clone()], self.key.clone_key().into())?;
        Ok(Server {
            pins,
            config: Arc::new(config),
        })
    }

    /// Prepare a client for a previously enrolled NAS. Never accept arbitrary
    /// network metadata as a peer certificate.
    ///
    /// # Errors
    ///
    /// Rejects invalid identities, self-pairing or invalid TLS configuration.
    pub fn pair(
        &self,
        confirmed_peer: &[u8],
        provider: Arc<rustls::crypto::CryptoProvider>,
    ) -> Result<Pair, LanError> {
        let peer = CertificateDer::from(confirmed_peer.to_vec());
        let roots = self.trust(std::slice::from_ref(&peer))?;
        let server = self.server(vec![peer.clone()], provider.clone())?;
        let client = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots)
            .with_client_auth_cert(vec![self.leaf.clone()], self.key.clone_key().into())?;
        Ok(Pair {
            peer,
            client: Arc::new(client),
            server,
        })
    }

    pub(super) fn exchange_blocking(
        &self,
        mut channel: impl Read + Write,
    ) -> Result<Vec<u8>, LanError> {
        let len = u16::try_from(self.leaf.len()).map_err(|_| LanError::Denied)?;
        channel.write_all(&len.to_be_bytes())?;
        channel.write_all(&self.leaf)?;
        channel.flush()?;
        let mut size = [0; 2];
        channel.read_exact(&mut size)?;
        let n = usize::from(u16::from_be_bytes(size));
        if !(1..=4096).contains(&n) {
            return Err(LanError::Denied);
        }
        let mut peer = vec![0; n];
        channel.read_exact(&mut peer)?;
        self.trust(&[CertificateDer::from(peer.clone())])?;
        channel.write_all(b"OK")?;
        channel.flush()?;
        channel.read_exact(&mut size)?;
        if &size != b"OK" {
            return Err(LanError::Denied);
        }
        Ok(peer)
    }
}
