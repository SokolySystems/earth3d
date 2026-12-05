//! CLI handlers for `export-catalog` (S3/R2 pack index + globe GeoJSON/style) and `download-pack`.

use std::path::Path;

use earth3d_publish::{download_and_verify_pack, write_catalog_bundle, write_coverage_markdown};

use crate::error::CliError;

/// Generates `data/catalog.json`, `data/coverage_regions.geojson`, `styles/coverage_globe.json`
/// and one `styles/<region>.json` per built region; with `markdown`, also the coverage tables
/// the book includes.
pub(crate) fn run_export_catalog(
    dist_dir: &Path,
    out_dir: &Path,
    (base_url, pack_prefix): (&str, &str),
    markdown: Option<&Path>,
) -> Result<(), CliError> {
    let catalog = write_catalog_bundle(dist_dir, out_dir, base_url, pack_prefix)?;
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
    if let Some(path) = markdown {
        write_coverage_markdown(&catalog, path)?;
        println!("wrote coverage tables -> {}", path.display());
    }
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
