//! CLI handlers for `export-catalog` (catalog bundle from built directories, a public base
//! URL or a published catalog), `publish-catalog` (catalog bundle of a store, uploaded to it)
//! and `download-pack`.

use std::path::Path;

use clap::{Arg, ArgAction, ArgGroup, ArgMatches, Command};
use earth3d_core::pack_catalog::GlobalPackCatalog;
use earth3d_publish::catalog::write_verified_catalog_bundle_blocking;
use earth3d_publish::{
    DownloadScope, download_pack_blocking, load_region_list, mirror_catalog,
    plan_directory_uploads, sync_to_store, write_catalog_bundle, write_coverage_markdown,
    write_offline_catalog_bundle_blocking, write_remote_catalog_bundle, write_store_catalog_bundle,
};

use crate::cmd_publish::{print_plan, print_sync_report, store_client_from_env, store_config};
use crate::error::CliError;

fn markdown_arg() -> Arg {
    Arg::new("markdown")
        .long("markdown")
        .help("Write the generated coverage tables to this Markdown file")
}

/// `earth3d export-catalog` definition.
pub(crate) fn cmd_export_catalog_def() -> Command {
    Command::new("export-catalog")
        .about(
            "Generate catalog.json with its JSON Schema, coverage GeoJSON, the coverage globe \
             style, one MapLibre style and TileJSON per built region and (with --markdown) the \
             book's coverage tables, from built directories (--dist), from regions served under \
             a public base URL (--remote-base) or as a copy of a published catalog (--from-catalog)",
        )
        .arg(Arg::new("dist").long("dist").help("Directory of built region directories"))
        .arg(
            Arg::new("remote-base")
                .long("remote-base")
                .value_name("URL")
                .help("Public URL of a published prefix; regions come from --regions / --slug"),
        )
        .arg(
            Arg::new("from-catalog")
                .long("from-catalog")
                .value_name("URL")
                .help("Published data/catalog.json to copy with absolute URLs"),
        )
        .arg(
            Arg::new("offline")
                .long("offline")
                .requires("dist")
                .conflicts_with("base-url")
                .action(ArgAction::SetTrue)
                .help("Use only local archives and coverage features in MapLibre styles"),
        )
        .arg(
            Arg::new("trust-dir")
                .long("trust-dir")
                .requires("offline")
                .help("Require signed installations and verify each with <region>.json in this directory"),
        )
        .group(
            ArgGroup::new("origin")
                .args(["dist", "remote-base", "from-catalog"])
                .required(true),
        )
        .arg(
            Arg::new("regions")
                .long("regions")
                .value_name("FILE")
                .help("Region list naming the slugs to look for under --remote-base"),
        )
        .arg(
            Arg::new("slug")
                .long("slug")
                .action(ArgAction::Append)
                .value_delimiter(',')
                .help("Further slugs to look for under --remote-base"),
        )
        .arg(Arg::new("out-dir").long("out-dir").required(true))
        .arg(Arg::new("base-url").long("base-url").default_value("."))
        .arg(
            Arg::new("pack-prefix")
                .long("pack-prefix")
                .default_value("data"),
        )
        .arg(markdown_arg())
}

/// `earth3d publish-catalog` definition.
pub(crate) fn cmd_publish_catalog_def() -> Command {
    Command::new("publish-catalog")
        .about(
            "List the regions published under a store prefix, compile their catalog bundle from \
             their manifests and upload it beside them (catalog.json last, stale styles removed)",
        )
        .arg(Arg::new("r2-endpoint").long("r2-endpoint").required(true))
        .arg(Arg::new("r2-bucket").long("r2-bucket").required(true))
        .arg(
            Arg::new("r2-prefix")
                .long("r2-prefix")
                .default_value("earth3d"),
        )
        .arg(
            Arg::new("base-url")
                .long("base-url")
                .default_value(".")
                .help("Public URL of the prefix for absolute URLs; '.' keeps them relative"),
        )
        .arg(Arg::new("out-dir").long("out-dir").required(true))
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .action(ArgAction::SetTrue)
                .help("Compile and write the bundle, upload nothing"),
        )
        .arg(markdown_arg())
}

fn opt<'a>(m: &'a ArgMatches, key: &str) -> Option<&'a str> {
    m.get_one::<String>(key).map(String::as_str)
}

