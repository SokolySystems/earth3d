use super::*;
use crate::{
    BuildingFormat, CityStreaming,
    panel::grid::{REGION, publish_layers},
    preview::tests::midtown_eye,
    resources::APP,
    transport::{ByteRange, HttpClient, Offline},
};
use earth3d_core::{ArtifactRecord, vector_layer::SKYLINE_ENCODING};
use earth3d_publish::{download::release::MapScope, hash_file_sha256, library::Source};
use std::{
    path::Path,
    sync::Arc,
    task::{Context, Waker},
    time::Duration,
};

const FILE: &str = "landmarks.pmtiles";

fn skyline(dir: &Path) -> ArtifactRecord {
    use pmtiles_write::{Compression, PmTilesWriter, TileCoord, TileType};
    use std::io::Write;
    let path = dir.join(FILE);
    let metadata = serde_json::json!({"format":"mlt","earth3d":{
        "encoding":SKYLINE_ENCODING,"mlt_layer_tag":2,"max_tile_bytes":4096}});
    let mut writer = PmTilesWriter::new(TileType::Unknown)
        .min_zoom(15)
        .max_zoom(16)
        .internal_compression(Compression::Gzip)
        .tile_compression(Compression::Gzip)
        .metadata(&metadata.to_string())
        .create(std::fs::File::create(&path).unwrap())
        .unwrap();
    let (x, y) = earth3d_core::lon_lat_to_tile_xy(-73.988, 40.755, 15);
    for (z, x, y) in [(15, x, y), (16, x * 2, y * 2)] {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&[2, z]).unwrap();
        writer
            .add_raw_tile(TileCoord::new(z, x, y).unwrap(), &gz.finish().unwrap())
            .unwrap();
    }
    writer.finalize().unwrap();
    let (size_bytes, sha256_hex) = hash_file_sha256(&path).unwrap();
    ArtifactRecord {
        kind: ArtifactKind::MeshPmtiles,
        path: FILE.into(),
        size_bytes,
        sha256_hex,
        ipfs_cid: None,
    }
}

fn mounted(uses: &[&str]) -> (tempfile::TempDir, Arc<OpenMap>) {
    let dir = tempfile::tempdir().unwrap();
    let (library, base) = publish_layers(dir.path(), 1, uses, Some(skyline));
    library
        .sync_blocking(APP, REGION, MapScope::Compact, Source::Publisher(&base))
        .unwrap();
    let map = library.open_blocking(APP, REGION).unwrap();
    assert!(map.has_mesh_skyline());
    (dir, Arc::new(map))
}

fn archive(map: &OpenMap) -> String {
    let artifact = map
        .verified()
        .manifest()
        .artifacts
        .iter()
        .find(|a| a.kind == ArtifactKind::MeshPmtiles)
        .unwrap();
    format!("https://sim.earth3d/data/{REGION}/{}", artifact.path)
}

fn preload(map: &OpenMap, budget: &ReadBudget, cap: u32) -> Departure {
    let view = midtown_eye();
    Departure::prepare_blocking(
        map,
        &archive(map),
        budget,
        [Some(&view); 2],
        [-74.01, 40.74, -73.965, 40.77],
        cap,
    )
    .unwrap()
}

