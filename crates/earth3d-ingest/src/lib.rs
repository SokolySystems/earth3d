//! Pure-Rust multi-source open 3D building, bridge, and raster ingestion for `earth3d`.

pub mod bridges;
pub mod citygml;
pub mod cityjson;
pub mod error;
pub mod http_cache;
pub mod nyc_opendata;
pub mod osm_pbf;
pub mod overture;
pub mod overture_infra;
pub mod overture_landcover;
pub mod overture_water;
pub mod raster;
pub mod store;
pub mod tunnels;
pub mod wkb;

pub use bridges::{fetch_bridges_in_bbox, known_bridges_in_bbox};
pub use citygml::{fetch_nyc_citygml_3d, read_citygml_file, read_citygml_zip};
pub use cityjson::read_cityjson_file;
pub use error::IngestError;
pub use http_cache::{HttpCache, HttpRangeReader};
pub use nyc_opendata::{NYC_OPEN_DATA_BBOX, fetch_nyc_footprints};
pub use osm_pbf::read_osm_pbf;
pub use overture::{DEFAULT_OVERTURE_STAC_URL, fetch_overture_buildings};
pub use overture_landcover::{TreeTuple, fetch_overture_trees};
pub use overture_water::fetch_overture_water;
pub use raster::{AerialRoofSampler, TerrariumDemSampler};
pub use store::{IngestedDataset, load_dataset, save_dataset};
pub use tunnels::{fetch_tunnels_in_bbox, parse_osm_tunnel_geojson};
pub use wkb::parse_wkb_polygons;
