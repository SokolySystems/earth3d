//! Manifest verification, pack catalog and generated styles, deterministic Kubo IPFS pinning, and
//! Cloudflare R2 SigV4 publishing.

pub mod catalog;
pub mod cost;
pub mod download;
pub mod error;
pub mod ipfs;
pub mod manifest;
pub mod r2;
pub mod style;

pub use catalog::{
    build_global_catalog, coverage_markdown, coverage_regions_geojson, write_catalog_bundle,
    write_coverage_markdown,
};
pub use cost::{
    CostEstimate, StoragePricing, UsageAssumptions, bounds_area_km2, estimate_monthly_cost,
    monthly_usd,
};
pub use download::download_and_verify_pack;
pub use error::PublishError;
pub use ipfs::{compute_or_pin_cid, verify_gateway_range};
pub use manifest::{hash_file_sha256, verify_dist_manifest, write_manifest_and_sidecars};
pub use r2::{R2Config, R2UploadItem, plan_r2_uploads, upload_to_r2};
pub use style::{coverage_globe_style, region_style};
