//! Publish subcommand: SHA-256 verification, IPFS deterministic CID/pinning, and upload to
//! Cloudflare R2 or any S3-compatible store.

use std::path::Path;

use clap::{Arg, ArgAction, ArgMatches, Command};
use earth3d_publish::{
    R2Config, R2UploadItem, ServeScope, StoreClient, StoreCredentials, SyncReport,
    compute_or_pin_cid, plan_r2_uploads, sync_to_store_reporting, verify_dist_manifest,
    verify_gateway_range, write_manifest_and_sidecars,
};

use earth3d_publish::region_list::RESERVED_SLUGS;

use crate::error::CliError;

/// `earth3d publish` definition.
/// Uploads between two progress lines: a publish of tens of thousands of objects runs for
/// many minutes, and a job that ends early should show how far it got.
const PROGRESS_EVERY: usize = 2000;

pub(crate) fn cmd_publish_def() -> Command {
    Command::new("publish")
        .about(
            "Verify dist, compute/pin IPFS CIDs, and upload to R2/S3 (data first, manifest.json \
             last, objects of an earlier publish that are gone removed) or copy to a site directory",
        )
        .arg(Arg::new("dist").long("dist").required(true))
        .arg(Arg::new("r2-endpoint").long("r2-endpoint"))
        .arg(Arg::new("r2-bucket").long("r2-bucket"))
        .arg(
            Arg::new("r2-prefix")
                .long("r2-prefix")
                .default_value("earth3d")
                .help("Key prefix the region directory is created under"),
        )
        .arg(
            Arg::new("serve")
                .long("serve")
                .default_value("full")
                .value_parser(["full", "streaming", "vector"])
                .help("Files published: everything; without the .3tz, ML export and viewer page; or the vector tile archive and manifest only"),
        )
        .arg(
            Arg::new("keep-orphans")
                .long("keep-orphans")
                .action(ArgAction::SetTrue)
                .help("Leave objects under the region prefix that this publish does not contain"),
        )
        .arg(
            Arg::new("copy-to")
                .long("copy-to")
                .value_name("DIR")
                .help("Copy the published files into this directory (a static site's data/<slug>)"),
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

/// The store named by `--r2-endpoint` / `--r2-bucket`, with `prefix` as its key prefix.
pub(crate) fn store_config(m: &ArgMatches, prefix: String) -> Option<R2Config> {
    let endpoint = m.get_one::<String>("r2-endpoint")?;
    let bucket = m.get_one::<String>("r2-bucket")?;
    Some(R2Config {
        endpoint: endpoint.clone(),
        bucket: bucket.clone(),
        prefix,
        region: "auto".to_string(),
    })
}

/// Signed client for `cfg` with the key pair from `R2_ACCESS_KEY_ID` / `R2_SECRET_ACCESS_KEY`,
/// the only place the CLI reads them.
pub(crate) fn store_client_from_env(cfg: &R2Config) -> Result<StoreClient, CliError> {
    let var = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| CliError::Arg(format!("{name} env var required to reach the store")))
    };
    let credentials =
        StoreCredentials::new(&var("R2_ACCESS_KEY_ID")?, &var("R2_SECRET_ACCESS_KEY")?);
    Ok(StoreClient::new(cfg, credentials)?)
}

pub(crate) fn print_plan(bucket: &str, items: &[R2UploadItem], prune_scopes: &[String]) {
    println!("R2 dry-run upload plan ({} objects):", items.len());
    for item in items {
        println!(
            "  PUT s3://{bucket}/{} ({} bytes, {}, cache='{}')",
            item.key, item.size_bytes, item.content_type, item.cache_control
        );
    }
    for scope in prune_scopes {
        println!("  then DELETE every other object under s3://{bucket}/{scope}");
    }
}

pub(crate) fn print_sync_report(bucket: &str, report: &SyncReport) {
    println!(
        "uploaded {} objects to bucket '{bucket}', left {} unchanged, removed {} orphaned",
        report.uploaded,
        report.unchanged,
        report.deleted.len()
    );
    for key in &report.deleted {
        println!("  deleted {key}");
    }
}