fn report(catalog: &GlobalPackCatalog, out_dir: &Path, m: &ArgMatches) -> Result<(), CliError> {
    println!(
        "exported catalog ({} built regions, {} candidate presets) -> {}/data/catalog.json",
        catalog.built().count(),
        catalog.candidates().count(),
        out_dir.display()
    );
    for (entry, _) in catalog.built() {
        if let Some(style) = entry.urls.as_ref().and_then(|u| u.style.as_deref()) {
            println!("  {}: style {style}", entry.id);
        }
    }
    if let Some(path) = opt(m, "markdown") {
        write_coverage_markdown(catalog, Path::new(path))?;
        println!("wrote coverage tables -> {path}");
    }
    Ok(())
}

fn remote_slugs(m: &ArgMatches) -> Result<Vec<String>, CliError> {
    let mut slugs = Vec::new();
    if let Some(file) = opt(m, "regions") {
        let list = load_region_list(Path::new(file))?;
        slugs.extend(list.regions.into_iter().map(|spec| spec.slug));
    }
    for slug in m.get_many::<String>("slug").into_iter().flatten() {
        if !slug.trim().is_empty() && !slugs.iter().any(|s| s == slug.trim()) {
            slugs.push(slug.trim().to_string());
        }
    }
    if slugs.is_empty() {
        return Err(CliError::Arg(
            "--remote-base needs --regions <file> or --slug <slug>".to_string(),
        ));
    }
    Ok(slugs)
}

/// Executes `earth3d export-catalog`.
pub(crate) fn run_export_catalog(out_dir: &Path, m: &ArgMatches) -> Result<(), CliError> {
    let catalog = if let Some(url) = opt(m, "from-catalog") {
        mirror_catalog(url, out_dir)?
    } else if let Some(base) = opt(m, "remote-base") {
        let (catalog, missing) = write_remote_catalog_bundle(base, &remote_slugs(m)?, out_dir)?;
        for slug in missing {
            println!("  {slug}: no manifest.json under {base}, left out");
        }
        catalog
    } else {
        let dist = opt(m, "dist").ok_or_else(|| CliError::Arg("missing --dist".to_string()))?;
        let prefix = opt(m, "pack-prefix").unwrap_or("data");
        if let Some(trust) = opt(m, "trust-dir") {
            write_verified_catalog_bundle_blocking(
                Path::new(dist),
                out_dir,
                prefix,
                Path::new(trust),
            )?
        } else if m.get_flag("offline") {
            write_offline_catalog_bundle_blocking(Path::new(dist), out_dir, prefix)?
        } else {
            write_catalog_bundle(
                Path::new(dist),
                out_dir,
                opt(m, "base-url").unwrap_or("."),
                prefix,
            )?
        }
    };
    report(&catalog, out_dir, m)
}

/// Executes `earth3d publish-catalog`.
pub(crate) fn run_publish_catalog(out_dir: &Path, m: &ArgMatches) -> Result<(), CliError> {
    let root = opt(m, "r2-prefix").unwrap_or("earth3d").trim_matches('/');
    let cfg = store_config(m, root.to_string())
        .ok_or_else(|| CliError::Arg("missing --r2-endpoint / --r2-bucket".to_string()))?;
    let client = store_client_from_env(&cfg)?;
    let base_url = opt(m, "base-url").unwrap_or(".");
    let catalog = write_store_catalog_bundle(&client, root, out_dir, base_url)?;
    // Everything in the bundle directory is uploaded, so a --markdown path belongs outside it.
    report(&catalog, out_dir, m)?;

    let items = plan_directory_uploads(out_dir, &cfg)?;
    let prune_scopes: Vec<String> = ["data/", "styles/", "tilejson/"]
        .iter()
        .map(|dir| cfg.key(dir))
        .collect();
    if m.get_flag("dry-run") {
        print_plan(&cfg.bucket, &items, &prune_scopes);
        return Ok(());
    }
    let report = sync_to_store(&client, &items, &prune_scopes)?;
    print_sync_report(&cfg.bucket, &report);
    Ok(())
}

/// Downloads and cryptographically verifies an offline pack from a `catalog.json` URL or path.
pub(crate) fn run_download_pack(
    catalog_url: &str,
    region_id: &str,
    out_dir: &Path,
    scope: &str,
) -> Result<(), CliError> {
    let scope = match scope {
        "vector" => DownloadScope::Vector,
        "compact" => DownloadScope::Compact,
        "full" => DownloadScope::Full,
        _ => return Err(CliError::Arg(format!("unknown download scope {scope}"))),
    };
    let manifest = download_pack_blocking(catalog_url, region_id, out_dir, scope)?;
    println!(
        "verified offline pack '{}' ({} buildings, {} artifacts) -> {}",
        manifest.region_id,
        manifest.stats.building_count,
        manifest.artifacts.len(),
        out_dir.display()
    );
    Ok(())
}
