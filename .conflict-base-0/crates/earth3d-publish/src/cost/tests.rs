use std::path::PathBuf;

use super::*;

fn item(key: &str, size_bytes: u64) -> R2UploadItem {
    R2UploadItem {
        key: key.to_string(),
        local_path: PathBuf::from(key),
        content_type: String::new(),
        cache_control: String::new(),
        size_bytes,
        sha256_hex: String::new(),
    }
}

fn usage() -> UsageAssumptions {
    UsageAssumptions {
        monthly_views: 100_000.0,
        objects_per_view: 200.0,
        publishes_per_month: 2.0,
    }
}

#[test]
fn storage_and_requests_are_priced_at_list_rates() {
    let items = [
        item("earth3d/x/3dtiles/tiles/0.glb", 30_000_000_000),
        item("earth3d/x/3dtiles/tileset.json", 0),
        item("earth3d/x/buildings.3tz", 20_000_000_000),
    ];
    let est = estimate_monthly_cost(&items, &StoragePricing::cloudflare_r2_standard(), &usage());
    assert_eq!(est.objects, 3);
    assert_eq!(est.bytes, 50_000_000_000);
    assert!((est.storage_usd - 0.75).abs() < 1e-9, "{}", est.storage_usd);
    assert!((est.writes_per_month - 6.0).abs() < 1e-9);
    assert!((est.reads_per_month - 20_000_000.0).abs() < 1e-6);
    assert!((est.read_usd - 7.2).abs() < 1e-9, "{}", est.read_usd);
    assert!((est.list_usd - (est.storage_usd + est.write_usd + est.read_usd)).abs() < 1e-9);
    // 40 GB billable storage and 10 M billable reads remain after the free tier.
    assert!(
        (est.after_free_tier_usd - (0.6 + 3.6)).abs() < 1e-9,
        "{}",
        est.after_free_tier_usd
    );
}

#[test]
fn categories_group_by_purpose_largest_first() {
    let items = [
        item("p/manifest.json", 10),
        item("p/buildings.pmtiles", 300),
        item("p/3dtiles/tiles/1.glb", 500),
        item("p/3dtiles/tiles/2.glb", 600),
        item("p/ml_ground_truth.jsonl", 200),
        item("p/buildings.3tz", 1_000),
    ];
    let est = estimate_monthly_cost(&items, &StoragePricing::cloudflare_r2_standard(), &usage());
    let order: Vec<ObjectCategory> = est.categories.iter().map(|c| c.category).collect();
    assert_eq!(
        order,
        [
            ObjectCategory::Tiles3d,
            ObjectCategory::Archive3tz,
            ObjectCategory::Pmtiles,
            ObjectCategory::MlGroundTruth,
            ObjectCategory::Other,
        ]
    );
    assert_eq!(est.categories[0].objects, 2);
    assert_eq!(est.categories[0].bytes, 1_100);
}

#[test]
fn usage_inside_the_free_tier_costs_nothing() {
    let items = [item("p/3dtiles/tiles/1.glb", 2_000_000_000)];
    let quiet = UsageAssumptions {
        monthly_views: 1_000.0,
        objects_per_view: 200.0,
        publishes_per_month: 1.0,
    };
    let est = estimate_monthly_cost(&items, &StoragePricing::cloudflare_r2_standard(), &quiet);
    assert!(est.list_usd > 0.0);
    assert_eq!(est.after_free_tier_usd, 0.0);
}

#[test]
fn bounds_area_matches_a_known_box() {
    // One degree square on the equator is about 111.3 km by 110.6 km.
    let area = bounds_area_km2([0.0, -0.5, 1.0, 0.5]);
    assert!((area - 12_308.0).abs() < 20.0, "{area}");
    let rotterdam = bounds_area_km2([4.465, 51.903, 4.500, 51.925]);
    assert!((rotterdam - 5.85).abs() < 0.15, "{rotterdam}");
}
