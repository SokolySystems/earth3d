//! Build subcommands: `build-pmtiles`, `build-3dtiles`, `build-ml`, and `build-region`.

mod city_model;
mod filters;
pub(crate) mod ground;
mod lane_report;
mod lights;
mod manifest;
mod overlays;
mod roads;
mod vector;

use std::path::Path;

use earth3d_core::{GeoBbox, SourceProvenance};
use earth3d_geom::{apply_airport_clearance, clearance::load_exclusions_geojson, fuse_buildings};
use earth3d_ingest::load_dataset;
use earth3d_pack::{
    OverlayLayers, PmtilesBuildConfig, Tiles3dBuildConfig, build_3dtiles_bundle,
    build_3dtiles_bundle_layers, build_pmtiles_archive, export_ml_ground_truth,
};
use earth3d_publish::write_manifest_and_sidecars;

use crate::cmd_ingest::{ingest_into_dataset, resolve_region};
use crate::error::CliError;
use crate::viewer::write_viewer_html;
pub(crate) use city_model::adopts_role as adopts_city_model_role;
use city_model::{CityModelLayers, fetch_city_model_layers};
use filters::{
    apply_region_filters, enrich_region_rasters, parse_optional_bbox, resolve_clip_ring,
};
use manifest::{ManifestInputs, attribution_for, build_region_manifest};
use overlays::{RegionOverlays, fetch_region_overlays, overture_runway_exclusions};
use vector::build_region_archives;

#[derive(Debug, Clone, Copy)]
pub(crate) enum MeshOutput {
    Off,
    Fixed,
    Refined,
    Skyline,
}

impl MeshOutput {
    pub(crate) fn from_flags(m: &clap::ArgMatches, enabled: bool) -> Self {
        if m.get_flag("mesh-skyline") {
            Self::Skyline
        } else if m.get_flag("refine-mesh-tiles") {
            Self::Refined
        } else if enabled || m.get_flag("building-meshes") {
            Self::Fixed
        } else {
            Self::Off
        }
    }
}

/// Builds a `PMTiles` archive from an ingested dataset directory.
pub fn run_build_pmtiles(
    in_dir: &Path,
    out_path: &Path,
    min_zoom: u8,
    max_zoom: u8,
) -> Result<(), CliError> {
    let ds = load_dataset(in_dir)?;
    let (fused, _) = fuse_buildings(ds.buildings);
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
    let (fused, _) = fuse_buildings(ds.buildings);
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
    let (fused, _) = fuse_buildings(ds.buildings);
    let (count, size, sha) = export_ml_ground_truth(&fused, out_path)?;
    println!(
        "exported {count} ML rows to {} ({size} bytes, sha256={sha})",
        out_path.display()
    );
    Ok(())
}

/// Arguments of `earth3d build-region`.
#[derive(Clone, Debug)]
pub struct RegionBuildArgs<'a> {
    /// `--region` preset slug.
    pub region: Option<&'a str>,
    /// `--bbox` CSV.
    pub bbox: Option<&'a str>,
    /// `--slug` naming a `--bbox` build.
    pub slug: Option<&'a str>,
    /// `--sources` CSV.
    pub sources_csv: &'a str,
    /// HTTP / Parquet cache directory.
    pub cache_dir: &'a Path,
    /// Output directory.
    pub out_dir: &'a Path,
    /// `PMTiles` zoom range.
    pub zoom: (u8, u8),
    /// Optional runway exclusion GeoJSON.
    pub exclusions_path: Option<&'a Path>,
    /// Optional `--exclude-bbox` CSV.
    pub exclude_bbox_csv: Option<&'a str>,
    /// Minimum building height kept.
    pub min_height_m: f32,
    /// `--clip-polygon` slug or GeoJSON path.
    pub clip_polygon: Option<&'a str>,
    /// MLT v2 mesh archive selection.
    pub building_meshes: MeshOutput,
    /// Include deployable offline elevation and orthophoto layers.
    pub usgs_ground: bool,
    /// Reproject the high-detail DEM from USGS 3DEP during packaging.
    pub usgs_3dep: bool,
    /// Local CityJSON / CityJSONSeq LoD2 files fused at their own source tier.
    pub cityjson: &'a [std::path::PathBuf],
    /// Local CityGML LoD2 files fused at their own source tier.
    pub citygml: &'a [std::path::PathBuf],
}

