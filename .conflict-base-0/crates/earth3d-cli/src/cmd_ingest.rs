//! Open-source geospatial ingestion subcommand implementation.

use std::path::{Path, PathBuf};

use earth3d_core::{
    BuildingRecord, GeoBbox, SourceProvenance, find_coverage_region, find_region_preset,
};
use earth3d_ingest::{
    DEFAULT_OVERTURE_STAC_URL, HttpCache, IngestedDataset, NYC_OPEN_DATA_BBOX, TerrariumDemSampler,
    citygml::CityGmlCrs, fetch_3dbag_buildings, fetch_nyc_citygml_3d, fetch_nyc_footprints,
    fetch_overture_buildings, fetch_plateau_buildings, read_citygml_file, read_cityjson_file,
    read_osm_pbf, save_dataset,
};

use crate::error::CliError;

/// Terrarium zoom every building is seated on the ground at, so buildings of different
/// sources read the same terrain.
pub const BUILDING_DEM_ZOOM: u8 = 12;

/// Deterministic region id for an unnamed `--bbox` build (~11 m precision), so different
/// areas never share an output id.
pub fn bbox_slug(b: GeoBbox) -> String {
    let coord = |v: f64, pos: char, neg: char| {
        let hemi = if v < 0.0 { neg } else { pos };
        format!("{hemi}{:.4}", v.abs()).replace('.', "p")
    };
    format!(
        "bbox-{}-{}-{}-{}",
        coord(b.min_lon, 'e', 'w'),
        coord(b.min_lat, 'n', 's'),
        coord(b.max_lon, 'e', 'w'),
        coord(b.max_lat, 'n', 's')
    )
}

/// Resolves `--region` preset or `--bbox` CSV into `(region_id, GeoBbox)`.
///
/// A `--bbox` build is named by `slug` (lowercase ASCII letters, digits and `-`) or, without
/// one, by [`bbox_slug`].
pub fn resolve_region(
    region: Option<&str>,
    bbox: Option<&str>,
    slug: Option<&str>,
) -> Result<(String, GeoBbox), CliError> {
    if let Some(slug) = region {
        if let Some(preset) = find_region_preset(slug) {
            return Ok((preset.id.to_string(), preset.bbox));
        }
        if let Some(cov) = find_coverage_region(slug) {
            return Ok((cov.id.to_string(), cov.bbox));
        }
        return Err(CliError::Arg(format!("unknown region preset '{slug}'")));
    }
    if let Some(csv) = bbox {
        let parsed = GeoBbox::parse_csv(csv)
            .ok_or_else(|| CliError::Arg(format!("invalid --bbox '{csv}'")))?;
        let id = match slug {
            Some(s) if is_valid_slug(s) => s.to_string(),
            Some(s) => {
                return Err(CliError::Arg(format!(
                    "invalid --slug '{s}' (use lowercase letters, digits and '-')"
                )));
            }
            None => bbox_slug(parsed),
        };
        return Ok((id, parsed));
    }
    Err(CliError::Arg(
        "specify either --region <preset> or --bbox <min_lon,min_lat,max_lon,max_lat>".to_string(),
    ))
}

