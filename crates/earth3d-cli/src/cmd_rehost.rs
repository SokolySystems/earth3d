//! `rehost-city-models`: copies the tiles of a built region's rehosted city-model layers from
//! their publishers into the store (or a directory laid out like it), and turns the region's
//! index to that copy once the copy is whole. Until then the built region goes on naming the
//! publisher, so a copy that stops part-way never leaves a region pointing at missing tiles.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use clap::{Arg, ArgAction, ArgMatches, Command};
use earth3d_core::{
    CITY_MODEL_SOURCES, CityModelDelivery, CityModelLayer, CityModelLayerHint, CityModelSource,
    GeoBbox,
};
use earth3d_ingest::{HttpCache, RehostPlan, plan_rehost, rehost_index};
use earth3d_publish::rehost::Fetch;
use earth3d_publish::{
    CopyItem, CopyOptions, CopyReport, DirectorySink, ObjectSink, REHOST_DIR,
    copy_missing_blocking, rehost_prefix, verify_dist_manifest, write_manifest_and_sidecars,
};

use crate::cmd_publish::{store_client_from_env, store_config};
use crate::error::CliError;

#[cfg(test)]
mod tests;

/// Largest file taken from a publisher. With the files in flight it bounds the memory of a
/// copy; photomesh tiles are a few megabytes.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// Files between two progress lines.
const PROGRESS_EVERY: usize = 500;

/// `earth3d rehost-city-models` definition.
pub(crate) fn cmd_rehost_def() -> Command {
    Command::new("rehost-city-models")
        .about(
            "Copy the tiles of a built region's rehosted city-model layers from their publishers \
             into the store, skipping what is there, and point the region's index at the copy",
        )
        .arg(Arg::new("dist").long("dist").required(true))
        .arg(
            Arg::new("cache-dir")
                .long("cache-dir")
                .default_value("cache")
                .help("HTTP cache the publishers' tileset documents are read through; tiles never enter it"),
        )
        .arg(Arg::new("r2-endpoint").long("r2-endpoint"))
        .arg(Arg::new("r2-bucket").long("r2-bucket"))
        .arg(
            Arg::new("r2-prefix")
                .long("r2-prefix")
                .default_value("earth3d")
                .help("Published prefix; the copy lives in its mirrors/ directory"),
        )
        .arg(
            Arg::new("copy-to")
                .long("copy-to")
                .value_name("DIR")
                .help("Copy into this directory instead of a store: the directory region directories are published into"),
        )
        .arg(
            Arg::new("workers")
                .long("workers")
                .default_value("6")
                .help("Files copied at once"),
        )
        .arg(
            Arg::new("budget-minutes")
                .long("budget-minutes")
                .value_name("MINUTES")
                .help("Stop starting files after this long; the region then keeps naming the publisher and a later run goes on"),
        )
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .action(ArgAction::SetTrue)
                .help("List what would be copied; copy nothing and leave the region as built"),
        )
}

/// One run over a built region.
pub(crate) struct Rehost<'a> {
    /// Built region directory.
    pub dist: &'a Path,
    /// Cache the publishers' tileset documents are read through.
    pub cache: &'a HttpCache,
    /// Where the copy goes; `None` lists what would be copied.
    pub sink: Option<&'a dyn ObjectSink>,
    /// Published prefix the copy's keys start with.
    pub key_root: &'a str,
    /// Reads one file of a publisher.
    pub fetch: &'a Fetch<'a>,
    pub options: CopyOptions,
}

/// The registry layer a manifest hint was built from, when that layer is rehosted.
fn rehosted_layer(
    hint: &CityModelLayerHint,
) -> Option<(&'static CityModelSource, &'static CityModelLayer)> {
    let source = CITY_MODEL_SOURCES.iter().find(|s| s.id == hint.source)?;
    let layer = source
        .layers
        .iter()
        .find(|layer| layer.role.as_tag() == hint.role)?;
    (layer.delivery == CityModelDelivery::Rehost).then_some((source, layer))
}

/// URL of a layer's copy relative to its index at `tileset` (a path inside the region
/// directory): up to the directory that holds the region directories, then down into the copy.
fn copy_base(tileset: &str, source_id: &str, role: &str) -> String {
    let up = "../".repeat(tileset.split('/').filter(|s| !s.is_empty()).count());
    format!("{up}{REHOST_DIR}/{source_id}/{role}")
}

fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.0
}

fn describe(tag: &str, plan: &RehostPlan, report: &CopyReport) -> String {
    let seconds = report.elapsed.as_secs_f64();
    let rate = if seconds > 0.0 {
        megabytes(report.copied_bytes) / seconds
    } else {
        0.0
    };
    format!(
        "rehost {tag}: {} tiles and {} tileset documents over the region; {} already stored, \
         {} copied ({:.1} MB in {seconds:.0} s, {rate:.2} MB/s), {} left",
        plan.tile_count,
        plan.document_count,
        report.present,
        report.copied,
        megabytes(report.copied_bytes),
        report.remaining
    )
}

