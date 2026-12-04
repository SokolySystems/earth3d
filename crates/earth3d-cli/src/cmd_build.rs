//! Build subcommands: `build-pmtiles`, `build-3dtiles`, `build-ml`, and `build-region`.

mod filters;

use std::path::Path;

use earth3d_core::{
    ArtifactKind, ArtifactRecord, BridgeSpec, RegionManifest, RegionStats, SourceProvenance,
    TunnelPortalSpec, WaterPolygon,
};
use earth3d_geom::{
    apply_airport_clearance, clearance::load_exclusions_geojson, fuse_buildings,
    nyc_metro_runway_exclusions,
};
use earth3d_ingest::{TreeTuple, load_dataset};
use earth3d_pack::{
    PmtilesBuildConfig, Tiles3dBuildConfig, build_3dtiles_bundle,
    build_3dtiles_bundle_with_tunnels, build_pmtiles_archive, export_ml_ground_truth,
};
use earth3d_publish::write_manifest_and_sidecars;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::cmd_ingest::{ingest_into_dataset, resolve_region};
use crate::error::CliError;
use crate::viewer::write_viewer_html;
use filters::{
    apply_region_filters, enrich_region_rasters, maybe_fetch_bridges, maybe_fetch_trees,
    maybe_fetch_water, parse_optional_bbox, resolve_clip_ring,
};

/// Builds a `PMTiles` archive from an ingested dataset directory.
pub fn run_build_pmtiles(
    in_dir: &Path,
    out_path: &Path,
    min_zoom: u8,
    max_zoom: u8,
) -> Result<(), CliError> {
    let ds = load_dataset(in_dir)?;
    let (mut fused, _) = fuse_buildings(ds.buildings);
    let _ = apply_airport_clearance(&mut fused, &nyc_metro_runway_exclusions());
    let cfg = PmtilesBuildConfig {
        min_zoom,
        max_zoom,
        ..PmtilesBuildConfig::default()
    };
    let stats = build_pmtiles_archive(&fused, ds.bbox, &cfg, out_path)?;
    println!(
        "built {} ({} tiles, {} bytes, sha256={})",
        out_path.display(),
        stats.tile_count,
        stats.size_bytes,
        stats.sha256_hex
    );
    Ok(())
}

/// Builds an OGC 3D Tiles 1.1 exploded directory and `.3tz` archive.
pub fn run_build_3dtiles(
    in_dir: &Path,
    out_tz: &Path,
    tileset_dir: Option<&Path>,
    max_per_tile: usize,
) -> Result<(), CliError> {
    let ds = load_dataset(in_dir)?;
    let (mut fused, _) = fuse_buildings(ds.buildings);
    let _ = apply_airport_clearance(&mut fused, &nyc_metro_runway_exclusions());
    let default_dir = out_tz.with_extension("3dtiles");
    let exploded = tileset_dir.unwrap_or(&default_dir);
    let cfg = Tiles3dBuildConfig {
        max_buildings_per_tile: max_per_tile,
        ..Tiles3dBuildConfig::default()
    };
    let stats = build_3dtiles_bundle(&fused, ds.bbox, &cfg, exploded, out_tz)?;
    println!(
        "built {} ({} .glb tiles, {} bytes, sha256={})",
        out_tz.display(),
        stats.glb_count,
        stats.tz_size_bytes,
        stats.tz_sha256_hex
    );
    Ok(())
}

/// Exports structured ML ground truth JSONL from an ingested dataset directory.
pub fn run_build_ml(in_dir: &Path, out_path: &Path) -> Result<(), CliError> {
    let ds = load_dataset(in_dir)?;
    let (mut fused, _) = fuse_buildings(ds.buildings);
    let _ = apply_airport_clearance(&mut fused, &nyc_metro_runway_exclusions());
    let (count, size, sha) = export_ml_ground_truth(&fused, out_path)?;
    println!(
        "exported {count} ML rows to {} ({size} bytes, sha256={sha})",
        out_path.display()
    );
    Ok(())
}

