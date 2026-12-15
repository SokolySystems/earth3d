//! `earth3d` CLI binary entry point.

mod cmd_build;
mod cmd_catalog;
mod cmd_city_models;
mod cmd_cost;
mod cmd_ingest;
mod cmd_inspect;
mod cmd_landmark;
mod cmd_library;
mod cmd_publish;
mod cmd_regions;
mod cmd_rehost;
mod cmd_release;
mod cmd_serve;
mod error;
mod viewer;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Arg, ArgAction, ArgMatches, Command};
use earth3d_core::{GLOBAL_COVERAGE_CATALOG, REGION_PRESETS};

use crate::error::CliError;

fn build_cli() -> Command {
    Command::new("earth3d")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Copyleft Rust-first open 3D building pipeline -> PMTiles + OGC 3D Tiles 1.1")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(Command::new("regions").about("List built-in test regions and bounding boxes"))
        .subcommand(
            Command::new("coverage")
                .about("Show global open 3D data readiness catalog (L0..L4)")
                .arg(
                    Arg::new("format")
                        .long("format")
                        .default_value("table")
                        .value_parser(["table", "json"]),
                ),
        )
        .subcommand(cmd_ingest_def())
        .subcommand(cmd_build_pmtiles_def())
        .subcommand(cmd_build_3dtiles_def())
        .subcommand(cmd_build_ml_def())
        .subcommand(cmd_build_region_def())
        .subcommand(cmd_build::ground::command())
        .subcommand(cmd_build::ground::earth::command())
        .subcommand(cmd_inspect_def())
        .subcommand(cmd_rehost::cmd_rehost_def())
        .subcommand(cmd_publish::cmd_publish_def())
        .subcommand(cmd_cost::cmd_estimate_cost_def())
        .subcommand(cmd_serve_def())
        .subcommand(cmd_catalog::cmd_export_catalog_def())
        .subcommand(cmd_catalog::cmd_publish_catalog_def())
        .subcommand(cmd_regions::cmd_regions_plan_def())
        .subcommand(cmd_city_models::cmd_city_models_check_def())
        .subcommand(cmd_city_models::cmd_scene_layer_estimate_def())
        .subcommand(cmd_download_pack_def())
        .subcommands(cmd_release::commands())
        .subcommand(cmd_landmark::command())
        .subcommand(cmd_landmark::register())
        .subcommand(cmd_library::command())
}

fn cmd_ingest_def() -> Command {
    Command::new("ingest")
        .about("Ingest open geospatial sources into intermediate JSONL")
        .arg(Arg::new("region").long("region").value_name("PRESET"))
        .arg(
            Arg::new("bbox")
                .long("bbox")
                .value_name("W,S,E,N")
                .allow_hyphen_values(true),
        )
        .arg(
            Arg::new("sources")
                .long("sources")
                .default_value("overture,nyc-opendata,dem,imagery"),
        )
        .arg(
            Arg::new("cityjson")
                .long("cityjson")
                .action(ArgAction::Append),
        )
        .arg(
            Arg::new("citygml")
                .long("citygml")
                .action(ArgAction::Append),
        )
        .arg(Arg::new("osmpbf").long("osmpbf").action(ArgAction::Append))
        .arg(
            Arg::new("cache-dir")
                .long("cache-dir")
                .default_value("cache"),
        )
        .arg(Arg::new("out").long("out").required(true))
}

fn cmd_build_pmtiles_def() -> Command {
    Command::new("build-pmtiles")
        .about("Compile PMTiles v3 vector archive from an ingested dataset")
        .arg(Arg::new("in").long("in").required(true))
        .arg(Arg::new("out").long("out").required(true))
        .arg(Arg::new("min-zoom").long("min-zoom").default_value("10"))
        .arg(Arg::new("max-zoom").long("max-zoom").default_value("15"))
}

fn cmd_build_3dtiles_def() -> Command {
    Command::new("build-3dtiles")
        .about("Compile OGC 3D Tiles 1.1 (.glb + tileset.json + .3tz)")
        .arg(Arg::new("in").long("in").required(true))
        .arg(Arg::new("out").long("out").required(true))
        .arg(Arg::new("tileset-dir").long("tileset-dir"))
        .arg(
            Arg::new("max-per-tile")
                .long("max-per-tile")
                .default_value("600"),
        )
}

