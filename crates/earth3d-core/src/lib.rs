//! `no_std` core types, projections, bridge specs, coverage readiness, and archive schemas for `earth3d`.

#![no_std]

extern crate alloc;

pub mod archive;
pub mod bridge;
pub mod building;
pub mod coverage;
pub mod geo;
pub mod manifest;
pub mod pack_catalog;
pub mod style;
pub mod tunnel;
pub mod water;

pub use archive::{BoundingVolume, TileContent, TilesetAsset, TilesetJson, TilesetTile};
pub use bridge::{BridgeMaterial, BridgeSpec, BridgeStyle};
pub use building::{
    BuildingClass, BuildingRecord, FootprintPolygon, GeoBbox, Lod2Mesh, LonLat, MeshSurfaceKind,
    RoofShape, SourceTier,
};
pub use coverage::{CoverageRegion, GLOBAL_COVERAGE_CATALOG, ReadinessLevel, find_coverage_region};
pub use geo::{
    ENU_ORIGIN_DEFAULT_ALT_M, enu_to_ecef_matrix, geodetic_to_ecef, geodetic_to_enu,
    lon_lat_to_tile_local, lon_lat_to_tile_xy, ny_long_island_ft_to_wgs84, tile_bounds,
};
pub use manifest::{
    ArtifactKind, ArtifactRecord, REGION_PRESETS, RegionManifest, RegionPreset, RegionStats,
    SourceProvenance, find_clip_corridor, find_region_preset,
};
pub use style::{
    FACADE_STYLE_COMMERCIAL_GLASS, FACADE_STYLE_CONCRETE_MIDRISE, FACADE_STYLE_INDUSTRIAL,
    FACADE_STYLE_LANDMARK_STONE, FACADE_STYLE_RESIDENTIAL_BRICK, FACADE_STYLE_SUBURBAN_SIDING,
    FacadeStyleId, RegionArchetype, assign_facade_style, parse_color_hex_or_name,
};
pub use tunnel::{TunnelPortalSpec, TunnelStyle};
pub use water::{WaterClass, WaterPolygon};
