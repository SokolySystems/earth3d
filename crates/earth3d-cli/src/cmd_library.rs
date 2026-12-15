//! Application-scoped selection and explicit maintenance of shared offline maps.

mod route;
mod traffic;

use std::io::Write;
use std::path::PathBuf;

use clap::{Arg, ArgGroup, ArgMatches, Command};
use earth3d_core::ArtifactKind;
use earth3d_publish::{
    download::release::MapScope,
    library::{Library, Progress, RefreshSource, Source},
};
use serde_json::json;

use crate::{CliError, cmd_release::output_blocking, opt_path, opt_str};

fn required(name: &'static str) -> Arg {
    Arg::new(name).long(name).required(true)
}

fn publisher() -> Arg {
    Arg::new("publisher")
        .long("publisher")
        .help("Directory or HTTPS base with <region>/release.json")
}

fn transfer_limit() -> Arg {
    Arg::new("transfer-bytes")
        .long("transfer-bytes")
        .value_parser(clap::value_parser!(u64))
        .help("Share this archive payload budget across the request. Repeat to resume. Excludes release metadata.")
}

fn consumer(name: &'static str) -> Command {
    Command::new(name)
        .arg(required("app"))
        .arg(required("region"))
}

fn desired(name: &'static str) -> Command {
    consumer(name).arg(
        Arg::new("scope")
            .long("scope")
            .default_value("vector")
            .value_parser([
                "vector",
                "compact",
                "silhouette",
                "city",
                "ground",
                "scenery",
                "detailed",
            ]),
    )
}

fn request(name: &'static str) -> Command {
    desired(name)
        .arg(publisher())
        .arg(
            Arg::new("from-app")
                .long("from-app")
                .help("Reuse a local subscription without network access"),
        )
        .group(
            ArgGroup::new("source")
                .args(["publisher", "from-app"])
                .required(true),
        )
}

fn refresh_command() -> Command {
    Command::new("refresh")
        .about("Update an app's subscriptions at their saved detail levels")
        .arg(required("app"))
        .arg(publisher())
        .arg(
            Arg::new("offline")
                .long("offline")
                .action(clap::ArgAction::SetTrue)
                .help("Discover complete signed maps from local apps without network access"),
        )
        .group(
            ArgGroup::new("refresh-source")
                .args(["publisher", "offline"])
                .required(true),
        )
        .arg(transfer_limit().conflicts_with("offline"))
}

pub(crate) fn command() -> Command {
    Command::new("library")
        .args(traffic::args())
        .about("Manage this user's shared library of signed offline maps")
        .subcommand_required(true)
        .arg(
            Arg::new("root")
                .long("root")
                .global(true)
                .help("Override the user data directory for earth3d"),
        )
        .arg(
            Arg::new("trust-dir")
                .long("trust-dir")
                .global(true)
                .help("Trusted region keys (defaults to keys under the library root)"),
        )
        .subcommand(route::command())
        .subcommand(
            desired("want")
                .about("Remember a region and target tier without contacting a publisher"),
        )
        .subcommand(
            Command::new("interests")
                .arg(required("app"))
                .about("Show desired tiers and active selections, including paused installs"),
        )
        .subcommand(request("plan").about("Estimate incremental archive bytes without installing"))
        .subcommand(
            request("subscribe")
                .about("Install or change a region and detail level")
                .arg(transfer_limit().conflicts_with("from-app")),
        )
        .subcommand(refresh_command())
        .subcommand(
            Command::new("list")
                .arg(required("app"))
                .about("List this app's selections"),
        )
        .subcommand(consumer("open").about("Verify an offline map and show its metadata"))
        .subcommand(
            consumer("read")
                .about("Write a verified offline archive range to stdout")
                .arg(
                    Arg::new("format")
                        .long("format")
                        .value_parser(["mvt", "mlt", "terrain", "imagery"]),
                )
                .arg(
                    Arg::new("path")
                        .long("path")
                        .help("Exact virtual archive path from open"),
                )
                .group(
                    ArgGroup::new("archive")
                        .args(["format", "path"])
                        .required(true),
                )
                .arg(required("offset").value_parser(clap::value_parser!(u64)))
                .arg(required("length").value_parser(clap::value_parser!(u64))),
        )
        .subcommand(consumer("remove").about("Remove one app's selection without deleting objects"))
        .subcommand(
            Command::new("status")
                .about("Report unique stored and reclaimable bytes")
                .arg(
                    Arg::new("app")
                        .long("app")
                        .help("Include shared and exclusive usage by saved region"),
                ),
        )
        .subcommand(
            Command::new("quota")
                .arg(required("bytes").value_parser(clap::value_parser!(u64)))
                .about("Persist an archive byte budget for all apps"),
        )
        .subcommand(
            Command::new("purge").about("Delete unreferenced archives and paused downloads"),
        )
}

