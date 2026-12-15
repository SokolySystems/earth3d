use super::*;
use earth3d_publish::library::lan::{Enrollment, LinkEvent, Station};
use std::{
    fs,
    io::{BufRead, Read},
    net::SocketAddr,
    time::{Duration, Instant},
};

pub(super) struct Registry {
    dir: PathBuf,
}

fn state(path: &Path, source: io::Error) -> Error {
    Error::State {
        path: path.to_owned(),
        source,
    }
}

fn prompt_blocking(event: LinkEvent) -> Result<()> {
    match event {
        LinkEvent::Listening(addr) => output_blocking(json!({"listening":addr})),
        LinkEvent::Compare(code) => {
            let start = Instant::now();
            output_blocking(
                json!({"compare":code.fingerprint(),"prompt":"Check every group on both devices. Type TRUST to remember this device for future sessions. Any other response declines."}),
            )?;
            let mut line = String::new();
            io::stdin()
                .lock()
                .take(32)
                .read_line(&mut line)
                .map_err(Error::Console)?;
            if matches!(line.as_str(), "TRUST\n" | "TRUST\r\n")
                && start.elapsed() < Duration::from_secs(90)
            {
                code.approve();
            }
            Ok(())
        }
        _ => Err(Error::Invalid("unexpected enrollment event")),
    }
}

impl Registry {
    pub(super) fn open_blocking(dir: &Path, create: bool) -> Result<Self> {
        if create {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder
                .recursive(true)
                .create(dir)
                .map_err(|e| state(dir, e))?;
        }
        let meta = fs::symlink_metadata(dir).map_err(|e| state(dir, e))?;
        if !meta.is_dir() {
            return Err(Error::Invalid("state must be a private directory"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(Error::Invalid(
                    "mirror state must be accessible only to the owner (0700)",
                ));
            }
        }
        Ok(Self {
            dir: dir.to_owned(),
        })
    }

    fn path(&self, name: &str) -> Result<PathBuf> {
        if !(1..=48).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Error::Invalid(
                "peer names require 1-48 letters, digits, underscores or hyphens",
            ));
        }
        Ok(self.dir.join(format!("peer-{name}.der")))
    }

    pub(super) fn peer_blocking(&self, name: &str) -> Result<Vec<u8>> {
        let path = self.path(name)?;
        if !fs::symlink_metadata(&path)
            .map_err(|e| state(&path, e))?
            .is_file()
        {
            return Err(Error::Invalid("peer certificate must be a regular file"));
        }
        let mut bytes = Vec::new();
        fs::File::open(&path)
            .and_then(|f| f.take(4097).read_to_end(&mut bytes))
            .map_err(|e| state(&path, e))?;
        if !(1..=4096).contains(&bytes.len()) {
            return Err(Error::Invalid("invalid peer certificate"));
        }
        Ok(bytes)
    }

    pub(super) fn station_blocking(&self, provider: &Provider) -> Result<Station> {
        Ok(Station::open_blocking(
            &self.dir.join("identity"),
            provider,
        )?)
    }

    pub(super) fn forget_blocking(&self, name: &str) -> Result<()> {
        let path = self.path(name)?;
        fs::remove_file(&path).map_err(|e| state(&path, e))?;
        output_blocking(json!({"forgotten":name}))
    }

    pub(super) fn pair_blocking(&self, args: &ArgMatches) -> Result<()> {
        let peer = text(args, "peer")?;
        let dest = self.path(peer)?;
        if dest.try_exists().map_err(|e| state(&dest, e))? {
            return Err(Error::Invalid(
                "peer already enrolled. Forget it before replacing trust",
            ));
        }
        let role = match args.get_one::<SocketAddr>("listen") {
            Some(addr) => Enrollment::Listen(*addr),
            None => Enrollment::Connect(*arg(args, "connect")?),
        };
        let provider = provider();
        let identity = self.dir.join("identity");
        let station = if identity.try_exists().map_err(|e| state(&identity, e))? {
            self.station_blocking(&provider)?
        } else {
            Station::create_blocking(&identity)?
        };
        let (device, stop) = Device::new(provider);
        let mut prompt = Ok(());
        let result = device.enroll_blocking(&station, role, |event| {
            prompt = prompt_blocking(event);
            if prompt.is_err() {
                stop.stop();
            }
        });
        prompt?;
        let mut file =
            tempfile::NamedTempFile::new_in(&self.dir).map_err(|e| state(&self.dir, e))?;
        file.write_all(&result?)
            .and_then(|_| file.as_file().sync_all())
            .map_err(|e| state(&dest, e))?;
        file.persist_noclobber(&dest)
            .map_err(|e| state(&dest, e.error))?;
        output_blocking(json!({"enrolled":peer}))
    }
}
