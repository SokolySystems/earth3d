//! Pure-Rust multi-source open 3D building, bridge, and raster ingestion for `earth3d`.

pub mod bag3d;
pub mod bridges;
pub mod city_model;
pub mod citygml;
pub mod cityjson;
pub mod error;
pub mod http_cache;
pub(crate) mod local_frame;
pub mod nyc_opendata;
pub mod osm_infra;
pub mod osm_lanes;
pub mod osm_pbf;
pub mod overture;
pub mod overture_infra;
pub mod overture_landcover;
pub mod overture_roads;
pub mod overture_runways;
pub mod overture_water;
pub mod plateau;
pub mod raster;
pub mod store;
pub mod trees;
pub mod tunnels;
pub mod wkb;

pub use bag3d::{
    BAG3D_TILE_INDEX_URL, Bag3dError, fetch_3dbag_buildings, fetch_3dbag_buildings_from_index,
};
pub use bridges::{bridges_from_osm, fetch_bridges_in_bbox};
pub use city_model::{
    CHECK_ORIGIN, CheckLine, CheckStatus, CityModelError, FootprintRaster, IndexedLayer,
    LayerCheck, MirroredLayer, RehostObject, RehostPlan, SceneEstimate, UntexturedFeatures,
    check_city_model_layer, drop_replaced_bridges, drop_replaced_buildings, drop_replaced_trees,
    estimate_scene_layer, index_upstream_layer, mirror_city_model_layer, plan_rehost,
    point_index_at_copy, rehost_index,
};
pub use citygml::{fetch_nyc_citygml_3d, read_citygml_file, read_citygml_zip};
pub use cityjson::{read_cityjson_file, read_cityjson_str};
pub use error::IngestError;
pub use http_cache::{HttpCache, HttpRangeReader};
pub use nyc_opendata::{NYC_OPEN_DATA_BBOX, fetch_nyc_footprints};
pub use osm_infra::{OsmWay, fetch_osm_infra, parse_overpass_json};
pub use osm_lanes::{LaneTagIndex, WayLanes, fetch_osm_lane_tags, parse_lane_tags_json};
pub use osm_pbf::read_osm_pbf;
pub use overture::{DEFAULT_OVERTURE_STAC_URL, fetch_overture_buildings};
pub use overture_roads::{
    FlaggedPortion, OvertureSegments, PortionKind, RoadIngestOptions, fetch_overture_roads,
    fetch_overture_segments,
};
pub use overture_runways::{RunwayLine, fetch_overture_runways};
pub use overture_water::fetch_overture_water;
pub use plateau::{
    PLATEAU_CATALOG_URL, PlateauError, fetch_plateau_buildings,
    fetch_plateau_buildings_from_catalog,
};
pub use raster::{AerialRoofSampler, RoofImageryLayer, TerrariumDemSampler, xyz_tile_available};
pub use store::{IngestedDataset, load_dataset, save_dataset};
pub use trees::{RegionTrees, TreeRequest, TreeTuple, fetch_overture_trees};
pub use tunnels::{
    TunnelWay, fetch_tunnels_in_bbox, portals_from_ways, tunnel_ways_from_osm,
    tunnel_ways_from_overture,
};
pub use wkb::{parse_wkb_linestrings, parse_wkb_points, parse_wkb_polygons};