fn cmd_build_ml_def() -> Command {
    Command::new("build-ml")
        .about("Export structured ML / distillation ground truth JSONL")
        .arg(Arg::new("in").long("in").required(true))
        .arg(Arg::new("out").long("out").required(true))
}

fn cmd_build_region_def() -> Command {
    Command::new("build-region")
        .about("End-to-end pipeline (ingest -> fuse -> clearance -> enrich -> PMTiles + 3D Tiles + ML)")
        .arg(Arg::new("region").long("region"))
        .arg(Arg::new("bbox").long("bbox").allow_hyphen_values(true))
        .arg(Arg::new("sources").long("sources").default_value("overture,nyc-opendata,dem,imagery"))
        .arg(Arg::new("cache-dir").long("cache-dir").default_value("cache"))
        .arg(Arg::new("out-dir").long("out-dir").required(true))
        .arg(Arg::new("min-zoom").long("min-zoom").default_value("10"))
        .arg(Arg::new("max-zoom").long("max-zoom").default_value("15"))
        .arg(Arg::new("exclusions").long("exclusions"))
        .arg(Arg::new("exclude-bbox").long("exclude-bbox").value_name("W,S,E,N").allow_hyphen_values(true))
        .arg(Arg::new("min-height").long("min-height").default_value("0"))
        .arg(Arg::new("clip-polygon").long("clip-polygon").value_name("SLUG_OR_GEOJSON"))
        .arg(Arg::new("usgs-3dep").long("usgs-3dep").requires("usgs-ground").action(ArgAction::SetTrue).help("Build z12–13 terrain from USGS 1/3 arc-second DEMs via gdalwarp and local NAVD88 to EGM96 transformation grids"))
        .arg(Arg::new("usgs-ground").long("usgs-ground").action(ArgAction::SetTrue).help("Include offline Terrarium DEM and USGS imagery for a small contiguous US region"))
        .arg(Arg::new("mesh-skyline").long("mesh-skyline").conflicts_with("refine-mesh-tiles").action(ArgAction::SetTrue).help("Build a compact MLT archive with skyline parents at z15 and full detail at z16"))
        .arg(Arg::new("refine-mesh-tiles").long("refine-mesh-tiles").action(ArgAction::SetTrue).help("Build MLT meshes and append complete levels through z17 as needed to fit 192 KiB gzip, 1 MiB inflated and 48000 triangles per finest tile"))
        .arg(Arg::new("building-meshes").long("building-meshes").action(ArgAction::SetTrue).help("Also write the buildings as landmarks.pmtiles, an archive of MLT v2 mesh tiles"))
        .arg(Arg::new("slug").long("slug").value_name("REGION_ID").help("region_id for a --bbox build, or the entry to build with --from"))
        .arg(Arg::new("from").long("from").value_name("REGION_LIST").help("Build the --slug entry of this region list with the flags it records"))
        .arg(Arg::new("cityjson").long("cityjson").value_name("FILE").action(ArgAction::Append))
        .arg(Arg::new("citygml").long("citygml").value_name("FILE").action(ArgAction::Append))
}

fn cmd_inspect_def() -> Command {
    Command::new("inspect")
        .about("Inspect and verify PMTiles, .3tz, manifest.json, or ML JSONL")
        .arg(Arg::new("pmtiles").long("pmtiles"))
        .arg(Arg::new("tz").long("tz"))
        .arg(Arg::new("manifest").long("manifest"))
        .arg(Arg::new("ml").long("ml"))
}

fn cmd_serve_def() -> Command {
    Command::new("serve")
        .about("Serve built dist directory locally with Range (206) and CORS")
        .arg(Arg::new("dist").long("dist").required(true))
        .arg(Arg::new("port").long("port").default_value("8765"))
}

fn cmd_download_pack_def() -> Command {
    Command::new("download-pack")
        .about("Download and SHA-256 verify a regional pack from an S3/R2/Pages catalog.json")
        .arg(Arg::new("catalog").long("catalog").required(true))
        .arg(Arg::new("region").long("region").required(true))
        .arg(Arg::new("scope").long("scope")
            .value_parser(["full", "vector", "compact"]).default_value("full")
            .help("full downloads all manifest artifacts, vector selects MVT, compact adds MLT when advertised"))
        .arg(Arg::new("out-dir").long("out-dir").required(true))
}