fn default_root() -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?
    };
    base.is_absolute().then(|| base.join("earth3d"))
}

fn arg<'a>(m: &'a ArgMatches, name: &str) -> Result<&'a str, CliError> {
    opt_str(m, name).ok_or_else(|| CliError::Arg(format!("missing --{name}")))
}

fn number(m: &ArgMatches, name: &str) -> Result<u64, CliError> {
    m.get_one::<u64>(name)
        .copied()
        .ok_or_else(|| CliError::Arg(format!("missing --{name}")))
}

fn select_blocking(lib: &Library, args: &ArgMatches, plan_only: bool) -> Result<(), CliError> {
    let app = arg(args, "app")?;
    let region = arg(args, "region")?;
    let scope = crate::cmd_release::scope(args)?;
    let source = if let Some(base) = opt_str(args, "publisher") {
        Source::Publisher(base)
    } else {
        Source::Installed(arg(args, "from-app")?)
    };
    if !plan_only && let Some(&limit) = args.get_one::<u64>("transfer-bytes") {
        let progress = lib.sync_limited_blocking(app, region, scope, source, limit)?;
        return progress_blocking(region, scope, &progress);
    }
    let plan = if plan_only {
        lib.plan_blocking(app, region, scope, source)?
    } else {
        lib.sync_blocking(app, region, scope, source)?
    };
    output_blocking(&json!({"region":region, "scope":scope, "fits":plan.fits(), "plan":plan}))
}

fn progress_blocking(region: &str, scope: MapScope, progress: &Progress) -> Result<(), CliError> {
    output_blocking(&json!({
        "region":region, "scope":scope, "complete":progress.next_bytes.is_none(),
        "transferred_bytes":progress.transferred_bytes, "next_bytes":progress.next_bytes,
        "plan":progress.plan
    }))
}

fn refresh_blocking(lib: &Library, a: &ArgMatches) -> Result<(), CliError> {
    let app = arg(a, "app")?;
    let source = if a.get_flag("offline") {
        RefreshSource::Shared
    } else {
        RefreshSource::Publisher(arg(a, "publisher")?)
    };
    let mut remaining = a
        .get_one::<u64>("transfer-bytes")
        .copied()
        .unwrap_or(u64::MAX);
    for target in lib.interests_blocking(app)? {
        let region = &target.region;
        let Some(result) = lib.refresh_blocking(app, region, source, remaining)? else {
            continue;
        };
        if let Some(progress) = result.progress {
            remaining -= progress.transferred_bytes;
            progress_blocking(region, result.scope, &progress)?;
        } else {
            output_blocking(
                &json!({"region":region,"scope":result.scope,"complete":false,"local_match":false,"transferred_bytes":0}),
            )?;
        }
    }
    Ok(())
}

