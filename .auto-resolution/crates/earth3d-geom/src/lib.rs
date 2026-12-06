//! Multi-tier building fusion, runway clearance, DEM/aerial enrichment, and 3D building & bridge meshes.

pub mod bridge_mesh;
pub mod clearance;
pub mod enrich;
pub mod error;
pub mod fuse;
pub mod mesh;
pub mod road_mesh;
pub mod roof;
pub mod roof_details;
pub mod roofer;
pub mod tree_clearance;
pub mod tunnel_mesh;
pub mod water_mesh;

pub use bridge_mesh::{
    BRIDGE_DECK_ALPHA, BRIDGE_STRUCT_ALPHA, BridgeTile, deck_surface_elevation_m,
    drop_water_cutouts_under_bridges, generate_bridge_tile_meshes, generate_bridges_mesh,
    suppress_buildings_overlapping_bridges,
};
pub use clearance::{
    ExclusionPolygon, RUNWAY_CLEARANCE_HALF_WIDTH_M, apply_airport_clearance, runway_exclusions,
};
pub use enrich::{EnrichOptions, enrich_buildings};
pub use error::GeomError;
pub use fuse::{FusionReport, fuse_buildings};
pub use mesh::{BuildingMesh, SPIRE_ACCENT_ALPHA, generate_tile_mesh};
pub use road_mesh::{
    DECK_MATCH_SLACK_M, RoadMesh, RoadTile, carrier_decks, clip_roads_to_ring,
    drop_bridge_pieces_over_water, generate_road_tile_meshes, resolve_road_overlaps,
    seat_roads_on_decks, structures_decked_without,
};
pub use roofer::run_roofer_tile;
pub use tree_clearance::{
    TREE_CROWN_MARGIN_M, TreeClearanceReport, TreeObstacles, clear_trees_off_infrastructure,
};
pub use tunnel_mesh::{
    TUNNEL_BORE_ALPHA, generate_tunnels_mesh, suppress_buildings_overlapping_tunnel_approaches,
};
pub use water_mesh::{WATER_SURFACE_ALPHA, generate_water_tile_meshes};