fn main() -> ExitCode {
    let matches = build_cli().get_matches();
    if let Err(err) = dispatch(&matches) {
        eprintln!("error: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn dispatch(matches: &ArgMatches) -> Result<(), CliError> {
    match matches.subcommand() {
        Some(("regions", _)) => {
            for p in REGION_PRESETS {
                println!(
                    "{:<16} [{:.4}, {:.4}, {:.4}, {:.4}]  {}",
                    p.id,
                    p.bbox.min_lon,
                    p.bbox.min_lat,
                    p.bbox.max_lon,
                    p.bbox.max_lat,
                    p.description
                );
            }
            Ok(())
        }
        Some(("coverage", m)) => run_coverage_cmd(opt_str(m, "format").unwrap_or("table")),
        Some(("ingest", m)) => run_ingest_cmd(m),
        Some(("build-pmtiles", m)) => cmd_build::run_build_pmtiles(
            &req_path(m, "in")?,
            &req_path(m, "out")?,
            parse_u8(m, "min-zoom")?,
            parse_u8(m, "max-zoom")?,
        ),
        Some(("build-3dtiles", m)) => cmd_build::run_build_3dtiles(
            &req_path(m, "in")?,
            &req_path(m, "out")?,
            opt_path(m, "tileset-dir").as_deref(),
            parse_usize(m, "max-per-tile")?,
        ),
        Some(("build-ml", m)) => cmd_build::run_build_ml(&req_path(m, "in")?, &req_path(m, "out")?),
        Some(("build-earth", m)) => cmd_build::ground::earth::run_blocking(m),
        Some(("build-ground", m)) => cmd_build::ground::run_blocking(m),
        Some(("build-region", m)) => run_build_region_cmd(m),
        Some(("inspect", m)) => cmd_inspect::run_inspect(
            opt_path(m, "pmtiles").as_deref(),
            opt_path(m, "tz").as_deref(),
            opt_path(m, "manifest").as_deref(),
            opt_path(m, "ml").as_deref(),
        ),
        Some(("rehost-city-models", m)) => cmd_rehost::run_rehost(&req_path(m, "dist")?, m),
        Some(("publish", m)) => cmd_publish::run_publish(&req_path(m, "dist")?, m),
        Some(("estimate-cost", m)) => cmd_cost::run_estimate_cost(&req_path(m, "dist")?, m),
        Some(("serve", m)) => cmd_serve::run_serve(&req_path(m, "dist")?, parse_u16(m, "port")?),
        Some(("export-catalog", m)) => cmd_catalog::run_export_catalog(&req_path(m, "out-dir")?, m),
        Some(("publish-catalog", m)) => {
            cmd_catalog::run_publish_catalog(&req_path(m, "out-dir")?, m)
        }
        Some(("regions-plan", m)) => cmd_regions::run_regions_plan(m),
        Some(("city-models-check", m)) => cmd_city_models::run_city_models_check(m),
        Some(("scene-layer-estimate", m)) => cmd_city_models::run_scene_layer_estimate(m),
        Some(("pack-landmark", m)) => cmd_landmark::run_blocking(m),
        Some(("register-landmark", m)) => cmd_landmark::register_blocking(m),
        Some(("library", m)) => cmd_library::run_blocking(m),
        Some(("publish-release", m)) => cmd_release::publish_blocking(m),
        Some(("sign-release", m)) => cmd_release::sign_blocking(m),
        Some(("install-release", m)) => cmd_release::install_blocking(m),
        Some(("verify-release", m)) => cmd_release::verify_blocking(m),
        Some(("download-pack", m)) => cmd_catalog::run_download_pack(
            opt_str(m, "catalog").unwrap_or_default(),
            opt_str(m, "region").unwrap_or_default(),
            &req_path(m, "out-dir")?,
            opt_str(m, "scope").unwrap_or("full"),
        ),
        _ => Err(CliError::Arg("unknown subcommand".to_string())),
    }
}

fn paths(m: &ArgMatches, k: &str) -> Vec<PathBuf> {
    m.get_many::<String>(k)
        .map(|vals| vals.map(PathBuf::from).collect())
        .unwrap_or_default()
}

fn run_ingest_cmd(m: &ArgMatches) -> Result<(), CliError> {
    cmd_ingest::run_ingest(
        opt_str(m, "region"),
        opt_str(m, "bbox"),
        opt_str(m, "sources").unwrap_or("overture,nyc-opendata,dem,imagery"),
        &paths(m, "cityjson"),
        &paths(m, "citygml"),
        &paths(m, "osmpbf"),
        &req_path(m, "cache-dir")?,
        &req_path(m, "out")?,
    )
}

fn run_coverage_cmd(format: &str) -> Result<(), CliError> {
    if format == "json" {
        let json = serde_json::to_string_pretty(GLOBAL_COVERAGE_CATALOG)
            .map_err(|err| CliError::Arg(format!("coverage json error: {err}")))?;
        println!("{json}");
        return Ok(());
    }
    println!("{:<15} {:<24} {:<30} STATUS", "REGION", "CITY", "READINESS");
    for r in GLOBAL_COVERAGE_CATALOG {
        println!(
            "{:<15} {:<24} {:<30} {}",
            r.id,
            r.name,
            r.level.label(),
            r.status
        );
    }
    Ok(())
}

fn run_build_region_cmd(m: &ArgMatches) -> Result<(), CliError> {
    let cache_dir = req_path(m, "cache-dir")?;
    let out_dir = req_path(m, "out-dir")?;
    if let Some(list) = opt_str(m, "from") {
        return cmd_regions::run_build_from_list(m, list, &cache_dir, &out_dir);
    }
    let exclusions = opt_path(m, "exclusions");
    let (cityjson, citygml) = (paths(m, "cityjson"), paths(m, "citygml"));
    cmd_build::run_build_region(&cmd_build::RegionBuildArgs {
        cityjson: &cityjson,
        citygml: &citygml,
        region: opt_str(m, "region"),
        bbox: opt_str(m, "bbox"),
        slug: opt_str(m, "slug"),
        sources_csv: opt_str(m, "sources").unwrap_or("overture,nyc-opendata,dem,imagery"),
        cache_dir: &cache_dir,
        out_dir: &out_dir,
        zoom: (parse_u8(m, "min-zoom")?, parse_u8(m, "max-zoom")?),
        exclusions_path: exclusions.as_deref(),
        exclude_bbox_csv: opt_str(m, "exclude-bbox"),
        min_height_m: parse_f32(m, "min-height")?,
        clip_polygon: opt_str(m, "clip-polygon"),
        usgs_ground: m.get_flag("usgs-ground"),
        usgs_3dep: m.get_flag("usgs-3dep"),
        building_meshes: cmd_build::MeshOutput::from_flags(m, false),
    })
}

fn opt_str<'a>(m: &'a ArgMatches, k: &str) -> Option<&'a str> {
    m.get_one::<String>(k).map(String::as_str)
}