fn read_blocking(lib: &Library, args: &ArgMatches) -> Result<(), CliError> {
    let map = lib.open_blocking(arg(args, "app")?, arg(args, "region")?)?;
    let kind = if let Some(path) = opt_str(args, "path") {
        map.archive_for_path(path)
            .ok_or_else(|| CliError::Arg("archive is outside this map".into()))?
    } else {
        match arg(args, "format")? {
            "mlt" => ArtifactKind::MeshPmtiles,
            "terrain" => ArtifactKind::TerrainPmtiles,
            "imagery" => ArtifactKind::ImageryPmtiles,
            _ => ArtifactKind::Pmtiles,
        }
    };
    let offset = number(args, "offset")?;
    let length = number(args, "length")?;
    let art = map
        .verified()
        .manifest()
        .artifacts
        .iter()
        .find(|a| a.kind == kind)
        .ok_or_else(|| CliError::Arg("unselected archive".into()))?;
    let end = offset
        .checked_add(length)
        .filter(|end| *end <= art.size_bytes)
        .ok_or_else(|| CliError::Arg("requested range exceeds the archive".into()))?;
    let mut output = std::io::stdout().lock();
    let mut buffer = [0; 65536];
    for position in (offset..end).step_by(buffer.len()) {
        let count = (end - position).min(buffer.len() as u64) as usize;
        let slice = buffer
            .get_mut(..count)
            .ok_or_else(|| CliError::Arg("invalid buffer range".into()))?;
        map.read_range_blocking(kind, position, slice)?;
        output.write_all(slice).map_err(|source| CliError::Io {
            path: "stdout".into(),
            source,
        })?;
    }
    Ok(())
}

pub(crate) fn run_blocking(m: &ArgMatches) -> Result<(), CliError> {
    let root = opt_path(m, "root")
        .or_else(default_root)
        .ok_or_else(|| CliError::Arg("cannot locate user data directory, supply --root".into()))?;
    let keys = opt_path(m, "trust-dir").unwrap_or_else(|| root.join("keys"));
    let lib = Library::new(&root, &keys);
    let result = dispatch_blocking(m, &lib);
    if m.get_flag("traffic") {
        let report = traffic::report_blocking(m, lib.delivery_traffic());
        return result.and(report);
    }
    result
}

fn dispatch_blocking(m: &ArgMatches, lib: &Library) -> Result<(), CliError> {
    match m.subcommand() {
        Some(("route", a)) => route::run_blocking(lib, a),
        Some((op @ ("plan" | "subscribe"), a)) => select_blocking(lib, a, op == "plan"),
        Some(("refresh", a)) => refresh_blocking(lib, a),
        Some(("want", a)) => {
            let (app, region) = (arg(a, "app")?, arg(a, "region")?);
            let scope = crate::cmd_release::scope(a)?;
            lib.set_interest_blocking(app, region, scope)?;
            output_blocking(&json!({"app":app,"region":region,"scope":scope}))
        }
        Some(("interests", a)) => output_blocking(&json!(lib.interests_blocking(arg(a, "app")?)?)),
        Some(("list", a)) => output_blocking(&json!(lib.subscriptions_blocking(arg(a, "app")?)?)),
        Some(("open", a)) => {
            let map = lib.open_blocking(arg(a, "app")?, arg(a, "region")?)?;
            let info = map.verified();
            output_blocking(
                &json!({"release_id": info.id(), "revision":info.revision(), "manifest":info.manifest(), "landmarks":map.landmark_ids().collect::<Vec<_>>(), "documents":map.documents()?}),
            )
        }
        Some(("read", a)) => read_blocking(lib, a),
        Some(("remove", a)) => {
            let removed = lib.remove_blocking(arg(a, "app")?, arg(a, "region")?)?;
            output_blocking(&json!({"removed":removed}))
        }
        Some(("status", a)) => match opt_str(a, "app") {
            Some(app) => output_blocking(&json!(lib.app_storage_blocking(app)?)),
            None => output_blocking(&json!(lib.storage_blocking()?)),
        },
        Some(("quota", a)) => {
            lib.set_quota_blocking(number(a, "bytes")?)?;
            output_blocking(&json!(lib.storage_blocking()?))
        }
        Some(("purge", _)) => output_blocking(&json!({"unlinked_bytes":lib.purge_blocking()?})),
        _ => Err(CliError::Arg("unknown library command".into())),
    }
}
