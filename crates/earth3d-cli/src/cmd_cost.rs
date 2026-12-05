//! `estimate-cost` subcommand: monthly object-storage cost of a built region and of larger
//! areas at the same data density.

use std::path::Path;

use clap::{Arg, ArgMatches, Command};
use earth3d_publish::{
    CostEstimate, R2Config, StoragePricing, UsageAssumptions, bounds_area_km2,
    estimate_monthly_cost, monthly_usd, plan_r2_uploads, verify_dist_manifest,
};

use crate::error::CliError;

const BYTES_PER_GB: f64 = 1_000_000_000.0;
/// Areas (km²) the region's density is projected onto.
const SCOPES_KM2: [f64; 4] = [100.0, 1_000.0, 10_000.0, 100_000.0];

/// Clap definition of `earth3d estimate-cost`.
pub fn cmd_estimate_cost_def() -> Command {
    let num = |name: &'static str, default: &'static str, help: &'static str| {
        Arg::new(name).long(name).default_value(default).help(help)
    };
    Command::new("estimate-cost")
        .about("Estimate monthly object-storage cost of a built region (Cloudflare R2 list prices)")
        .arg(Arg::new("dist").long("dist").required(true))
        .arg(num("monthly-views", "10000", "Viewer sessions per month"))
        .arg(num(
            "objects-per-view",
            "150",
            "Objects one session fetches",
        ))
        .arg(num("publishes-per-month", "1", "Full re-uploads per month"))
        .arg(num("storage-usd-per-gb-month", "0.015", "Storage price"))
        .arg(num(
            "write-usd-per-million",
            "4.50",
            "Write/list request price",
        ))
        .arg(num("read-usd-per-million", "0.36", "Read request price"))
}

fn f64_arg(m: &ArgMatches, key: &str) -> Result<f64, CliError> {
    let raw = m
        .get_one::<String>(key)
        .ok_or_else(|| CliError::Arg(format!("missing --{key}")))?;
    raw.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or_else(|| {
            CliError::Arg(format!(
                "--{key} must be a non-negative number, got '{raw}'"
            ))
        })
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / BYTES_PER_GB
}

fn print_region(est: &CostEstimate, pricing: &StoragePricing) {
    println!(
        "  {:<28} {:>8} {:>10} {:>12}",
        "category", "objects", "GB", "USD/month"
    );
    for c in &est.categories {
        println!(
            "  {:<28} {:>8} {:>10.3} {:>12.4}",
            c.category.label(),
            c.objects,
            gb(c.bytes),
            gb(c.bytes) * pricing.storage_usd_per_gb_month
        );
    }
    println!(
        "  {:<28} {:>8} {:>10.3} {:>12.4}",
        "storage total",
        est.objects,
        gb(est.bytes),
        est.storage_usd
    );
    println!(
        "  writes {:.0}/month = ${:.4}; reads {:.0}/month = ${:.4}; egress free",
        est.writes_per_month, est.write_usd, est.reads_per_month, est.read_usd
    );
    println!(
        "  monthly total: ${:.4} at list price, ${:.4} if this is the account's only use of the free tier",
        est.list_usd, est.after_free_tier_usd
    );
}

fn print_scopes(est: &CostEstimate, area_km2: f64, pricing: &StoragePricing) {
    println!(
        "projection at this region's density (storage and one publish per month; reads scale with traffic, not area):"
    );
    println!(
        "  {:>10} {:>12} {:>12} {:>14} {:>16}",
        "km2", "objects", "GB", "USD/month", "after free tier"
    );
    for scope in SCOPES_KM2 {
        let k = scope / area_km2;
        let (list, free) = monthly_usd(pricing, gb(est.bytes) * k, est.objects as f64 * k, 0.0);
        println!(
            "  {:>10.0} {:>12.0} {:>12.1} {:>14.2} {:>16.2}",
            scope,
            est.objects as f64 * k,
            gb(est.bytes) * k,
            list,
            free
        );
    }
}

/// Executes `earth3d estimate-cost`.
pub fn run_estimate_cost(dist_dir: &Path, m: &ArgMatches) -> Result<(), CliError> {
    let manifest = verify_dist_manifest(dist_dir)?;
    let pricing = StoragePricing {
        storage_usd_per_gb_month: f64_arg(m, "storage-usd-per-gb-month")?,
        write_usd_per_million: f64_arg(m, "write-usd-per-million")?,
        read_usd_per_million: f64_arg(m, "read-usd-per-million")?,
        ..StoragePricing::cloudflare_r2_standard()
    };
    let usage = UsageAssumptions {
        monthly_views: f64_arg(m, "monthly-views")?,
        objects_per_view: f64_arg(m, "objects-per-view")?,
        publishes_per_month: f64_arg(m, "publishes-per-month")?,
    };
    let cfg = R2Config {
        endpoint: String::new(),
        bucket: String::new(),
        prefix: manifest.region_id.clone(),
        region: "auto".to_string(),
    };
    let items = plan_r2_uploads(dist_dir, &manifest, &cfg, earth3d_publish::ServeScope::Full);
    let est = estimate_monthly_cost(&items, &pricing, &usage);
    let area_km2 = bounds_area_km2(manifest.bounds);
    let buildings = manifest.stats.building_count;
    println!(
        "storage cost estimate for '{}': {:.1} km2, {} buildings, {:.1} MB per km2",
        manifest.region_id,
        area_km2,
        buildings,
        est.bytes as f64 / 1_000_000.0 / area_km2.max(1e-9)
    );
    println!(
        "prices: ${}/GB-month storage, ${}/M writes, ${}/M reads; free tier {} GB, {:.0} M writes, {:.0} M reads per month",
        pricing.storage_usd_per_gb_month,
        pricing.write_usd_per_million,
        pricing.read_usd_per_million,
        pricing.free_storage_gb,
        pricing.free_writes / 1e6,
        pricing.free_reads / 1e6
    );
    print_region(&est, &pricing);
    if area_km2 > 0.0 {
        print_scopes(&est, area_km2, &pricing);
    }
    Ok(())
}