fn copy_items(items: &[R2UploadItem], dest: &Path) -> Result<(), CliError> {
    for item in items {
        let target = dest.join(&item.key);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|source| CliError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        std::fs::copy(&item.local_path, &target).map_err(|source| CliError::Io {
            path: target.clone(),
            source,
        })?;
    }
    println!("copied {} files -> {}", items.len(), dest.display());
    Ok(())
}

fn pin_artifacts(
    dist_dir: &Path,
    m: &ArgMatches,
    manifest: &mut earth3d_core::RegionManifest,
) -> Result<(), CliError> {
    let ipfs_api = m.get_one::<String>("ipfs-api").map(String::as_str);
    let gateway = m.get_one::<String>("ipfs-gateway").map(String::as_str);
    let pin_ipfs = !m.get_flag("dry-run") && ipfs_api.is_some();
    for art in &mut manifest.artifacts {
        let full = dist_dir.join(&art.path);
        if let Some(cid) = compute_or_pin_cid(&full, pin_ipfs, ipfs_api)? {
            println!("  IPFS CID ({}): {cid}", art.path);
            if m.get_flag("verify")
                && let Some(gw) = gateway
            {
                verify_gateway_range(gw, &cid)?;
                println!("    verified gateway Range 206 OK");
            }
            art.ipfs_cid = Some(cid);
        }
    }
    Ok(())
}

/// Executes `earth3d publish`.
pub(crate) fn run_publish(dist_dir: &Path, m: &ArgMatches) -> Result<(), CliError> {
    let mut manifest = verify_dist_manifest(dist_dir)?;
    println!(
        "verified manifest.json for '{}' ({} artifacts, {} buildings)",
        manifest.region_id,
        manifest.artifacts.len(),
        manifest.stats.building_count
    );
    if RESERVED_SLUGS.contains(&manifest.region_id.as_str()) {
        return Err(CliError::Arg(format!(
            "region id '{}' is a directory name of the published prefix",
            manifest.region_id
        )));
    }
    pin_artifacts(dist_dir, m, &mut manifest)?;
    write_manifest_and_sidecars(dist_dir, &manifest)?;

    let scope = m
        .get_one::<String>("serve")
        .and_then(|s| ServeScope::parse(s))
        .unwrap_or_default();
    if let Some(dest) = m.get_one::<String>("copy-to") {
        let local = R2Config {
            endpoint: String::new(),
            bucket: String::new(),
            prefix: String::new(),
            region: String::new(),
        };
        copy_items(
            &plan_r2_uploads(dist_dir, &manifest, &local, scope),
            Path::new(dest),
        )?;
    }

    let root = m
        .get_one::<String>("r2-prefix")
        .map_or("earth3d", String::as_str)
        .trim_matches('/');
    let region_prefix = if root.is_empty() {
        manifest.region_id.clone()
    } else {
        format!("{root}/{}", manifest.region_id)
    };
    let Some(cfg) = store_config(m, region_prefix) else {
        return Ok(());
    };
    let items = plan_r2_uploads(dist_dir, &manifest, &cfg, scope);
    let prune_scopes = if m.get_flag("keep-orphans") {
        Vec::new()
    } else {
        vec![format!("{}/", cfg.prefix)]
    };
    if m.get_flag("dry-run") {
        print_plan(&cfg.bucket, &items, &prune_scopes);
        return Ok(());
    }
    let total = items.len();
    let on_upload = |done: usize| {
        if done.is_multiple_of(PROGRESS_EVERY) {
            println!("uploaded {done} of {total} objects");
        }
    };
    let client = store_client_from_env(&cfg)?;
    let report = sync_to_store_reporting(&client, &items, &prune_scopes, &on_upload)?;
    print_sync_report(&cfg.bucket, &report);
    if let Ok(base) = std::env::var("R2_PUBLIC_BASE_URL")
        && !base.trim().is_empty()
    {
        let b = base.trim().trim_end_matches('/');
        let p = &cfg.prefix;
        for item in &items {
            if let Some(rel) = item.key.strip_prefix(&format!("{p}/"))
                && !rel.starts_with("3dtiles/tiles/")
            {
                println!("  public: {b}/{p}/{rel}");
            }
        }
    }
    Ok(())
}