#[test]
fn one_signed_range_serves_both_eyes_only_within_read_and_cache_limits() {
    let (_private, restricted) = mounted(&["offline"]);
    let (_dir, pack) = mounted(&["offline", "cache"]);
    let budget = ReadBudget::new(1, 65536).unwrap();
    let eye = midtown_eye();
    let other_city = Departure::prepare_blocking(
        &pack,
        &archive(&pack),
        &budget,
        [Some(&eye), None],
        [-122.423, 37.781, -122.39, 37.805],
        65536,
    )
    .unwrap();
    assert_eq!(other_city.tiles(), 0);
    assert_eq!(preload(&restricted, &budget, 65536).tiles(), 0);
    assert_eq!(preload(&pack, &budget, 1).tiles(), 0);
    assert_eq!(preload(&pack, &budget, 0).tiles(), 0);
    assert_eq!(budget.stats(), crate::ReadStats::default());
    let warmed = preload(&pack, &budget, 65536);
    assert_eq!(warmed.tiles(), 1);
    assert_eq!(warmed.read_bytes(), budget.stats().bytes);
    assert!(warmed.read_bytes() > warmed.cached_bytes());
    let exact = warmed.read_bytes() as u32;
    let small = preload(&pack, &budget, exact - 1);
    assert!(small.read_bytes() < u64::from(exact));
    assert_eq!(small.tiles(), 0);
    assert_eq!(
        preload(&pack, &budget, exact).cached_bytes(),
        warmed.cached_bytes()
    );
    let (controller, _tx) = Controller::new();
    let mut c = controller.with_levels(Some((15, 16)));
    let (single, _tx2) = Controller::new();
    let mut pinned = single.with_levels(Some((16, 16)));
    assert!(!pinned.install_departure(preload(&pack, &budget, exact), Some(65536)));
    let required = warmed.cached_bytes() as u32;
    assert!(!c.install_departure(warmed, Some(required - 1)));
    assert!(c.install_departure(preload(&pack, &budget, exact), Some(required)));
    assert!(!c.install_departure(preload(&pack, &budget, exact), Some(required)));
    c.advance(None, 0, Duration::ZERO, [None, None]);
    c.resize_cache(0);
    assert_eq!(c.cache_bytes(), 0);
    assert!(!c.install_departure(preload(&pack, &budget, exact), Some(required)));
}

#[test]
fn real_first_range_reuses_staged_bytes_only_for_the_signed_release() {
    let (_dir, pack) = mounted(&["offline", "cache"]);
    let (_dir2, other) = mounted(&["offline", "cache", "derive"]);
    assert_eq!(archive(&pack), archive(&other));
    assert_ne!(pack.verified().id(), other.verified().id());
    let budget = ReadBudget::new(1, 65536).unwrap();
    let staged = preload(&pack, &budget, 65536);
    let offset = pack.tile_payload(ArtifactKind::MeshPmtiles).unwrap().start;
    let length = staged.cached_bytes();
    assert!(length > 0);
    let mut expected = vec![0; length as usize];
    pack.read_range_blocking(ArtifactKind::MeshPmtiles, offset, &mut expected)
        .unwrap();
    let (controller, tx) = Controller::new();
    let mut c = controller.with_levels(Some((15, 16)));
    c.resize_cache(65536);
    c.configure(CityStreaming {
        bytes_per_second: std::num::NonZeroU64::new(1),
        prioritize_view: true,
    });
    assert!(c.install_departure(staged, None));
    let start = budget.stats();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async {
        for (i, map) in [pack, other].into_iter().enumerate() {
            let source = Offline {
                budget: budget.clone(),
                archive: archive(&map),
                map,
                gate: Some(tx.clone()),
                street_archive: None,
                catalog: sim_maplibre::CatalogTileLoader::new(Arc::new(
                    sim_scenery::CatalogScenery::new(),
                )),
            };
            c.advance(None, 0, Duration::ZERO, [None, None]);
            let mut job = source.fetch_range(&source.archive, ByteRange { offset, length });
            let mut cx = Context::from_waker(Waker::noop());
            let state = job.as_mut().poll(&mut cx);
            assert!(state.is_pending(), "{state:?}");
            c.advance(None, 0, Duration::ZERO, [None, None]);
            assert_eq!(c.last.released_bytes, 0);
            if i == 0 {
                assert_eq!(job.await.unwrap(), expected);
                assert_eq!(c.last.reused_bytes, length);
                assert_eq!(
                    c.last.estimated_bytes,
                    length * super::super::expansion(BuildingFormat::Mlt)
                );
            } else {
                let state = job.as_mut().poll(&mut cx);
                assert!(state.is_pending(), "{state:?}");
                assert!(c.last.rate_limited);
                assert_eq!(c.last.reused_bytes, 0);
            }
        }
    });
    assert_eq!(budget.stats().reads, start.reads);
}
