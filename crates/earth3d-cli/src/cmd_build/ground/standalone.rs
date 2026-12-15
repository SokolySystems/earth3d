//! Coarse ground is independent of city footprints, vector zooms and building releases.
use super::{CliError, pyramid};
use crate::{cmd_ingest::resolve_region, opt_str, parse_u8, req_path};
use clap::{Arg, ArgMatches, Command};
use earth3d_core::{RegionManifest, RegionStats};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub(crate) fn command() -> Command {
    Command::new("build-ground")
        .about("Build paired Terrarium and USGS imagery PMTiles for the contiguous US, without buildings")
        .arg(Arg::new("bbox").long("bbox").required(true).allow_hyphen_values(true).value_name("W,S,E,N"))
        .arg(Arg::new("slug").long("slug"))
        .arg(Arg::new("min-zoom").long("min-zoom").default_value("7"))
        .arg(Arg::new("max-zoom").long("max-zoom").default_value("10").help("Up to 13, at most 256 tiles per layer"))
        .arg(Arg::new("imagery-max-zoom").long("imagery-max-zoom").help("Separate imagery ceiling up to 15, defaults to --max-zoom"))
        .arg(Arg::new("cache-dir").long("cache-dir").default_value("cache"))
        .arg(Arg::new("out-dir").long("out-dir").required(true).help("New output directory"))
}

pub(crate) fn run_blocking(m: &ArgMatches) -> Result<(), CliError> {
    let (region_id, b) = resolve_region(None, opt_str(m, "bbox"), opt_str(m, "slug"))?;
    let levels = parse_u8(m, "min-zoom")?..=parse_u8(m, "max-zoom")?;
    let imagery_max = if m.contains_id("imagery-max-zoom") {
        parse_u8(m, "imagery-max-zoom")?
    } else {
        *levels.end()
    };
    let imagery = *levels.start()..=imagery_max;
    let plan = pyramid(b, levels, imagery)?;
    let cache = req_path(m, "cache-dir")?;
    let out = req_path(m, "out-dir")?;
    build_blocking(region_id, b, &out, |dir, manifest| {
        plan.write_blocking(&cache, dir, false, manifest, b)
    })
}

pub(super) fn build_blocking(
    region_id: String,
    b: earth3d_core::GeoBbox,
    out: &std::path::Path,
    write: impl FnOnce(&std::path::Path, &mut RegionManifest) -> Result<(), CliError>,
) -> Result<(), CliError> {
    let created_utc = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|e| CliError::Arg(format!("cannot timestamp ground build: {e}")))?;
    let mut manifest = RegionManifest {
        schema_version: 2,
        region_id,
        created_utc,
        license: "See per-source terrain and imagery terms".into(),
        attribution: String::new(),
        bounds: [b.min_lon, b.min_lat, b.max_lon, b.max_lat],
        footprint: Vec::new(),
        sources: Vec::new(),
        artifacts: Vec::new(),
        stats: RegionStats {
            building_count: 0,
            building_part_count: 0,
            airport_clipped_count: 0,
            max_height_m: 0.,
            pmtiles_tile_count: 0,
            tiles3d_glb_count: 0,
            network: Default::default(),
        },
        vector_layers: Vec::new(),
        build: None,
        viewer: None,
    };
    let io = |source| CliError::Io {
        path: out.to_path_buf(),
        source,
    };
    if out.try_exists().map_err(io)? {
        return Err(CliError::Arg(format!(
            "output already exists: {}",
            out.display()
        )));
    }
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let staging = tempfile::tempdir_in(parent).map_err(io)?;
    write(staging.path(), &mut manifest)?;
    manifest.stats.pmtiles_tile_count = manifest.sources.iter().map(|s| s.feature_count).sum();
    earth3d_publish::write_manifest_and_sidecars(staging.path(), &manifest)?;
    std::fs::rename(staging.path(), out).map_err(io)?;
    crate::cmd_release::output_blocking(&serde_json::json!({
        "region_id":manifest.region_id,"tile_count":manifest.stats.pmtiles_tile_count,
        "artifacts":manifest.artifacts,"attribution":manifest.attribution,
    }))
}
