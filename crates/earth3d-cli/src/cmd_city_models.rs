//! `city-models-check`: asks the publishers of the registered city models whether their
//! services are still what the registry says, before a region build is the one to find out.

mod estimate;

use std::path::{Path, PathBuf};

use clap::{Arg, ArgMatches, Command};
use earth3d_core::{CITY_MODEL_SOURCES, CityModelLayer, CityModelSource};
use earth3d_ingest::{CheckStatus, HttpCache, LayerCheck, check_city_model_layer};

pub(crate) use self::estimate::{cmd_scene_layer_estimate_def, run_scene_layer_estimate};
use crate::cmd_build::adopts_city_model_role;
use crate::error::CliError;

/// `earth3d city-models-check` definition.
pub(crate) fn cmd_city_models_check_def() -> Command {
    Command::new("city-models-check")
        .about(
            "Check registered city-model layers against their publishers' live services \
             (tileset, CORS, coverage, tile format, mesh heights)",
        )
        .arg(
            Arg::new("id")
                .long("id")
                .value_name("CITY_MODEL")
                .help("Only this registry entry; all when absent"),
        )
        .arg(
            Arg::new("cache-dir")
                .long("cache-dir")
                .value_name("DIR")
                .help(
                    "Read through this HTTP cache instead of a fresh one. A response already \
                     in it is not asked for again, so a URL that died since still passes",
                ),
        )
}

/// The registry entries a run checks.
fn selected(id: Option<&str>) -> Result<Vec<&'static CityModelSource>, CliError> {
    let Some(id) = id else {
        return Ok(CITY_MODEL_SOURCES.iter().collect());
    };
    match CITY_MODEL_SOURCES.iter().find(|source| source.id == id) {
        Some(source) => Ok(vec![source]),
        None => Err(CliError::Arg(format!(
            "no city model '{id}' is registered; registered: {}",
            CITY_MODEL_SOURCES
                .iter()
                .map(|source| source.id)
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

fn status_tag(status: CheckStatus) -> &'static str {
    match status {
        CheckStatus::Pass => "pass",
        CheckStatus::Fail => "FAIL",
        CheckStatus::NotJudged => "not judged",
        CheckStatus::Skipped => "skipped",
    }
}

/// The block printed for one layer.
fn layer_block(source: &CityModelSource, layer: &CityModelLayer, check: &LayerCheck) -> String {
    let unused = if adopts_city_model_role(layer.role) {
        ""
    } else {
        " [registered; region builds do not take this role]"
    };
    let mut block = format!(
        "{} {} ({}){unused}\n  {}\n",
        source.id,
        layer.role.as_tag(),
        layer.delivery.as_tag(),
        layer.tileset_url
    );
    for line in &check.lines {
        block.push_str(&format!(
            "  {:<10} {:<8} {}\n",
            status_tag(line.status),
            line.name,
            line.detail
        ));
    }
    block
}

fn check_sources(sources: &[&CityModelSource], cache_dir: &Path) -> Result<(), CliError> {
    let cache = HttpCache::new(cache_dir)?;
    let (mut layers, mut failed, mut failed_layers) = (0_usize, 0_usize, 0_usize);
    for source in sources {
        for layer in source.layers {
            let check = check_city_model_layer(&cache, source, layer);
            println!("{}", layer_block(source, layer, &check));
            layers = layers.wrapping_add(1);
            failed = failed.wrapping_add(check.failures());
            failed_layers = failed_layers.wrapping_add(usize::from(check.failures() > 0));
        }
    }
    println!("city-models-check: {layers} layer(s) checked, {failed} check(s) failed");
    if failed > 0 {
        return Err(CliError::CityModelCheck {
            failed,
            layers: failed_layers,
        });
    }
    Ok(())
}

/// Executes `earth3d city-models-check`.
pub(crate) fn run_city_models_check(m: &ArgMatches) -> Result<(), CliError> {
    let sources = selected(m.get_one::<String>("id").map(String::as_str))?;
    if let Some(dir) = m.get_one::<String>("cache-dir") {
        println!(
            "city-models-check: reading through the cache at {dir}; responses already in it \
             were not asked for again"
        );
        return check_sources(&sources, Path::new(dir));
    }
    // A cache of its own, so every document and tile is asked of the publisher in this run.
    let fresh: PathBuf =
        std::env::temp_dir().join(format!("earth3d-city-models-check-{}", std::process::id()));
    let outcome = check_sources(&sources, &fresh);
    std::fs::remove_dir_all(&fresh).ok();
    outcome
}

#[cfg(test)]
mod tests;
