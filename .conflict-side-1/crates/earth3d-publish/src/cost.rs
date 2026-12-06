//! Monthly object-storage cost estimate for a planned upload, so deployment scope can be
//! decided from numbers instead of from a finished bill.

use crate::r2::R2UploadItem;

#[cfg(test)]
mod tests;

const BYTES_PER_GB: f64 = 1_000_000_000.0;
const PER_MILLION: f64 = 1_000_000.0;

/// Price list of an S3-compatible object store, in US dollars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StoragePricing {
    /// Storage price per GB-month.
    pub storage_usd_per_gb_month: f64,
    /// Price per million write/list requests (R2 "Class A").
    pub write_usd_per_million: f64,
    /// Price per million read requests (R2 "Class B").
    pub read_usd_per_million: f64,
    /// Egress price per GB.
    pub egress_usd_per_gb: f64,
    /// GB-months of storage included free each month.
    pub free_storage_gb: f64,
    /// Write/list requests included free each month.
    pub free_writes: f64,
    /// Read requests included free each month.
    pub free_reads: f64,
}

impl StoragePricing {
    /// Cloudflare R2 Standard storage list prices, including its monthly free tier.
    #[must_use]
    pub const fn cloudflare_r2_standard() -> Self {
        Self {
            storage_usd_per_gb_month: 0.015,
            write_usd_per_million: 4.50,
            read_usd_per_million: 0.36,
            egress_usd_per_gb: 0.0,
            free_storage_gb: 10.0,
            free_writes: 1_000_000.0,
            free_reads: 10_000_000.0,
        }
    }
}

/// Traffic assumptions that turn stored objects into request and egress volumes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsageAssumptions {
    /// Viewer sessions per month.
    pub monthly_views: f64,
    /// Objects fetched by one viewer session.
    pub objects_per_view: f64,
    /// Full re-uploads of the region per month.
    pub publishes_per_month: f64,
}

/// What a group of uploaded objects is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObjectCategory {
    /// Streamed 3D Tiles leaves and `tileset.json`.
    Tiles3d,
    /// Single-file `.3tz` archive of the same tiles.
    Archive3tz,
    /// PMTiles vector tiles.
    Pmtiles,
    /// ML ground-truth JSONL.
    MlGroundTruth,
    /// Manifest, viewer page, trees and sidecars.
    Other,
}

impl ObjectCategory {
    /// Human-readable label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tiles3d => "3D Tiles (streamed)",
            Self::Archive3tz => ".3tz archive (download)",
            Self::Pmtiles => "PMTiles",
            Self::MlGroundTruth => "ML ground truth",
            Self::Other => "manifest, viewer, trees",
        }
    }

    fn of_key(key: &str) -> Self {
        if key.contains("/3dtiles/") || key.starts_with("3dtiles/") {
            Self::Tiles3d
        } else if key.ends_with(".3tz") {
            Self::Archive3tz
        } else if key.ends_with(".pmtiles") {
            Self::Pmtiles
        } else if key.ends_with(".jsonl") {
            Self::MlGroundTruth
        } else {
            Self::Other
        }
    }
}

/// Stored bytes and object count of one category.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CategoryUsage {
    /// Category.
    pub category: ObjectCategory,
    /// Object count.
    pub objects: u64,
    /// Stored bytes.
    pub bytes: u64,
}

/// Monthly cost of one region's planned upload.
#[derive(Clone, Debug, PartialEq)]
pub struct CostEstimate {
    /// Per-category storage, largest first.
    pub categories: Vec<CategoryUsage>,
    /// Total objects.
    pub objects: u64,
    /// Total stored bytes.
    pub bytes: u64,
    /// Write requests per month.
    pub writes_per_month: f64,
    /// Read requests per month.
    pub reads_per_month: f64,
    /// Storage dollars per month at list price.
    pub storage_usd: f64,
    /// Write-request dollars per month at list price.
    pub write_usd: f64,
    /// Read-request dollars per month at list price.
    pub read_usd: f64,
    /// Total dollars per month at list price.
    pub list_usd: f64,
    /// Total dollars per month when this region is the only use of the free tier.
    pub after_free_tier_usd: f64,
}

fn billable(amount: f64, free: f64) -> f64 {
    (amount - free).max(0.0)
}

/// Monthly bill for `gb` stored and the given request volumes, with and without the free tier.
#[must_use]
pub fn monthly_usd(pricing: &StoragePricing, gb: f64, writes: f64, reads: f64) -> (f64, f64) {
    let cost = |gb: f64, writes: f64, reads: f64| {
        gb * pricing.storage_usd_per_gb_month
            + writes / PER_MILLION * pricing.write_usd_per_million
            + reads / PER_MILLION * pricing.read_usd_per_million
    };
    (
        cost(gb, writes, reads),
        cost(
            billable(gb, pricing.free_storage_gb),
            billable(writes, pricing.free_writes),
            billable(reads, pricing.free_reads),
        ),
    )
}

/// Estimates the monthly cost of storing and serving `items`.
#[must_use]
pub fn estimate_monthly_cost(
    items: &[R2UploadItem],
    pricing: &StoragePricing,
    usage: &UsageAssumptions,
) -> CostEstimate {
    let mut categories: Vec<CategoryUsage> = Vec::new();
    for item in items {
        let category = ObjectCategory::of_key(&item.key);
        match categories.iter_mut().find(|c| c.category == category) {
            Some(c) => {
                c.objects = c.objects.saturating_add(1);
                c.bytes = c.bytes.saturating_add(item.size_bytes);
            }
            None => categories.push(CategoryUsage {
                category,
                objects: 1,
                bytes: item.size_bytes,
            }),
        }
    }
    categories.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.category.cmp(&b.category)));
    let objects = categories.iter().map(|c| c.objects).sum::<u64>();
    let bytes = categories.iter().map(|c| c.bytes).sum::<u64>();
    let gb = bytes as f64 / BYTES_PER_GB;
    let writes_per_month = objects as f64 * usage.publishes_per_month;
    let reads_per_month = usage.monthly_views * usage.objects_per_view;
    let (list_usd, after_free_tier_usd) =
        monthly_usd(pricing, gb, writes_per_month, reads_per_month);
    CostEstimate {
        categories,
        objects,
        bytes,
        writes_per_month,
        reads_per_month,
        storage_usd: gb * pricing.storage_usd_per_gb_month,
        write_usd: writes_per_month / PER_MILLION * pricing.write_usd_per_million,
        read_usd: reads_per_month / PER_MILLION * pricing.read_usd_per_million,
        list_usd,
        after_free_tier_usd,
    }
}

/// Ground area in km² of a `[west, south, east, north]` degree bounding box.
#[must_use]
pub fn bounds_area_km2(bounds: [f64; 4]) -> f64 {
    let [west, south, east, north] = bounds;
    let mid_lat = ((south + north) / 2.0).to_radians();
    let width_km = (east - west).abs() * 111.320 * mid_lat.cos();
    let height_km = (north - south).abs() * 110.574;
    width_km * height_km
}