/// Executes the full end-to-end region build pipeline.
pub fn run_build_region(args: &RegionBuildArgs<'_>) -> Result<(), CliError> {
    let (region_id, resolved_bbox) = resolve_region(args.region, args.bbox, args.slug)?;
    let ground = ground::plan(resolved_bbox, args.usgs_ground)?;
    let exclude_box = parse_optional_bbox(args.exclude_bbox_csv)?;
    let clip_ring = resolve_clip_ring(args.clip_polygon)?;
    let mut dataset = ingest_into_dataset(
        &region_id,
        resolved_bbox,
        args.sources_csv,
        args.cityjson,
        args.citygml,
        &[],
        args.cache_dir,
    )?;

    let (mut fused, fusion_report) = fuse_buildings(std::mem::take(&mut dataset.buildings));
    println!(
        "fused {} -> {} buildings (suppressed {} multi-part parents, merged {} municipal, \
         dropped {} footprints covered by LoD2)",
        fusion_report.input_count,
        fusion_report.output_count,
        fusion_report.suppressed_parents,
        fusion_report.municipal_merged,
        fusion_report.lod2_covered
    );
    apply_region_filters(
        &mut fused,
        exclude_box,
        args.min_height_m,
        clip_ring.as_deref(),
    );

    let exclusions = match args.exclusions_path {
        Some(p) => load_exclusions_geojson(p)?,
        None => overture_runway_exclusions(args, resolved_bbox, &mut dataset.sources)?,
    };
    let airport_clipped = apply_airport_clearance(&mut fused, &exclusions);
    println!("airport clearance removed/clipped {airport_clipped} encroaching footprints");
    let mut overlays = fetch_region_overlays(
        args.sources_csv,
        args.cache_dir,
        resolved_bbox,
        clip_ring.as_deref(),
        &exclusions,
        &mut fused,
        &mut dataset.sources,
    )?;
    let city_model = fetch_city_model_layers(
        args.sources_csv,
        args.cache_dir,
        resolved_bbox,
        args.out_dir,
        &fused,
    )?;
    city_model.drop_trees(&mut overlays.trees);
    dataset
        .sources
        .extend(city_model.provenance.iter().cloned());
    enrich_region_rasters(
        args.sources_csv,
        args.cache_dir,
        &overlays.imagery,
        &mut fused,
        &mut dataset.sources,
    )?;
    let extent = RegionExtent {
        ground,
        id: &region_id,
        bbox: resolved_bbox,
        clip_ring: clip_ring.as_deref(),
    };
    compile_region_artifacts(
        &extent,
        dataset.sources,
        &fused,
        (&overlays, &city_model),
        airport_clipped,
        args,
    )
}

/// Identity and outline of the region being built.
struct RegionExtent<'a> {
    ground: ground::GroundPlan,
    id: &'a str,
    bbox: GeoBbox,
    clip_ring: Option<&'a [(f64, f64)]>,
}

impl RegionExtent<'_> {
    fn water_grid(&self) -> (usize, usize) {
        if self.bbox.max_lat - self.bbox.min_lat > 0.06 {
            (2, 4)
        } else {
            (2, 2)
        }
    }
}

fn compile_region_artifacts(
    region: &RegionExtent<'_>,
    sources: Vec<SourceProvenance>,
    fused: &[earth3d_core::BuildingRecord],
    (overlays, city_model): (&RegionOverlays, &CityModelLayers),
    airport_clipped: usize,
    args: &RegionBuildArgs<'_>,
) -> Result<(), CliError> {
    let (region_id, resolved_bbox, out_dir) = (region.id, region.bbox, args.out_dir);
    let mut viewer = overlays.viewer_hints(resolved_bbox, fused);
    city_model.apply_to_hints(&mut viewer);
    let (pm_stats, mesh_stats) = build_region_archives(
        (region_id, &attribution_for(&sources, &viewer)),
        resolved_bbox,
        args.zoom,
        (fused, overlays),
        (out_dir, args.building_meshes),
    )?;
    // The vector tiles, the ground truth and the counts keep every generated feature; only
    // the 3D scene leaves out what a published model shows instead.
    let drawn_buildings = city_model.buildings_to_draw(fused);
    let drawn_bridges = city_model.bridges_to_draw(&overlays.bridges);
    let layers = if city_model.is_whole_scene() {
        OverlayLayers::default()
    } else {
        OverlayLayers {
            bridges: &drawn_bridges,
            tunnels: &overlays.tunnels,
            waters: &overlays.waters,
            water_grid: region.water_grid(),
            roads: &overlays.roads,
            ..OverlayLayers::default()
        }
    };
    let tz_stats = build_3dtiles_bundle_layers(
        &drawn_buildings,
        &layers,
        resolved_bbox,
        &Tiles3dBuildConfig::default(),
        &out_dir.join("3dtiles"),
        &out_dir.join("buildings.3tz"),
    )?;
    overlays.write_trees_json(out_dir)?;
    let (_, ml_size, ml_sha) =
        export_ml_ground_truth(fused, &out_dir.join("ml_ground_truth.jsonl"))?;

    let mut manifest = build_region_manifest(ManifestInputs {
        region_id,
        bbox: resolved_bbox,
        footprint: region.clip_ring.unwrap_or_default(),
        sources,
        fused,
        airport_clipped,
        network: overlays.network_stats(),
        pm_stats: &pm_stats,
        mesh_stats: mesh_stats.as_ref(),
        tz_stats: &tz_stats,
        ml_size,
        ml_sha,
        viewer,
    });
    region
        .ground
        .append_blocking(args, &mut manifest, resolved_bbox)?;
    let manifest_path = write_manifest_and_sidecars(out_dir, &manifest)?;
    write_viewer_html(out_dir, &manifest)?;
    println!(
        "region '{region_id}' ready: {} buildings (max {:.1}m), {} road ribbons, {} PMTiles, {} 3D Tiles GLBs -> {}",
        fused.len(),
        manifest.stats.max_height_m,
        overlays.roads.len(),
        pm_stats.tile_count,
        tz_stats.glb_count,
        manifest_path.display()
    );
    Ok(())
}
