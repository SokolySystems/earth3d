//! Dual-channel compiler producing Hilbert `PMTiles` v3, OGC 3D Tiles 1.1 (`.glb`/`.3tz`), and ML truth.

pub mod error;
pub mod glb;
pub mod ground;
mod hash;
pub mod mesh_tiles;
pub mod ml_export;
pub mod mvt;
pub mod pmtiles_out;
pub mod road_glb;
pub mod tiles3d;
mod windows;

pub use error::PackError;
pub use glb::{QuantizedGlbStats, encode_glb_quantized};
pub use mesh_tiles::{
    MESH_LAYER, MeshTileKey, MeshTilesConfig, build_mesh_archive, encode_mesh_tiles,
};
pub use ml_export::{MlGroundTruthRow, export_ml_ground_truth};
pub use mvt::{
    AttributeValue, EncodedFeature, FeatureGeometry, MvtLayerInput, TilePolygon, encode_tile,
};
pub use pmtiles_out::{
    PmtilesBuildConfig, PmtilesBuildStats, TunnelWay, VectorOverlays, build_pmtiles_archive,
    build_pmtiles_archive_layers,
};
pub use road_glb::encode_road_glb;
pub use tiles3d::{
    OverlayLayers, Tiles3dBuildConfig, Tiles3dBuildStats, build_3dtiles_bundle,
    build_3dtiles_bundle_full, build_3dtiles_bundle_layers, build_3dtiles_bundle_with_bridges,
    build_3dtiles_bundle_with_tunnels,
};
