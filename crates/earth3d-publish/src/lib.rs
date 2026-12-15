//! Manifest verification, the declarative region list, the pack catalog with its generated
//! styles and `TileJSON`, deterministic Kubo IPFS pinning, and publishing to Cloudflare R2 or any
//! S3-compatible store with pure-Rust SigV4.

pub mod catalog;
pub mod cost;
pub mod download;
pub mod error;
pub mod ipfs;
pub mod manifest;
pub mod r2;
pub mod region_list;
pub mod rehost;
pub mod style;

pub use catalog::{
    CATALOG_JSON_SCHEMA, build_global_catalog, coverage_markdown, coverage_regions_geojson,
    mirror_catalog, region_tilejson, write_catalog_bundle, write_coverage_markdown,
    write_offline_catalog_bundle_blocking, write_remote_catalog_bundle, write_store_catalog_bundle,
};
pub use cost::{
    CostEstimate, StoragePricing, UsageAssumptions, bounds_area_km2, estimate_monthly_cost,
    monthly_usd,
};
pub use download::release::library;
pub use download::{DownloadScope, download_and_verify_pack, download_pack_blocking};
pub use error::PublishError;
pub use ipfs::{compute_or_pin_cid, verify_gateway_range};
pub use manifest::{hash_file_sha256, verify_dist_manifest, write_manifest_and_sidecars};
pub use r2::{
    R2Config, R2UploadItem, StoreClient, StoreCredentials, SyncReport, plan_directory_uploads,
    plan_r2_uploads, sync_to_store, sync_to_store_reporting,
};
pub use region_list::{RegionList, RegionSpec, ServeScope, github_matrix, load_region_list};
pub use rehost::{
    CACHE_REHOSTED, CopyItem, CopyOptions, CopyReport, DirectorySink, ObjectSink, REHOST_DIR,
    copy_missing_blocking, rehost_headers, rehost_prefix,
};
pub use style::{coverage_globe_style, region_style};
