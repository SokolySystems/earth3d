//! Publish subcommand: SHA-256 verification, IPFS deterministic CID/pinning, and Cloudflare R2 upload.

use std::path::Path;

use earth3d_publish::{
    R2Config, compute_or_pin_cid, plan_r2_uploads, upload_to_r2, verify_dist_manifest,
    verify_gateway_range, write_manifest_and_sidecars,
};

use crate::error::CliError;

/// Executes `earth3d publish`.
#[allow(clippy::too_many_arguments)]
pub fn run_publish(
    dist_dir: &Path,
    r2_endpoint: Option<&str>,
    r2_bucket: Option<&str>,
    r2_prefix: &str,
    ipfs_api: Option<&str>,
    ipfs_gateway: Option<&str>,
    dry_run: bool,
    verify: bool,
) -> Result<(), CliError> {
    let mut manifest = verify_dist_manifest(dist_dir)?;
    println!(
        "verified manifest.json for '{}' ({} artifacts, {} buildings)",
        manifest.region_id,
        manifest.artifacts.len(),
        manifest.stats.building_count
    );

    let pin_ipfs = !dry_run && ipfs_api.is_some();
    for art in &mut manifest.artifacts {
        let full = dist_dir.join(&art.path);
        if let Some(cid) = compute_or_pin_cid(&full, pin_ipfs, ipfs_api)? {
            println!("  IPFS CID ({}): {cid}", art.path);
            if verify && let Some(gw) = ipfs_gateway {
                verify_gateway_range(gw, &cid)?;
                println!("    verified gateway Range 206 OK");
            }
            art.ipfs_cid = Some(cid);
        }
    }
    let _manifest_path = write_manifest_and_sidecars(dist_dir, &manifest)?;

    if let (Some(endpoint), Some(bucket)) = (r2_endpoint, r2_bucket) {
        let cfg = R2Config {
            endpoint: endpoint.to_string(),
            bucket: bucket.to_string(),
            prefix: format!("{}/{}", r2_prefix.trim_end_matches('/'), manifest.region_id),
            region: "auto".to_string(),
        };
        let items = plan_r2_uploads(dist_dir, &manifest, &cfg);
        if dry_run {
            println!("R2 dry-run upload plan ({} objects):", items.len());
            for item in &items {
                println!(
                    "  PUT s3://{}/{} ({} bytes, {}, cache='{}')",
                    cfg.bucket, item.key, item.size_bytes, item.content_type, item.cache_control
                );
            }
        } else {
            let access = std::env::var("R2_ACCESS_KEY_ID").map_err(|_| {
                CliError::Arg("R2_ACCESS_KEY_ID env var required for non-dry-run R2 upload".into())
            })?;
            let secret = std::env::var("R2_SECRET_ACCESS_KEY").map_err(|_| {
                CliError::Arg(
                    "R2_SECRET_ACCESS_KEY env var required for non-dry-run R2 upload".into(),
                )
            })?;
            let count = upload_to_r2(&items, &cfg, &access, &secret)?;
            println!("uploaded {count} objects to R2 bucket '{}'", cfg.bucket);
            if let Ok(base) = std::env::var("R2_PUBLIC_BASE_URL")
                && !base.trim().is_empty()
            {
                let b = base.trim_end_matches('/');
                let p = cfg.prefix.trim_matches('/');
                println!("  public viewer:   {b}/{p}/viewer.html");
                println!("  public pmtiles:  {b}/{p}/buildings.pmtiles");
                println!("  public 3dtiles:  {b}/{p}/3dtiles/tileset.json");
                println!("  public manifest: {b}/{p}/manifest.json");
            }
        }
    }
    Ok(())
}