fn opt_path(m: &ArgMatches, k: &str) -> Option<PathBuf> {
    m.get_one::<String>(k).map(PathBuf::from)
}

fn req_path(m: &ArgMatches, k: &str) -> Result<PathBuf, CliError> {
    opt_path(m, k).ok_or_else(|| CliError::Arg(format!("missing required argument --{k}")))
}

fn parse_u8(m: &ArgMatches, k: &str) -> Result<u8, CliError> {
    let raw = opt_str(m, k).ok_or_else(|| CliError::Arg(format!("missing --{k}")))?;
    raw.parse::<u8>()
        .map_err(|err| CliError::Arg(format!("invalid --{k} '{raw}': {err}")))
}

fn parse_u16(m: &ArgMatches, k: &str) -> Result<u16, CliError> {
    let raw = opt_str(m, k).ok_or_else(|| CliError::Arg(format!("missing --{k}")))?;
    raw.parse::<u16>()
        .map_err(|err| CliError::Arg(format!("invalid --{k} '{raw}': {err}")))
}

fn parse_usize(m: &ArgMatches, k: &str) -> Result<usize, CliError> {
    let raw = opt_str(m, k).ok_or_else(|| CliError::Arg(format!("missing --{k}")))?;
    raw.parse::<usize>()
        .map_err(|err| CliError::Arg(format!("invalid --{k} '{raw}': {err}")))
}

fn parse_f32(m: &ArgMatches, k: &str) -> Result<f32, CliError> {
    let raw = opt_str(m, k).ok_or_else(|| CliError::Arg(format!("missing --{k}")))?;
    raw.parse::<f32>()
        .map_err(|err| CliError::Arg(format!("invalid --{k} '{raw}': {err}")))
}