fn is_valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Runs `earth3d ingest` and returns the loaded [`IngestedDataset`].
#[allow(clippy::too_many_arguments)]
pub fn ingest_into_dataset(
    region_id: &str,
    bbox: GeoBbox,
    sources_csv: &str,
    cityjson_files: &[PathBuf],
    citygml_files: &[PathBuf],
    osmpbf_files: &[PathBuf],
    cache_dir: &Path,
) -> Result<IngestedDataset, CliError> {
    let cache = HttpCache::new(cache_dir)?;
    let requested: Vec<&str> = sources_csv.split(',').map(str::trim).collect();
    let mut buildings: Vec<BuildingRecord> = Vec::new();
    let mut sources: Vec<SourceProvenance> = Vec::new();

    if requested.contains(&"overture") {
        let (ov, prov) = fetch_overture_buildings(&cache, DEFAULT_OVERTURE_STAC_URL, bbox)?;
        println!("ingested {} records from {}", ov.len(), prov.source);
        buildings.extend(ov);
        sources.push(prov);
    }
    if requested.contains(&"nyc-opendata") {
        let (nyc, maybe_prov) = fetch_nyc_footprints(&cache, bbox)?;
        if let Some(prov) = maybe_prov {
            println!("ingested {} records from {}", nyc.len(), prov.source);
            buildings.extend(nyc);
            sources.push(prov);
        }
    }
    if requested.contains(&"nyc-citygml") && bbox.intersects(&NYC_OPEN_DATA_BBOX) {
        let (gml, prov) = fetch_nyc_citygml_3d(&cache, bbox)?;
        println!("ingested {} records from {}", gml.len(), prov.source);
        buildings.extend(gml);
        sources.push(prov);
    }
    if requested.contains(&"3dbag") {
        let (bag, prov) = fetch_3dbag_buildings(&cache, bbox)?;
        println!("ingested {} records from {}", bag.len(), prov.source);
        buildings.extend(bag);
        sources.push(prov);
    }
    if requested.contains(&"plateau") {
        let terrain = requested
            .contains(&"dem")
            .then(|| TerrariumDemSampler::new(cache.clone(), BUILDING_DEM_ZOOM));
        let (plateau, prov) = fetch_plateau_buildings(&cache, bbox, terrain.as_ref())?;
        println!(
            "ingested {} records from {} ({})",
            plateau.len(),
            prov.source,
            prov.reference
        );
        buildings.extend(plateau);
        sources.push(prov);
    }
    append_local_files(
        bbox,
        cityjson_files,
        citygml_files,
        osmpbf_files,
        &mut buildings,
        &mut sources,
    )?;

    Ok(IngestedDataset {
        region_id: region_id.to_string(),
        bbox,
        sources,
        buildings,
    })
}

fn append_local_files(
    bbox: GeoBbox,
    cityjson_files: &[PathBuf],
    citygml_files: &[PathBuf],
    osmpbf_files: &[PathBuf],
    buildings: &mut Vec<BuildingRecord>,
    sources: &mut Vec<SourceProvenance>,
) -> Result<(), CliError> {
    for path in cityjson_files {
        let recs = read_cityjson_file(path)?;
        sources.push(SourceProvenance {
            source: "cityjson".to_string(),
            license: "Open Data / CC-BY-4.0".to_string(),
            reference: path.display().to_string(),
            feature_count: recs.len(),
        });
        buildings.extend(recs);
    }
    for path in citygml_files {
        let recs = read_citygml_file(path, CityGmlCrs::Epsg2263Feet)?;
        sources.push(SourceProvenance {
            source: "citygml".to_string(),
            license: "Municipal open data (see source file)".to_string(),
            reference: path.display().to_string(),
            feature_count: recs.len(),
        });
        buildings.extend(recs);
    }
    for path in osmpbf_files {
        let recs = read_osm_pbf(path, bbox)?;
        sources.push(SourceProvenance {
            source: "osm-pbf".to_string(),
            license: "ODbL-1.0".to_string(),
            reference: path.display().to_string(),
            feature_count: recs.len(),
        });
        buildings.extend(recs);
    }
    Ok(())
}

/// CLI handler for `earth3d ingest`.
#[allow(clippy::too_many_arguments)]
pub fn run_ingest(
    region: Option<&str>,
    bbox: Option<&str>,
    sources_csv: &str,
    cityjson_files: &[PathBuf],
    citygml_files: &[PathBuf],
    osmpbf_files: &[PathBuf],
    cache_dir: &Path,
    out_dir: &Path,
) -> Result<(), CliError> {
    let (region_id, resolved_bbox) = resolve_region(region, bbox, None)?;
    let dataset = ingest_into_dataset(
        &region_id,
        resolved_bbox,
        sources_csv,
        cityjson_files,
        citygml_files,
        osmpbf_files,
        cache_dir,
    )?;
    save_dataset(out_dir, &dataset)?;
    println!(
        "saved {} ingested records to {}",
        dataset.buildings.len(),
        out_dir.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests;
