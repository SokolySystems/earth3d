//! CLI handlers for `export-catalog` (S3/R2 pack index + globe GeoJSON/style) and `download-pack`.

use std::path::Path;

use earth3d_publish::{download_and_verify_pack, write_catalog_bundle};

use crate::error::CliError;

/// Generates `data/catalog.json`, `data/coverage_regions.geojson`, and `styles/coverage_globe.json`.
pub(crate) fn run_export_catalog(
    dist_dir: &Path,
    out_dir: &Path,
    base_url: &str,
    pack_prefix: &str,
) -> Result<(), CliError> {
    let catalog = write_catalog_bundle(dist_dir, out_dir, base_url, pack_prefix)?;
    let downloadable = catalog.entries.iter().filter(|e| e.downloadable).count();
    println!(
        "exported catalog ({} regions, {} built/downloadable) -> {}/data/catalog.json",
        catalog.entries.len(),
        downloadable,
        out_dir.display()
    );
    Ok(())
}

/// Downloads and cryptographically verifies an offline pack from a `catalog.json` URL or path.
pub(crate) fn run_download_pack(
    catalog_url: &str,
    region_id: &str,
    out_dir: &Path,
) -> Result<(), CliError> {
    let manifest = download_and_verify_pack(catalog_url, region_id, out_dir)?;
    println!(
        "verified offline pack '{}' ({} buildings, {} artifacts) -> {}",
        manifest.region_id,
        manifest.stats.building_count,
        manifest.artifacts.len(),
        out_dir.display()
    );
    Ok(())
}
