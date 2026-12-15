//! `no_std` core types, projections, bridge specs, coverage readiness, and archive schemas for `earth3d`.

#![no_std]

extern crate alloc;

pub mod archive;
pub mod bridge;
pub mod building;
pub mod coverage;
pub mod crs;
pub mod geo;
pub mod ground;
pub mod manifest;
pub mod pack_catalog;
pub mod road;
pub mod style;
pub mod tunnel;
pub mod vector_layer;
pub mod viewer;
pub mod water;

pub use archive::{BoundingVolume, TileContent, TilesetAsset, TilesetJson, TilesetTile};
pub use bridge::{
    BridgeMaterial, BridgeSpec, BridgeStyle, DeckSlab, LowerDeck, SlabLine, SlabMouth,
};
pub use building::{
    BuildingClass, BuildingRecord, FootprintPolygon, GeoBbox, Lod2Mesh, LonLat, MeshSurfaceKind,
    RoofShape, SourceTier,
};
pub use coverage::city_model::{
    CITY_MODEL_SOURCES, CityModelDelivery, CityModelFormat, CityModelLayer, CityModelRole,
    CityModelSource, HeightReference, city_models_for_bbox,
};
pub use coverage::{
    CoverageRegion, GLOBAL_COVERAGE_CATALOG, IMAGERY_SOURCES, ImagerySource, ReadinessLevel,
    find_coverage_region, imagery_sources_for_bbox,
};
pub use crs::{Crs, CrsError};
pub use geo::{
    ENU_ORIGIN_DEFAULT_ALT_M, enu_to_ecef_matrix, geodetic_to_ecef, geodetic_to_enu,
    lon_lat_to_tile_local, lon_lat_to_tile_xy, ny_long_island_ft_to_wgs84, tile_bounds,
};
pub use manifest::{
    ArtifactKind, ArtifactRecord, BuildInfo, NetworkStats, REGION_PRESETS, RegionManifest,
    RegionPreset, RegionStats, SourceProvenance, find_clip_corridor, find_region_preset,
};
pub use road::{
    LaneLayout, LaneSource, RoadClass, RoadPaint, RoadSegment, SharedEdges, default_road_width_m,
};
pub use style::{
    FACADE_STYLE_COMMERCIAL_GLASS, FACADE_STYLE_CONCRETE_MIDRISE, FACADE_STYLE_INDUSTRIAL,
    FACADE_STYLE_LANDMARK_STONE, FACADE_STYLE_RESIDENTIAL_BRICK, FACADE_STYLE_SUBURBAN_SIDING,
    FacadeStyleId, RegionArchetype, assign_facade_style, parse_color_hex_or_name,
};
pub use tunnel::{ApproachLeg, TunnelBore, TunnelPortalSpec, TunnelStyle};
pub use vector_layer::{VectorField, VectorFieldType, VectorGeometry, VectorLayerInfo};
pub use viewer::{
    CameraPreset, CityModelLayerHint, ImageryLayer, StreetLine, ViewerHints, build_viewer_hints,
    imagery_layers_for_bbox,
};
pub use water::{WaterClass, WaterPolygon};
