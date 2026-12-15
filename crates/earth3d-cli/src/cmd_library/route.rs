//! Route input remains local. Accept a GeoJSON LineString or a Feature
//! containing one, ignoring labels, timestamps and all other properties.
use std::fs::File;

use super::{CliError, arg, output_blocking, publisher, required, transfer_limit};
use crate::{opt_path, opt_str, req_path};
use clap::{Arg, ArgAction, ArgMatches, Command};
use earth3d_publish::{
    download::release::MapScope,
    library::{
        Library,
        route::{Options, Source, Waypoint},
    },
};
use serde::Deserialize;

pub(super) fn command() -> Command {
    let metres = |key: &'static str, help: &'static str| {
        Arg::new(key)
            .long(key)
            .help(help)
            .value_parser(clap::value_parser!(f64))
    };
    let scope = |key: &'static str, default: &'static str| {
        Arg::new(key)
            .long(key)
            .default_value(default)
            .value_parser([
                "vector",
                "compact",
                "scenery",
                "silhouette",
                "city",
                "detailed",
            ])
    };
    Command::new("route")
        .about("Audit offline, plan or install route resources. Includes intersecting standalone ground packs.")
        .arg(required("app"))
        .arg(required("geojson").help("Local LineString or Feature with [lon,lat,optional ellipsoid metres]"))
        .arg(Arg::new("index").long("index").help("Local directory of <region>/release.json files for planning or installation"))
        .arg(Arg::new("install").long("install").action(ArgAction::SetTrue).requires("index")
            .help("Subscribe to matching regions, even if the report has gaps. Uses the index directory unless --publisher is set."))
        .arg(Arg::new("fit-quota").long("fit-quota").action(ArgAction::SetTrue).requires("index")
            .help("Reserve current subscriptions, standalone ground and city vectors first, then add detail within the library quota"))
        .arg(publisher().requires("install"))
        .arg(transfer_limit().requires("install"))
        .arg(metres("corridor-m","Distance either side of the route (default 20000)"))
        .arg(metres("departure-m","Departure detail radius (default 30000)"))
        .arg(metres("arrival-m","Arrival detail radius (default 50000)"))
        .arg(metres("low-altitude-m","Ellipsoid height for low flight detail (default 1500)"))
        .arg(scope("cruise","vector"))
        .arg(scope("approach","detailed"))
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Line {
    LineString { coordinates: Vec<Vec<f64>> },
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Input {
    Feature { geometry: Line },
    LineString { coordinates: Vec<Vec<f64>> },
}

fn waypoints_blocking(args: &ArgMatches) -> Result<Vec<Waypoint>, CliError> {
    let path = req_path(args, "geojson")?;
    let file = File::open(&path).map_err(|source| CliError::Io { path, source })?;
    let route: Input = serde_json::from_reader(std::io::BufReader::new(file))
        .map_err(|_| CliError::Arg("expected a GeoJSON LineString or LineString Feature".into()))?;
    let coordinates = match route {
        Input::Feature {
            geometry: Line::LineString { coordinates },
        }
        | Input::LineString { coordinates } => coordinates,
    };
    coordinates
        .iter()
        .map(|position| {
            let [lon, lat, altitude @ ..] = position.as_slice() else {
                return Err(CliError::Arg("missing longitude or latitude".into()));
            };
            if altitude.len() > 1 {
                return Err(CliError::Arg("too many position ordinates".into()));
            }
            Ok(Waypoint {
                lon_deg: *lon,
                lat_deg: *lat,
                altitude_m: altitude.first().copied(),
            })
        })
        .collect()
}

fn options(args: &ArgMatches) -> Result<Options, CliError> {
    let scope = |key: &str| -> Result<MapScope, CliError> {
        serde_json::from_value(serde_json::Value::String(arg(args, key)?.to_owned()))
            .map_err(|_| CliError::Arg(format!("invalid --{key} scope")))
    };
    let defaults = Options::default();
    let m = |key: &str, fallback: f64| args.get_one::<f64>(key).copied().unwrap_or(fallback);
    Ok(Options {
        corridor_m: m("corridor-m", defaults.corridor_m),
        departure_m: m("departure-m", defaults.departure_m),
        arrival_m: m("arrival-m", defaults.arrival_m),
        low_altitude_m: m("low-altitude-m", defaults.low_altitude_m),
        fit_quota: args.get_flag("fit-quota"),
        cruise: scope("cruise")?,
        approach: scope("approach")?,
    })
}

pub(super) fn run_blocking(lib: &Library, args: &ArgMatches) -> Result<(), CliError> {
    let fixes = waypoints_blocking(args)?;
    let index = opt_path(args, "index");
    let source = match index.as_deref() {
        None => Source::Installed,
        Some(index) if args.get_flag("install") => Source::Download {
            index,
            publisher: opt_str(args, "publisher")
                .or_else(|| index.to_str())
                .ok_or_else(|| CliError::Arg("expected UTF-8 publisher".into()))?,
            transfer_bytes: args
                .get_one::<u64>("transfer-bytes")
                .copied()
                .unwrap_or(u64::MAX),
        },
        Some(index) => Source::Plan(index),
    };
    let report = lib.route_blocking(arg(args, "app")?, &fixes, options(args)?, source)?;
    output_blocking(&serde_json::json!(report))
}
