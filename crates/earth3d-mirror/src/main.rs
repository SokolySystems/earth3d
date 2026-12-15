//! Operator commands for a separately installed, foreground earth3d LAN mirror.

mod commands;
mod service;
#[cfg(test)]
mod tests;
mod trust;

use clap::ArgMatches;
use earth3d_publish::library::lan::DeviceRegistry as Registry;
use earth3d_publish::{
    PublishError,
    library::{
        Library,
        lan::{Device, LanError},
    },
};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
};

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("failed to communicate with local operator")]
    Console(#[source] io::Error),
    #[error(transparent)]
    Transport(#[from] LanError),
    #[error(transparent)]
    Map(#[from] PublishError),
}

type Result<T> = std::result::Result<T, Error>;
type Provider = Arc<rustls::crypto::CryptoProvider>;

fn provider() -> Provider {
    #[allow(
        deprecated,
        reason = "use the LAN build's ring backend without installing process-wide TLS defaults"
    )]
    let ring = rustls::crypto::ring::default_provider();
    Arc::new(ring)
}

fn output_blocking(value: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{value}")
        .and_then(|_| out.flush())
        .map_err(Error::Console)
}

fn arg<'a, T: Clone + Send + Sync + 'static>(m: &'a ArgMatches, name: &str) -> Result<&'a T> {
    m.get_one::<T>(name)
        .ok_or(Error::Invalid("missing required option"))
}

fn text<'a>(m: &'a ArgMatches, name: &str) -> Result<&'a str> {
    arg::<String>(m, name).map(String::as_str)
}

fn library(args: &ArgMatches) -> Result<Library> {
    let root = arg::<PathBuf>(args, "root")?;
    let keys = args
        .get_one::<PathBuf>("trust-dir")
        .cloned()
        .unwrap_or_else(|| root.join("keys"));
    Ok(Library::new(root, &keys))
}

fn main() -> Result<ExitCode> {
    let cli = match commands::build().try_get_matches() {
        Ok(m) => m,
        Err(e) => {
            e.print().map_err(Error::Console)?;
            return Ok(if e.use_stderr() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            });
        }
    };
    let (op, args) = cli.subcommand().ok_or(Error::Invalid("missing command"))?;
    if op == "layers" {
        service::layers_blocking(args)?;
        return Ok(ExitCode::SUCCESS);
    }
    if !matches!(op, "forget" | "direct")
        && (cli.get_flag("offline") || std::env::var_os("SIMULATE_OFFLINE_SCENERY").is_some())
    {
        return Err(Error::Invalid(
            "offline mode disables enrollment, serving and refresh",
        ));
    }
    let state = cli
        .get_one::<PathBuf>("state")
        .cloned()
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".earth3d-mirror")))
        .ok_or(Error::Invalid("specify --state for this account"))?;
    let registry = Registry::open_blocking(&state, op == "pair")?;
    match op {
        "pair" => trust::pair_blocking(&registry, args)?,
        "forget" => {
            let peer = text(args, "peer")?;
            registry.forget_blocking(peer)?;
            output_blocking(json!({"forgotten":peer}))?;
        }
        "prefer" | "direct" => trust::select_blocking(&registry, args, op == "prefer")?,
        "serve" => service::serve_blocking(args, &registry)?,
        "refresh" => service::refresh_blocking(args, &registry)?,
        _ => return Err(Error::Invalid("unknown command")),
    }
    Ok(ExitCode::SUCCESS)
}
