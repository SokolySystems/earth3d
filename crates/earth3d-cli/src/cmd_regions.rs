//! The region list on the command line: `regions-plan` turns it into a job matrix, and
//! `build-region --from` builds one of its entries with the flags it records.

use std::path::Path;

use clap::parser::ValueSource;
use clap::{Arg, ArgAction, ArgMatches, Command};
use earth3d_publish::{github_matrix, load_region_list};

use crate::cmd_build::{RegionBuildArgs, run_build_region};
use crate::error::CliError;

/// `earth3d regions-plan` definition.
pub(crate) fn cmd_regions_plan_def() -> Command {
    Command::new("regions-plan")
        .about("Validate a region list and print it as a GitHub Actions matrix, JSON, slugs or TSV")
        .arg(
            Arg::new("file")
                .long("file")
                .default_value("regions.json")
                .help("Region list document"),
        )
        .arg(
            Arg::new("slug")
                .long("slug")
                .action(ArgAction::Append)
                .value_delimiter(',')
                .help("Only these regions (repeatable or comma-separated); all when absent"),
        )
        .arg(
            Arg::new("format")
                .long("format")
                .default_value("json")
                .value_parser(["github-matrix", "json", "slugs", "tsv"])
                .help("tsv prints one `slug<TAB>serve` line per region"),
        )
}

fn selected_slugs(m: &ArgMatches) -> Vec<&str> {
    m.get_many::<String>("slug")
        .map(|vals| {
            vals.map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

/// Executes `earth3d regions-plan`.
pub(crate) fn run_regions_plan(m: &ArgMatches) -> Result<(), CliError> {
    let file = m
        .get_one::<String>("file")
        .map_or("regions.json", String::as_str);
    let list = load_region_list(Path::new(file))?;
    let regions = list.select(&selected_slugs(m)).map_err(CliError::Arg)?;
    let json_error = |err: serde_json::Error| CliError::Arg(format!("region list json: {err}"));
    match m.get_one::<String>("format").map(String::as_str) {
        Some("github-matrix") => println!("{}", github_matrix(&regions)),
        Some("slugs") => {
            for spec in &regions {
                println!("{}", spec.slug);
            }
        }
        Some("tsv") => {
            for spec in &regions {
                println!("{}\t{}", spec.slug, spec.serve.as_str());
            }
        }
        _ => println!(
            "{}",
            serde_json::to_string_pretty(&regions).map_err(json_error)?
        ),
    }
    Ok(())
}

/// Flags that describe the area and inputs of a build; with `--from` the region list supplies
/// them, so giving one as well would silently lose to the list.
const LIST_OWNED_FLAGS: &[&str] = &[
    "region",
    "bbox",
    "sources",
    "clip-polygon",
    "min-zoom",
    "max-zoom",
];

/// Executes `earth3d build-region --from <file> --slug <slug>`.
pub(crate) fn run_build_from_list(
    m: &ArgMatches,
    file: &str,
    cache_dir: &Path,
    out_dir: &Path,
) -> Result<(), CliError> {
    if let Some(flag) = LIST_OWNED_FLAGS
        .iter()
        .find(|flag| m.value_source(flag) == Some(ValueSource::CommandLine))
    {
        return Err(CliError::Arg(format!(
            "--{flag} cannot be combined with --from: the region list records it"
        )));
    }
    let slug = m
        .get_one::<String>("slug")
        .ok_or_else(|| CliError::Arg("--from needs --slug <region in the list>".to_string()))?;
    let list = load_region_list(Path::new(file))?;
    let spec = list
        .find(slug)
        .ok_or_else(|| CliError::Arg(format!("region '{slug}' is not in {file}")))?;
    let zoom_default = |flag: &str, fallback: u8| {
        m.get_one::<String>(flag)
            .and_then(|raw| raw.parse::<u8>().ok())
            .unwrap_or(fallback)
    };
    let (bbox, sources) = (spec.bbox_csv(), spec.sources_csv());
    println!("building '{slug}' from {file}: sources {sources}");
    run_build_region(&RegionBuildArgs {
        cityjson: &[],
        citygml: &[],
        region: spec.region.as_deref(),
        bbox: bbox.as_deref(),
        slug: spec.bbox.is_some().then_some(slug.as_str()),
        sources_csv: &sources,
        cache_dir,
        out_dir,
        zoom: (
            spec.min_zoom
                .unwrap_or_else(|| zoom_default("min-zoom", 10)),
            spec.max_zoom
                .unwrap_or_else(|| zoom_default("max-zoom", 15)),
        ),
        exclusions_path: None,
        exclude_bbox_csv: None,
        min_height_m: 0.0,
        clip_polygon: spec.clip_polygon.as_deref(),
        usgs_ground: m.get_flag("usgs-ground"),
        usgs_3dep: m.get_flag("usgs-3dep"),
        building_meshes: crate::cmd_build::MeshOutput::from_flags(m, spec.building_meshes),
    })
}
