//! Vector tile archive of a region build, and the viewer hints and network counts its manifest
//! records.

use std::path::Path;

use earth3d_core::road::polyline_length_m;
use earth3d_core::viewer::PresetFeatures;
use earth3d_core::{BuildingRecord, GeoBbox, NetworkStats, ViewerHints, build_viewer_hints};
use earth3d_ingest::PortionKind;
use earth3d_pack::{
    MeshTilesConfig, PmtilesBuildConfig, PmtilesBuildStats, TunnelWay, VectorOverlays,
    mesh_tiles::{
        MeshTileBudget, build_mesh_archive_with_budget_blocking, build_mesh_archive_with_lights,
    },
    pmtiles_out::build_pmtiles_archive_with_lights,
};

use super::overlays::RegionOverlays;
use crate::error::CliError;

impl RegionOverlays {
    /// Tunnelled portions of the transport network as vector tile centrelines.
    fn tunnel_ways(&self) -> Vec<TunnelWay> {
        self.flagged
            .iter()
            .filter(|portion| portion.kind == PortionKind::Tunnel)
            .map(|portion| TunnelWay {
                name: portion.name.clone(),
                class: portion.class,
                width_m: portion.width_m,
                lanes: portion.lanes,
                level: portion.level,
                points: portion.points.clone(),
            })
            .collect()
    }

    /// Viewer framing hints with the imagery verified for the region.
    pub(super) fn viewer_hints(&self, bbox: GeoBbox, fused: &[BuildingRecord]) -> ViewerHints {
        ViewerHints {
            imagery: self.imagery.clone(),
            ..build_viewer_hints(
                bbox,
                fused,
                PresetFeatures {
                    bridges: &self.bridge_landmarks(),
                    waters: &self.waters,
                    streets: &self.street_lines(),
                },
            )
        }
    }

    /// Counts of the non-building features the build emitted.
    pub(super) fn network_stats(&self) -> NetworkStats {
        let (mut carriageway_m, mut tagged_m) = (0.0_f64, 0.0_f64);
        for road in self.roads.iter().filter(|r| r.class.is_carriageway()) {
            let len = polyline_length_m(&road.points);
            carriageway_m += len;
            if road.lanes.is_tagged() {
                tagged_m += len;
            }
        }
        let km = |m: f64| (m / 10.0).round() / 100.0;
        NetworkStats {
            road_segment_count: self.roads.len(),
            carriageway_km: km(carriageway_m),
            lane_tagged_km: km(tagged_m),
            bridge_count: self.bridges.len(),
            tunnel_portal_count: self.tunnels.len(),
            tunnel_way_count: self
                .flagged
                .iter()
                .filter(|p| p.kind == PortionKind::Tunnel)
                .count(),
            water_polygon_count: self.waters.len(),
            tree_count: self.trees.len(),
        }
    }
}

/// Writes `buildings.pmtiles` with the buildings and every overlay layer of the region.
pub(super) fn build_region_pmtiles(
    (region_id, attribution): (&str, &str),
    bbox: GeoBbox,
    zoom: (u8, u8),
    fused: &[BuildingRecord],
    overlays: &RegionOverlays,
    out_path: &Path,
) -> Result<PmtilesBuildStats, CliError> {
    let cfg = PmtilesBuildConfig {
        min_zoom: zoom.0,
        max_zoom: zoom.1,
        title: format!("earth3d {region_id}"),
        attribution: attribution.to_string(),
    };
    let tunnels = overlays.tunnel_ways();
    let layers = VectorOverlays {
        roads: &overlays.roads,
        waters: &overlays.waters,
        bridges: &overlays.bridges,
        tunnels: &tunnels,
        portals: &overlays.tunnels,
        trees: &overlays.trees,
    };
    Ok(build_pmtiles_archive_with_lights(
        fused,
        &layers,
        &overlays.lights,
        bbox,
        &cfg,
        out_path,
    )?)
}

/// File name of a region's archive of building mesh tiles.
pub(super) const MESH_ARCHIVE: &str = "landmarks.pmtiles";

/// Writes the region's tile archives: the vector tiles of every layer and, when `meshes` is
/// set, the buildings as MLT v2 mesh tiles for a map engine that draws roofs and solids
/// rather than extruded footprints.
pub(super) fn build_region_archives(
    (region_id, attribution): (&str, &str),
    bbox: GeoBbox,
    zoom: (u8, u8),
    (fused, overlays): (&[BuildingRecord], &RegionOverlays),
    (out_dir, meshes): (&Path, super::MeshOutput),
) -> Result<(PmtilesBuildStats, Option<PmtilesBuildStats>), CliError> {
    let vector = build_region_pmtiles(
        (region_id, attribution),
        bbox,
        zoom,
        fused,
        overlays,
        &out_dir.join("buildings.pmtiles"),
    )?;
    if matches!(meshes, super::MeshOutput::Off) {
        return Ok((vector, None));
    }
    let cfg = MeshTilesConfig::new(
        format!("earth3d {region_id} building meshes"),
        attribution.to_string(),
    );
    let path = out_dir.join(MESH_ARCHIVE);
    let meshes = if matches!(meshes, super::MeshOutput::Skyline) {
        earth3d_pack::mesh_tiles::build_skyline_archive_blocking(
            fused,
            &overlays.lights,
            bbox,
            &cfg,
            &path,
        )?
    } else if matches!(meshes, super::MeshOutput::Refined) {
        build_mesh_archive_with_budget_blocking(
            fused,
            &overlays.lights,
            bbox,
            &cfg,
            MeshTileBudget::default(),
            &path,
        )?
    } else {
        build_mesh_archive_with_lights(fused, &overlays.lights, bbox, &cfg, &path)?
    };
    Ok((vector, Some(meshes)))
}
