//! `earth3d` CLI binary entry point.

mod cmd_build;
mod cmd_catalog;
mod cmd_cost;
mod cmd_ingest;
mod cmd_inspect;
mod cmd_publish;
mod cmd_serve;
mod error;
mod viewer;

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
        .subcommand(cmd_inspect_def())
        .subcommand(cmd_publish_def())
        .subcommand(cmd_cost::cmd_estimate_cost_def())
        .subcommand(cmd_serve_def())
        .subcommand(cmd_export_catalog_def())
        .subcommand(cmd_download_pack_def())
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
        .arg(Arg::new("slug").long("slug").value_name("REGION_ID").help("region_id for a --bbox build"))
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

fn cmd_publish_def() -> Command {
    Command::new("publish")
        .about("Verify dist and compute/pin IPFS CIDs or upload/dry-run to R2")
        .arg(Arg::new("dist").long("dist").required(true))
        .arg(Arg::new("r2-endpoint").long("r2-endpoint"))
        .arg(Arg::new("r2-bucket").long("r2-bucket"))
        .arg(
            Arg::new("r2-prefix")
                .long("r2-prefix")
                .default_value("earth3d"),
        )
        .arg(Arg::new("ipfs-api").long("ipfs-api"))
        .arg(Arg::new("ipfs-gateway").long("ipfs-gateway"))
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .action(ArgAction::SetTrue),
        )
        .arg(Arg::new("verify").long("verify").action(ArgAction::SetTrue))
}

fn cmd_serve_def() -> Command {
    Command::new("serve")
        .about("Serve built dist directory locally with Range (206) and CORS")
        .arg(Arg::new("dist").long("dist").required(true))
        .arg(Arg::new("port").long("port").default_value("8765"))
}

fn cmd_export_catalog_def() -> Command {
    Command::new("export-catalog")
        .about(
            "Generate catalog.json, coverage GeoJSON, the coverage globe style, one MapLibre \
             style per built region and (with --markdown) the book's coverage tables",
        )
        .arg(Arg::new("dist").long("dist").required(true))
        .arg(Arg::new("out-dir").long("out-dir").required(true))
        .arg(Arg::new("base-url").long("base-url").default_value("."))
        .arg(
            Arg::new("pack-prefix")
                .long("pack-prefix")
                .default_value("data"),
        )
        .arg(
            Arg::new("markdown")
                .long("markdown")
                .help("Write the generated coverage tables to this Markdown file"),
        )
}

fn cmd_download_pack_def() -> Command {
    Command::new("download-pack")
        .about("Download and SHA-256 verify a regional pack from an S3/R2/Pages catalog.json")
        .arg(Arg::new("catalog").long("catalog").required(true))
        .arg(Arg::new("region").long("region").required(true))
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
        Some(("build-region", m)) => run_build_region_cmd(m),
        Some(("inspect", m)) => cmd_inspect::run_inspect(
            opt_path(m, "pmtiles").as_deref(),
            opt_path(m, "tz").as_deref(),
            opt_path(m, "manifest").as_deref(),
            opt_path(m, "ml").as_deref(),
        ),
        Some(("publish", m)) => cmd_publish::run_publish(
            &req_path(m, "dist")?,
            opt_str(m, "r2-endpoint"),
            opt_str(m, "r2-bucket"),
            opt_str(m, "r2-prefix").unwrap_or("earth3d"),
            opt_str(m, "ipfs-api"),
            opt_str(m, "ipfs-gateway"),
            m.get_flag("dry-run"),
            m.get_flag("verify"),
        ),
        Some(("estimate-cost", m)) => cmd_cost::run_estimate_cost(&req_path(m, "dist")?, m),
        Some(("serve", m)) => cmd_serve::run_serve(&req_path(m, "dist")?, parse_u16(m, "port")?),
        Some(("export-catalog", m)) => cmd_catalog::run_export_catalog(
            &req_path(m, "dist")?,
            &req_path(m, "out-dir")?,
            (
                opt_str(m, "base-url").unwrap_or("."),
                opt_str(m, "pack-prefix").unwrap_or("data"),
            ),
            opt_path(m, "markdown").as_deref(),
        ),
        Some(("download-pack", m)) => cmd_catalog::run_download_pack(
            opt_str(m, "catalog").unwrap_or_default(),
            opt_str(m, "region").unwrap_or_default(),
            &req_path(m, "out-dir")?,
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
