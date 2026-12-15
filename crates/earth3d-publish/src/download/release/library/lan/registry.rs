//! Private per-device enrollment storage. The shared map library contains
//! neither network destinations nor peer keys.

use super::{Device, Enrollment, LanError, LinkEvent, LocalMirror, Pair, Station, channel};
use crate::download::release::digest;
use rustls::crypto::CryptoProvider;
use std::{
    fs,
    io::{self, Read, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

/// A private station directory shared by the mirror operator and local games.
#[derive(Clone)]
pub struct DeviceRegistry {
    dir: PathBuf,
}

fn read_blocking(path: &Path, limit: u64) -> Result<Vec<u8>, LanError> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || !(1..=limit).contains(&meta.len()) {
        return Err(LanError::Denied);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() {
        return Err(LanError::Denied);
    }
    Ok(bytes)
}

impl DeviceRegistry {
    /// Open a private directory. Pass true only when enrolling a new station.
    ///
    /// # Errors
    ///
    /// Rejects symlinks, non-directories and Unix permissions allowing other users.
    pub fn open_blocking(dir: &Path, create: bool) -> Result<Self, LanError> {
        if create {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.recursive(true).create(dir)?;
        }
        let meta = fs::symlink_metadata(dir)?;
        if !meta.is_dir() {
            return Err(LanError::Denied);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(LanError::Denied);
            }
        }
        Ok(Self {
            dir: dir.to_owned(),
        })
    }

    fn peer_path(&self, name: &str) -> Result<PathBuf, LanError> {
        if !(1..=48).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(LanError::Denied);
        }
        Ok(self.dir.join(format!("peer-{name}.der")))
    }

    /// Read an enrolled public key without opening a socket.
    ///
    /// # Errors
    ///
    /// Rejects invalid peer names, missing or malformed files and unsafe paths.
    pub fn peer_blocking(&self, name: &str) -> Result<Vec<u8>, LanError> {
        read_blocking(&self.peer_path(name)?, 4096)
    }

    /// Read this device's private identity for local mutual authentication.
    ///
    /// # Errors
    ///
    /// Fails if the key is unavailable, invalid or insufficiently protected.
    pub fn station_blocking(&self, provider: &CryptoProvider) -> Result<Station, LanError> {
        Station::open_blocking(&self.dir.join("identity"), provider)
    }

    /// Store a peer only after both owners confirm durable enrollment.
    /// Return false from the prompt to abort. Enrollment alone never enables automatic requests.
    ///
    /// # Errors
    ///
    /// Rejects existing nicknames, unsuccessful enrollment and storage failures.
    pub fn enroll_blocking(
        &self,
        name: &str,
        provider: Arc<CryptoProvider>,
        role: Enrollment,
        mut emit: impl FnMut(LinkEvent) -> bool,
    ) -> Result<(), LanError> {
        let dest = self.peer_path(name)?;
        if dest.try_exists()? {
            return Err(LanError::Denied);
        }
        let identity = self.dir.join("identity");
        let station = if identity.try_exists()? {
            self.station_blocking(&provider)?
        } else {
            Station::create_blocking(&identity)?
        };
        let (device, stop) = Device::new(provider);
        let peer = device.enroll_blocking(&station, role, |event| {
            if !emit(event) {
                stop.stop();
            }
        })?;
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        file.write_all(&peer)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(dest).map_err(|e| e.error)?;
        Ok(())
    }

    /// Forget a peer and invalidate any app choices referencing that nickname.
    ///
    /// # Errors
    ///
    /// Fails if the name is invalid or the registry cannot be updated.
    pub fn forget_blocking(&self, name: &str) -> Result<(), LanError> {
        fs::remove_file(self.peer_path(name)?)?;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let file = entry.file_name();
            let Some(file) = file.to_str() else { continue };
            if file.starts_with("preferred-")
                && file.ends_with(".json")
                && let Ok(choice) = Choice::read_blocking(&entry.path())
                && choice.peer.eq_ignore_ascii_case(name)
                && self
                    .choice_path(&choice.app)
                    .is_ok_and(|p| p == entry.path())
            {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    fn choice_path(&self, app: &str) -> Result<PathBuf, LanError> {
        super::super::identifier(app)?;
        Ok(self.dir.join(format!("preferred-{app}.json")))
    }

    /// Approve one enrolled device to receive eligible archive digests for
    /// this game's automatic downloads. Does not initiate any connection.
    ///
    /// # Errors
    ///
    /// Rejects unknown peers, invalid app IDs, public destinations and unsafe files.
    pub fn prefer_blocking(
        &self,
        app: &str,
        peer: &str,
        address: SocketAddr,
    ) -> Result<(), LanError> {
        let path = self.choice_path(app)?;
        channel::validate(address, Duration::from_secs(1))?;
        let cert = self.peer_blocking(peer)?;
        let choice = Choice {
            app: app.into(),
            peer: peer.into(),
            address,
            pin: digest(&cert),
        };
        let bytes = serde_json::to_vec(&choice).map_err(|_| LanError::Denied)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    /// Stop automatic LAN requests for one app without revoking the peer.
    ///
    /// # Errors
    ///
    /// Rejects invalid app IDs or an unwritable registry.
    pub fn clear_preference_blocking(&self, app: &str) -> Result<(), LanError> {
        match fs::remove_file(self.choice_path(app)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    fn choice_blocking(&self, app: &str) -> Result<(Choice, Vec<u8>), LanError> {
        let choice = Choice::read_blocking(&self.choice_path(app)?)?;
        let cert = self.peer_blocking(&choice.peer)?;
        if choice.app != app || choice.pin != digest(&cert) {
            return Err(LanError::Denied);
        }
        Ok((choice, cert))
    }

    /// Prepare the selected client. No network traffic occurs until the signed
    /// release permits a missing block. Unavailable choices allow publisher fallback.
    ///
    /// # Errors
    ///
    /// Fails on absent preferences, changed keys, invalid addresses or storage errors.
    pub fn preferred_blocking(
        &self,
        app: &str,
        provider: Arc<CryptoProvider>,
        timeout: Duration,
    ) -> Result<PreferredMirror, LanError> {
        let (choice, cert) = self.choice_blocking(app)?;
        channel::validate(choice.address, timeout)?;
        let pair = self.station_blocking(&provider)?.pair(&cert, provider)?;
        Ok(PreferredMirror {
            registry: self.clone(),
            choice,
            pair,
            timeout,
            revoked: false,
        })
    }
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Choice {
    app: String,
    peer: String,
    address: SocketAddr,
    pin: String,
}

impl Choice {
    fn read_blocking(path: &Path) -> Result<Self, LanError> {
        serde_json::from_slice(&read_blocking(path, 1024)?).map_err(|_| LanError::Denied)
    }
}

/// A pinned receiver for one update pass. Withdrawing local consent during a
/// transfer cancels that pass, including fallback, at the next block boundary.
pub struct PreferredMirror {
    registry: DeviceRegistry,
    choice: Choice,
    pair: Pair,
    timeout: Duration,
    revoked: bool,
}

impl PreferredMirror {
    fn live_blocking(&self) -> bool {
        DeviceRegistry::open_blocking(&self.registry.dir, false)
            .and_then(|registry| registry.choice_blocking(&self.choice.app))
            .is_ok_and(|(choice, _)| choice == self.choice)
    }
}

impl LocalMirror for PreferredMirror {
    fn permits_app(&self, app: &str) -> bool {
        self.choice.app == app
    }

    fn cancelled(&self) -> bool {
        self.revoked
    }

    fn read_blocking(&mut self, sha: &str, index: u64, dst: &mut [u8]) -> usize {
        if self.revoked || !self.live_blocking() {
            self.revoked = true;
            return 0;
        }
        let amount = self
            .pair
            .mirror(self.choice.address, self.timeout)
            .map_or(0, |mut m| m.read_blocking(sha, index, dst));
        self.revoked = !self.live_blocking();
        amount
    }
}