/// Executes the full end-to-end region build pipeline.
#[allow(clippy::too_many_arguments)]
pub fn run_build_region(
    region: Option<&str>,
    bbox: Option<&str>,
    sources_csv: &str,
    cache_dir: &Path,
    out_dir: &Path,
    min_zoom: u8,
    max_zoom: u8,
    exclusions_path: Option<&Path>,
    exclude_bbox_csv: Option<&str>,
    min_height_m: f32,
    clip_polygon_arg: Option<&str>,
) -> Result<(), CliError> {
    let (region_id, resolved_bbox) = resolve_region(region, bbox)?;
    let exclude_box = parse_optional_bbox(exclude_bbox_csv)?;
    let clip_ring = resolve_clip_ring(clip_polygon_arg)?;
    let mut dataset = ingest_into_dataset(
        &region_id,
        resolved_bbox,
        sources_csv,
        &[],
        &[],
        &[],
        cache_dir,
    )?;

    let (mut fused, fusion_report) = fuse_buildings(std::mem::take(&mut dataset.buildings));
    println!(
        "fused {} -> {} buildings (suppressed {} multi-part parents, merged {} municipal)",
        fusion_report.input_count,
        fusion_report.output_count,
        fusion_report.suppressed_parents,
        fusion_report.municipal_merged
    );
    apply_region_filters(&mut fused, exclude_box, min_height_m, clip_ring.as_deref());

    let exclusions = match exclusions_path {
        Some(p) => load_exclusions_geojson(p)?,
        None => nyc_metro_runway_exclusions(),
    };
    let airport_clipped = apply_airport_clearance(&mut fused, &exclusions);
    println!("airport clearance removed/clipped {airport_clipped} encroaching footprints");

    let bridges = maybe_fetch_bridges(
        sources_csv,
        cache_dir,
        resolved_bbox,
        &mut fused,
        &mut dataset.sources,
    )?;
    let tunnels =
        filters::maybe_fetch_tunnels(sources_csv, cache_dir, resolved_bbox, &mut dataset.sources)?;
    let waters = maybe_fetch_water(sources_csv, cache_dir, resolved_bbox, &mut dataset.sources)?;
    let trees = maybe_fetch_trees(
        sources_csv,
        cache_dir,
        resolved_bbox,
        &fused,
        &waters,
        &mut dataset.sources,
    )?;

    enrich_region_rasters(sources_csv, cache_dir, &mut fused, &mut dataset.sources)?;
    compile_region_artifacts(
        &region_id,
        resolved_bbox,
        dataset.sources,
        &fused,
        &bridges,
        &tunnels,
        &waters,
        &trees,
        airport_clipped,
        out_dir,
        min_zoom,
        max_zoom,
    )
}

