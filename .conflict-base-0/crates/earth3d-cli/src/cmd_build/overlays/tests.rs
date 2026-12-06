use std::path::PathBuf;

use super::RegionOverlays;

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("earth3d_overlays_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

#[test]
fn a_region_without_trees_publishes_no_trees_file() {
    let dir = scratch_dir("no_trees");
    let path = dir.join("trees.json");
    let overlays = RegionOverlays::default();
    overlays.write_trees_json(&dir).expect("nothing to write");
    assert!(!path.exists());
    assert_eq!(overlays.network_stats().tree_count, 0);

    // A file left by an earlier build into the same directory must not outlive its trees.
    std::fs::write(&path, b"[[4.47,51.91,2.0,4.0,7.0]]").expect("stale file");
    overlays.write_trees_json(&dir).expect("stale file removed");
    assert!(!path.exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn trees_are_written_as_the_tuples_the_manifest_counts() {
    let dir = scratch_dir("trees");
    let overlays = RegionOverlays {
        trees: vec![
            [139.771_733_6, 35.688_317_8, 3.2, 3.35, 158.0],
            [139.78, 35.685, 2.0, 4.58, 7.0],
        ],
        ..RegionOverlays::default()
    };
    overlays.write_trees_json(&dir).expect("written");
    let raw = std::fs::read(dir.join("trees.json")).expect("trees.json");
    let rows: Vec<[f64; 5]> = serde_json::from_slice(&raw).expect("tuples");
    assert_eq!(rows, overlays.trees);
    assert_eq!(overlays.network_stats().tree_count, rows.len());
    std::fs::remove_dir_all(&dir).ok();
}
