//! `scene-layer-estimate`: what a mirror of an I3S scene layer over a box would come to, so
//! a city can be sized, and the layer's readability known, before it is registered.

use std::path::{Path, PathBuf};

use clap::{Arg, ArgMatches, Command};
use earth3d_core::GeoBbox;
use earth3d_ingest::{HttpCache, SceneEstimate, estimate_scene_layer};

use crate::error::CliError;

/// Nodes converted to measure a tile's weight unless `--samples` says otherwise.
const DEFAULT_SAMPLES: &str = "32";

/// `earth3d scene-layer-estimate` definition.
pub(crate) fn cmd_scene_layer_estimate_def() -> Command {
    Command::new("scene-layer-estimate")
        .about(
            "Count the tiles an I3S scene layer holds over a box and estimate the size of \
             mirroring them, or name what in the layer the mirror does not read",
        )
        .arg(
            Arg::new("url")
                .long("url")
                .value_name("LAYER_URL")
                .required(true)
                .help("The layer's address, ending in /SceneServer/layers/0"),
        )
        .arg(
            Arg::new("bbox")
                .long("bbox")
                .value_name("W,S,E,N")
                .required(true)
                .allow_hyphen_values(true)
                .help("The box to size, in degrees"),
        )
        .arg(
            Arg::new("samples")
                .long("samples")
                .value_name("COUNT")
                .default_value(DEFAULT_SAMPLES)
                .help("Nodes converted to measure what a tile weighs"),
        )
}

/// A `W,S,E,N` box in degrees.
pub(super) fn parse_box(text: &str) -> Result<GeoBbox, CliError> {
    let parts: Vec<f64> = text
        .split(',')
        .filter_map(|part| part.trim().parse::<f64>().ok())
        .collect();
    match parts.as_slice() {
        [w, s, e, n] if text.split(',').count() == 4 => GeoBbox::new(*w, *s, *e, *n),
        _ => None,
    }
    .ok_or_else(|| CliError::Arg(format!("--bbox '{text}' is not W,S,E,N in degrees")))
}

/// The lines printed for an estimate over `bbox`.
pub(super) fn report(bbox: GeoBbox, estimate: &SceneEstimate) -> String {
    let km2 = bbox.width_m() * bbox.height_m() / 1e6;
    let extent = estimate.extent.map_or_else(
        || "not stated".to_string(),
        |e| format!("{},{},{},{}", e.min_lon, e.min_lat, e.max_lon, e.max_lat),
    );
    let mut out = format!("layer extent: {extent}\nbox: {km2:.2} km2\n");
    if estimate.tiles == 0 {
        out.push_str("tiles: 0 (the layer has no model over this box)\n");
        return out;
    }
    let gb = estimate.estimated_bytes() as f64 / 1e9;
    out.push_str(&format!(
        "tiles: {}\nsampled: {} tiles, {} bytes\nestimated size: {gb:.2} GB ({:.1} GB and {:.0} tiles per km2)\n",
        estimate.tiles,
        estimate.sampled,
        estimate.sampled_bytes,
        gb / km2.max(1e-9),
        estimate.tiles as f64 / km2.max(1e-9),
    ));
    out
}

/// Executes `earth3d scene-layer-estimate`.
pub(crate) fn run_scene_layer_estimate(m: &ArgMatches) -> Result<(), CliError> {
    let url = m.get_one::<String>("url").map_or("", String::as_str);
    let bbox = parse_box(m.get_one::<String>("bbox").map_or("", String::as_str))?;
    let samples = m
        .get_one::<String>("samples")
        .and_then(|count| count.parse::<usize>().ok())
        .filter(|count| *count > 0)
        .ok_or_else(|| CliError::Arg("--samples is not a positive count".to_string()))?;
    // A cache of its own: the node index of a city runs to thousands of pages nobody needs
    // once the figure is printed.
    let scratch: PathBuf = std::env::temp_dir().join(format!(
        "earth3d-scene-layer-estimate-{}",
        std::process::id()
    ));
    let outcome = estimate_in(&scratch, url, bbox, samples);
    std::fs::remove_dir_all(&scratch).ok();
    print!("{}", report(bbox, &outcome?));
    Ok(())
}

fn estimate_in(
    cache_dir: &Path,
    url: &str,
    bbox: GeoBbox,
    samples: usize,
) -> Result<SceneEstimate, CliError> {
    let cache = HttpCache::new(cache_dir)?;
    Ok(estimate_scene_layer(&cache, url, bbox, samples)?)
}