#[allow(clippy::too_many_arguments)]
fn compile_region_artifacts(
    region_id: &str,
    resolved_bbox: earth3d_core::GeoBbox,
    sources: Vec<SourceProvenance>,
    fused: &[earth3d_core::BuildingRecord],
    bridges: &[BridgeSpec],
    tunnels: &[TunnelPortalSpec],
    waters: &[WaterPolygon],
    trees: &[TreeTuple],
    airport_clipped: usize,
    out_dir: &Path,
    min_zoom: u8,
    max_zoom: u8,
) -> Result<(), CliError> {
    let max_height_m = fused.iter().map(|b| b.height_m).fold(0.0_f32, f32::max);
    let part_count = fused.iter().filter(|b| b.is_part).count();

    let pmtiles_path = out_dir.join("buildings.pmtiles");
    let pm_cfg = PmtilesBuildConfig {
        min_zoom,
        max_zoom,
        title: format!("earth3d {region_id}"),
        ..PmtilesBuildConfig::default()
    };
    let pm_stats = build_pmtiles_archive(fused, resolved_bbox, &pm_cfg, &pmtiles_path)?;
    let water_grid = if resolved_bbox.max_lat - resolved_bbox.min_lat > 0.06 {
        (2, 4)
    } else {
        (2, 2)
    };
    let tz_stats = build_3dtiles_bundle_with_tunnels(
        fused,
        bridges,
        tunnels,
        waters,
        water_grid,
        resolved_bbox,
        &Tiles3dBuildConfig::default(),
        &out_dir.join("3dtiles"),
        &out_dir.join("buildings.3tz"),
    )?;
    if !trees.is_empty() {
        let json = serde_json::to_string(trees)
            .map_err(|err| CliError::Arg(format!("trees serialize error: {err}")))?;
        std::fs::write(out_dir.join("trees.json"), json)
            .map_err(|err| CliError::Arg(format!("write trees.json: {err}")))?;
    }
    let (_, ml_size, ml_sha) =
        export_ml_ground_truth(fused, &out_dir.join("ml_ground_truth.jsonl"))?;

    let manifest = build_region_manifest(
        region_id,
        resolved_bbox,
        sources,
        fused,
        part_count,
        airport_clipped,
        max_height_m,
        &pm_stats,
        &tz_stats,
        ml_size,
        ml_sha,
    );
    let manifest_path = write_manifest_and_sidecars(out_dir, &manifest)?;
    write_viewer_html(out_dir, &manifest)?;
    println!(
        "region '{region_id}' ready: {} buildings (max {:.1}m), {} PMTiles, {} 3D Tiles GLBs -> {}",
        fused.len(),
        max_height_m,
        pm_stats.tile_count,
        tz_stats.glb_count,
        manifest_path.display()
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_region_manifest(
    region_id: &str,
    bbox: earth3d_core::GeoBbox,
    sources: Vec<SourceProvenance>,
    fused: &[earth3d_core::BuildingRecord],
    part_count: usize,
    airport_clipped: usize,
    max_height_m: f32,
    pm_stats: &earth3d_pack::PmtilesBuildStats,
    tz_stats: &earth3d_pack::Tiles3dBuildStats,
    ml_size: u64,
    ml_sha: String,
) -> RegionManifest {
    let created_utc = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "2026-12-03T00:00:00Z".to_string());
    RegionManifest {
        schema_version: 2,
        region_id: region_id.to_string(),
        created_utc,
        license: "AGPL-3.0-or-later AND ODbL-1.0".to_string(),
        attribution: "Overture Maps Foundation, OpenStreetMap contributors, NYC Open Data, USGS, Terrarium DEM".to_string(),
        bounds: [bbox.min_lon, bbox.min_lat, bbox.max_lon, bbox.max_lat],
        sources,
        artifacts: vec![
            ArtifactRecord {
                kind: ArtifactKind::Pmtiles,
                path: "buildings.pmtiles".to_string(),
                size_bytes: pm_stats.size_bytes,
                sha256_hex: pm_stats.sha256_hex.clone(),
                ipfs_cid: None,
            },
            ArtifactRecord {
                kind: ArtifactKind::Tileset3tz,
                path: "buildings.3tz".to_string(),
                size_bytes: tz_stats.tz_size_bytes,
                sha256_hex: tz_stats.tz_sha256_hex.clone(),
                ipfs_cid: None,
            },
            ArtifactRecord {
                kind: ArtifactKind::TilesetJson,
                path: "3dtiles/tileset.json".to_string(),
                size_bytes: tz_stats.tileset_size_bytes,
                sha256_hex: tz_stats.tileset_sha256_hex.clone(),
                ipfs_cid: None,
            },
            ArtifactRecord {
                kind: ArtifactKind::MlGroundTruth,
                path: "ml_ground_truth.jsonl".to_string(),
                size_bytes: ml_size,
                sha256_hex: ml_sha,
                ipfs_cid: None,
            },
        ],
        stats: RegionStats {
            building_count: fused.len(),
            building_part_count: part_count,
            airport_clipped_count: airport_clipped,
            max_height_m,
            pmtiles_tile_count: pm_stats.tile_count,
            tiles3d_glb_count: tz_stats.glb_count,
        },
    }
}