impl Rehost<'_> {
    /// Copies what the store lacks of one layer and, when the copy is whole, turns the
    /// region's index to it. Returns whether the index now names the copy.
    fn layer(
        &self,
        hint: &CityModelLayerHint,
        (source, layer): (&CityModelSource, &CityModelLayer),
    ) -> Result<bool, CliError> {
        let tag = format!("{} {}", source.id, hint.role);
        let [w, s, e, n] = hint.bounds;
        let bbox = GeoBbox::new(w, s, e, n).ok_or_else(|| {
            CliError::Arg(format!("{tag}: the manifest's layer bounds are not a box"))
        })?;
        let Some(plan) = plan_rehost(self.cache, layer, bbox)? else {
            println!("rehost {tag}: the publisher has no tile over the region");
            return Ok(false);
        };
        let prefix = rehost_prefix(self.key_root, source.id, &hint.role);
        let items: Vec<CopyItem> = plan
            .objects
            .iter()
            .map(|object| CopyItem {
                url: object.url.clone(),
                key: format!("{prefix}{}", object.rel),
            })
            .collect();
        let Some(sink) = self.sink else {
            println!(
                "rehost {tag}: dry-run, {} tiles and {} tileset documents would be copied under \
                 {prefix} unless already there",
                plan.tile_count, plan.document_count
            );
            return Ok(false);
        };
        let present = sink.list_blocking(&prefix)?;
        let progress = |files: usize, bytes: u64| {
            if files.is_multiple_of(PROGRESS_EVERY) {
                println!(
                    "rehost {tag}: {files} files, {:.0} MB copied",
                    megabytes(bytes)
                );
            }
        };
        let report = copy_missing_blocking(
            &items,
            &present,
            (self.fetch, sink),
            self.options,
            &progress,
        )?;
        println!("{}", describe(&tag, &plan, &report));
        if !report.is_complete() {
            println!(
                "rehost incomplete: {tag}: {} of {} files are still to copy; the region keeps \
                 naming the publisher, and the next run goes on from here",
                report.remaining, report.planned
            );
            return Ok(false);
        }
        let planned: HashSet<&str> = plan.objects.iter().map(|o| o.rel.as_str()).collect();
        let layer_dir = self.dist.join(&hint.tileset);
        let layer_dir = layer_dir.parent().unwrap_or(self.dist);
        let turned = rehost_index(
            layer_dir,
            layer.tileset_url,
            &copy_base(&hint.tileset, source.id, &hint.role),
            &|rel| planned.contains(rel),
        )?;
        println!("rehost {tag}: the region's index names the copy ({turned} content URIs turned)");
        Ok(true)
    }

    /// Runs every rehosted layer among `hints`, marking those whose index now names the
    /// copy. Returns how many were marked.
    pub(crate) fn layers(&self, hints: &mut [CityModelLayerHint]) -> Result<usize, CliError> {
        let mut turned = 0_usize;
        for hint in hints {
            let Some(registered) = rehosted_layer(hint) else {
                continue;
            };
            if self.layer(hint, registered)? {
                hint.delivery = CityModelDelivery::Rehost.as_tag().to_string();
                turned = turned.wrapping_add(1);
            }
        }
        Ok(turned)
    }
}

fn number<T: std::str::FromStr>(m: &ArgMatches, name: &str) -> Result<Option<T>, CliError> {
    m.get_one::<String>(name)
        .map(|raw| {
            raw.parse::<T>()
                .map_err(|_| CliError::Arg(format!("invalid --{name} '{raw}'")))
        })
        .transpose()
}

/// Executes `earth3d rehost-city-models`.
pub(crate) fn run_rehost(dist: &Path, m: &ArgMatches) -> Result<(), CliError> {
    let mut manifest = verify_dist_manifest(dist)?;
    let hints = manifest
        .viewer
        .as_mut()
        .map(|viewer| &mut viewer.city_model);
    let Some(hints) = hints.filter(|hints| hints.iter().any(|h| rehosted_layer(h).is_some()))
    else {
        println!(
            "rehost: '{}' has no rehosted city-model layer",
            manifest.region_id
        );
        return Ok(());
    };
    let cache_dir = m
        .get_one::<String>("cache-dir")
        .map_or("cache", String::as_str);
    let cache = HttpCache::new(Path::new(cache_dir))?;
    let root = m
        .get_one::<String>("r2-prefix")
        .map_or("earth3d", String::as_str)
        .trim_matches('/');
    let directory = m
        .get_one::<String>("copy-to")
        .map(|dir| DirectorySink::new(Path::new(dir)));
    let store = match (&directory, store_config(m, root.to_string())) {
        (None, Some(cfg)) if !m.get_flag("dry-run") => Some(store_client_from_env(&cfg)?),
        _ => None,
    };
    let sink: Option<&dyn ObjectSink> = match (&directory, &store) {
        _ if m.get_flag("dry-run") => None,
        (Some(directory), _) => Some(directory),
        (None, Some(store)) => Some(store),
        (None, None) => {
            return Err(CliError::Arg(
                "name a store (--r2-endpoint, --r2-bucket) or a directory (--copy-to), or pass --dry-run"
                    .to_string(),
            ));
        }
    };
    let budget = number::<u64>(m, "budget-minutes")?;
    let rehost = Rehost {
        dist,
        cache: &cache,
        sink,
        // A directory stands for the published prefix itself.
        key_root: if directory.is_some() { "" } else { root },
        fetch: &|url| {
            cache
                .fetch_uncached_blocking(url, MAX_FILE_BYTES)
                .map_err(|err| err.to_string())
        },
        options: CopyOptions {
            workers: number(m, "workers")?.unwrap_or(6),
            deadline: budget.map(|minutes| Instant::now() + Duration::from_secs(minutes * 60)),
            ..CopyOptions::default()
        },
    };
    if rehost.layers(hints)? > 0 {
        write_manifest_and_sidecars(dist, &manifest)?;
    }
    Ok(())
}
