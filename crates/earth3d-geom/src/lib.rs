//! Multi-tier building fusion, runway clearance, DEM/aerial enrichment, and 3D mesh generation.

pub mod clearance;
pub mod enrich;
pub mod error;
pub mod fuse;
pub mod mesh;
pub mod roof;
pub mod roofer;

pub use clearance::{ExclusionPolygon, apply_airport_clearance, nyc_metro_runway_exclusions};
pub use enrich::{EnrichOptions, enrich_buildings};
pub use error::GeomError;
pub use fuse::{FusionReport, fuse_buildings};
pub use mesh::{BuildingMesh, generate_tile_mesh};
pub use roofer::run_roofer_tile;
