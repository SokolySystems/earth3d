use crate::{
    ReadBudget,
    panel::grid::{REGION, publish_with_uses},
    resources::APP,
    transport::{
        ByteRange, HttpClient, Offline,
        pacing::{Controller, Sender},
    },
};
use earth3d_core::ArtifactKind;
use earth3d_publish::{download::release::MapScope, library::Source};
use sim_maplibre::CatalogTileLoader;
use sim_scenery::CatalogScenery;
use std::{
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
    time::Duration,
};

fn poll<F: Future + ?Sized>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
}

fn open(sender: &Sender, uses: &[&str]) -> (tempfile::TempDir, Offline, u64) {
    let dir = tempfile::tempdir().unwrap();
    let (library, base) = publish_with_uses(dir.path(), 1, uses);
    library
        .sync_blocking(APP, REGION, MapScope::Vector, Source::Publisher(&base))
        .unwrap();
    let map = library.open_blocking(APP, REGION).unwrap();
    let name = &map.verified().manifest().artifacts[0].path;
    let archive = format!("https://sim.earth3d/data/{REGION}/{name}");
    let payload = map.tile_payload(ArtifactKind::Pmtiles).unwrap();
    let source = Offline {
        budget: ReadBudget::new(1, 256).unwrap(),
        catalog: CatalogTileLoader::new(Arc::new(CatalogScenery::new())),
        map: Arc::new(map),
        archive,
        gate: Some(sender.clone()),
        street_archive: None,
    };
    (dir, source, payload.start)
}

fn step(c: &mut Controller) {
    c.advance(None, 0, Duration::ZERO, [None, None]);
}

async fn read(c: &mut Controller, source: &Offline, offset: u64, length: u64) -> Vec<u8> {
    let mut job = source.fetch_range(&source.archive, ByteRange { offset, length });
    assert!(poll(job.as_mut()).is_pending());
    step(c);
    job.await.unwrap()
}

#[test]
fn cache_requires_explicit_grant_and_never_reuses_across_signed_releases() {
    let (mut c, s) = Controller::new();
    let (_dir, first, offset) = open(&s, &["offline", "cache"]);
    let (_dir2, second, at) = open(&s, &["offline", "cache", "derive"]);
    let (_dir3, restricted, pos) = open(&s, &["offline"]);
    assert_eq!((offset, offset), (at, pos));
    assert_eq!(first.archive, second.archive);
    assert_ne!(first.map.verified().id(), second.map.verified().id());
    c.resize_cache(128);
    step(&mut c);
    runtime().block_on(async {
        for source in [&first, &second, &restricted] {
            let bytes = read(&mut c, source, offset, 64).await;
            assert_eq!(c.last.released_bytes, 64);
            assert_eq!(read(&mut c, source, offset, 64).await, bytes);
            assert_eq!(c.last.estimated_bytes, 64 * 32);
        }
    });
    assert_eq!(
        (first.budget.stats().reads, second.budget.stats().reads),
        (1, 1)
    );
    assert_eq!(restricted.budget.stats().reads, 2);
    assert_eq!(c.last.reused_bytes, 0);
    assert_eq!(c.last.cache_bytes, 128);
}

#[test]
fn adjacent_reads_cache_individual_slices_and_respect_lru_and_copy_permits() {
    let (mut c, s) = Controller::new();
    let (_dir, source, at) = open(&s, &["offline", "cache"]);
    c.resize_cache(64);
    step(&mut c);
    runtime().block_on(async {
        let get = |offset| source.fetch_range(&source.archive, ByteRange { offset, length: 32 });
        let mut left = get(at);
        let mut right = get(at + 32);
        assert!(poll(left.as_mut()).is_pending());
        assert!(poll(right.as_mut()).is_pending());
        step(&mut c);
        let a = left.await.unwrap();
        let b = right.await.unwrap();
        assert_ne!(a, b);
        assert_eq!(source.budget.stats().reads, 1);
        let permit = source.budget.reserve(256).await.unwrap();
        let mut warm = get(at);
        assert!(poll(warm.as_mut()).is_pending());
        step(&mut c);
        assert_eq!((c.last.reused_bytes, c.last.released_bytes), (32, 0));
        assert!(poll(warm.as_mut()).is_pending());
        drop(permit);
        assert_eq!(warm.await.unwrap(), a);
        read(&mut c, &source, at + 64, 32).await;
        assert_eq!(read(&mut c, &source, at, 32).await, a);
        assert_eq!(source.budget.stats().reads, 2);
        assert_eq!(read(&mut c, &source, at + 32, 32).await, b);
        assert_eq!(source.budget.stats().reads, 3);
        assert_eq!(c.last.cache_bytes, 64);
        let short = read(&mut c, &source, at + 32, 16).await;
        assert_eq!(short, b[..16]);
        assert_eq!(source.budget.stats().reads, 4);
    });
}

#[test]
fn cancelled_fills_and_evicted_copies_do_not_leak_or_oversubscribe() {
    let (mut c, s) = Controller::new();
    let (_dir, source, at) = open(&s, &["offline", "cache"]);
    c.resize_cache(32);
    step(&mut c);
    runtime().block_on(async {
        let get = || {
            source.fetch_range(
                &source.archive,
                ByteRange {
                    offset: at,
                    length: 32,
                },
            )
        };
        let mut cancelled = get();
        assert!(poll(cancelled.as_mut()).is_pending());
        step(&mut c);
        assert_eq!(c.last.cache_bytes, 32);
        drop(cancelled);
        step(&mut c);
        assert_eq!(c.last.cache_bytes, 0);
        let bytes = read(&mut c, &source, at, 32).await;
        let mut warm = get();
        assert!(poll(warm.as_mut()).is_pending());
        step(&mut c);
        assert_eq!(c.last.reused, 1);
        c.resize_cache(0);
        c.resize_cache(32);
        read(&mut c, &source, at + 32, 32).await;
        assert_eq!(c.last.cache_bytes, 32);
        assert_eq!(warm.await.unwrap(), bytes);
        step(&mut c);
        assert_eq!(c.last.cache_bytes, 0);
        assert_eq!(read(&mut c, &source, at, 32).await, bytes);
        assert_eq!(source.budget.stats().reads, 3);
    });
}

#[test]
fn hits_spend_upload_allowance_and_respect_recovery_without_spending_read_credit() {
    let (mut c, s) = Controller::new();
    let (_dir, source, at) = open(&s, &["offline", "cache"]);
    c.resize_cache(32);
    c.configure(crate::CityStreaming {
        bytes_per_second: std::num::NonZeroU64::new(128),
        prioritize_view: false,
    });
    step(&mut c);
    runtime().block_on(async {
        let bytes = read(&mut c, &source, at, 32).await;
        let get = |offset| source.fetch_range(&source.archive, ByteRange { offset, length: 32 });
        let mut warm = get(at);
        assert!(poll(warm.as_mut()).is_pending());
        let limit = Some(crate::SceneryBudget {
            resident_bytes: u64::MAX,
            reserved_bytes: 0,
            upload_bytes: 1024,
            late_upload_reserve: 0,
            adaptive_drapes: false,
        });
        c.advance(limit, 1, Duration::ZERO, [None, None]);
        assert!(c.last.recovery);
        assert_eq!(c.last.waiting, 1);
        c.advance(limit, 0, Duration::ZERO, [None, None]);
        assert_eq!(c.last.estimated_bytes, 1024);
        assert_eq!(c.last.reused_bytes, 32);
        assert_eq!(warm.await.unwrap(), bytes);
        let mut cold = get(at + 32);
        assert!(poll(cold.as_mut()).is_pending());
        step(&mut c);
        assert!(c.last.rate_limited);
        assert_eq!(source.budget.stats().reads, 1);
    });
}

#[test]
fn headers_and_payloads_larger_than_the_cache_bypass_storage() {
    let (mut c, s) = Controller::new();
    let (_dir, source, at) = open(&s, &["offline", "cache"]);
    c.resize_cache(16);
    step(&mut c);
    runtime().block_on(async {
        for _ in 0..2 {
            let header = source
                .fetch_range(
                    &source.archive,
                    ByteRange {
                        offset: 0,
                        length: 8,
                    },
                )
                .await
                .unwrap();
            assert_eq!(&header[..7], b"PMTiles");
            read(&mut c, &source, at, 32).await;
        }
    });
    assert_eq!(source.budget.stats().reads, 4);
    assert_eq!(c.last.cache_bytes, 0);
    assert_eq!(c.last.metadata_bytes, 16);
}

#[test]
fn a_cached_skyline_needs_no_reserve_for_a_turn() {
    use crate::transport::pacing::TILE;
    let (controller, s) = Controller::new();
    let mut c = controller.with_levels(Some((15, 16)));
    c.reserve_skyline = crate::SkylineReserve::All;
    let (_dir, source, at) = open(&s, &["offline", "cache"]);
    let eye = crate::preview::tests::midtown_eye();
    let (x, y) = earth3d_core::lon_lat_to_tile_xy(-73.988, 40.755, 16);
    let (u, v) = earth3d_core::lon_lat_to_tile_xy(-74.1, 40.6, 15);
    c.resize_cache(128);
    step(&mut c);
    runtime().block_on(async {
        let bytes = read(&mut c, &source, at, 64).await;
        c.configure(crate::CityStreaming {
            prioritize_view: true,
            bytes_per_second: std::num::NonZeroU64::new(64),
        });
        let read_range =
            |offset, length| source.fetch_range(&source.archive, ByteRange { offset, length });
        let mut parent = Box::pin(TILE.scope((15, u, v), read_range(at, 64)));
        assert!(poll(parent.as_mut()).is_pending());
        // Use the normal recovery frame to keep a cache hit queued while
        // the finer read enters view.
        c.advance(
            super::super::tests::limit(),
            1,
            Duration::ZERO,
            [Some(&eye), None],
        );
        assert!(c.last.recovery);
        let mut detail = Box::pin(TILE.scope((16, x, y), read_range(at + 64, 33)));
        assert!(poll(detail.as_mut()).is_pending());
        c.advance(None, 0, Duration::from_millis(500), [Some(&eye), None]);
        assert_eq!((c.last.released_bytes, c.last.reused_bytes), (33, 64));
        assert_eq!(parent.await.unwrap(), bytes);
        assert_eq!(detail.await.unwrap().len(), 33);
        assert_eq!(source.budget.stats().reads, 2);
    });
}

fn turn_limit(bytes: u64) -> Option<crate::SceneryBudget> {
    Some(crate::SceneryBudget {
        upload_bytes: bytes + 64,
        late_upload_reserve: 64,
        resident_bytes: u64::MAX,
        reserved_bytes: 0,
        adaptive_drapes: false,
    })
}

#[test]
fn a_visible_hit_fits_beside_a_waiting_parent_without_delaying_its_upload() {
    use crate::transport::pacing::TILE;
    let (controller, s) = Controller::new();
    let mut c = controller.with_levels(Some((15, 16)));
    let (_dir, source, at) = open(&s, &["offline", "cache"]);
    let eye = crate::preview::tests::midtown_eye();
    let (x, y) = earth3d_core::lon_lat_to_tile_xy(-73.988, 40.755, 16);
    c.resize_cache(128);
    step(&mut c);
    runtime().block_on(async {
        let cached = read(&mut c, &source, at + 64, 32).await;
        c.configure(crate::CityStreaming {
            prioritize_view: true,
            bytes_per_second: std::num::NonZeroU64::new(64),
        });
        let get =
            |offset, length| source.fetch_range(&source.archive, ByteRange { offset, length });
        let mut parent = Box::pin(TILE.scope((15, x >> 1, y >> 1), get(at, 64)));
        let mut detail = Box::pin(TILE.scope((16, x, y), get(at + 64, 32)));
        assert!(poll(parent.as_mut()).is_pending());
        assert!(poll(detail.as_mut()).is_pending());
        let step = |c: &mut Controller, bytes, overage, ms| {
            c.advance(
                turn_limit(bytes),
                overage,
                Duration::from_millis(ms),
                [None, Some(&eye)],
            );
        };
        // A cache hit skips I/O only. Expansion, recovery and overlap with
        // the following upload must still fit the normal allowance.
        step(&mut c, 3072, 1, 0);
        assert!(c.last.recovery && poll(detail.as_mut()).is_pending());
        step(&mut c, 3071, 0, 0);
        assert_eq!(c.last.released, 0);
        assert!(poll(detail.as_mut()).is_pending());
        step(&mut c, 3072, 0, 0);
        assert!(c.last.rate_limited);
        assert_eq!((c.last.promoted, c.last.waiting, c.last.reused), (1, 1, 1));
        assert_eq!(
            (
                c.last.released_bytes,
                c.last.reused_bytes,
                c.last.estimated_bytes
            ),
            (0, 32, 1024)
        );
        assert!(poll(parent.as_mut()).is_pending());
        assert_eq!(c.last.stalled_reuse_bytes, 32);
        assert_eq!(detail.await.unwrap(), cached);
        assert_eq!(source.budget.stats().reads, 1);
        step(&mut c, 3072, 0, 750);
        assert!(!c.last.spacing && !c.last.rate_limited);
        assert_eq!(c.last.stalled_reuse_bytes, 0);
        assert_eq!((c.last.waiting, c.last.released_bytes), (0, 64));
        assert_eq!(parent.await.unwrap().len(), 64);
        assert_eq!(source.budget.stats().reads, 2);
    });
}

#[test]
fn only_one_visible_authorized_hit_can_pass_a_rate_stall() {
    use crate::transport::pacing::TILE;
    let (controller, s) = Controller::new();
    let mut c = controller.with_levels(Some((15, 16)));
    let (_dir, source, at) = open(&s, &["offline", "cache"]);
    let (_dir2, restricted, _) = open(&s, &["offline"]);
    let eye = crate::preview::tests::midtown_eye();
    let (x, y) = earth3d_core::lon_lat_to_tile_xy(-73.988, 40.755, 16);
    let (u, v) = earth3d_core::lon_lat_to_tile_xy(-74.1, 40.6, 16);
    c.resize_cache(128);
    step(&mut c);
    runtime().block_on(async {
        let bytes = read(&mut c, &source, at + 64, 32).await;
        let mut policy = crate::CityStreaming {
            prioritize_view: false,
            bytes_per_second: std::num::NonZeroU64::new(64),
        };
        c.configure(policy);
        let get =
            |offset, length| source.fetch_range(&source.archive, ByteRange { offset, length });
        let mut parent = Box::pin(TILE.scope((15, x >> 1, y >> 1), get(at, 64)));
        let mut away = Box::pin(TILE.scope((16, u, v), get(at + 64, 32)));
        let mut unlicensed = Box::pin(TILE.scope(
            (16, x, y),
            restricted.fetch_range(
                &restricted.archive,
                ByteRange {
                    offset: at + 64,
                    length: 32,
                },
            ),
        ));
        let mut first = Box::pin(TILE.scope((16, x, y), get(at + 64, 32)));
        let mut second = Box::pin(TILE.scope((16, x, y), get(at + 64, 32)));
        for job in [
            &mut parent,
            &mut away,
            &mut unlicensed,
            &mut first,
            &mut second,
        ] {
            assert!(poll(job.as_mut()).is_pending());
        }
        let step = |c: &mut Controller| c.advance(None, 0, Duration::ZERO, [Some(&eye), None]);
        step(&mut c);
        assert_eq!(c.last.released, 0);
        policy.prioritize_view = true;
        c.configure(policy);
        step(&mut c);
        assert_eq!((c.last.reused, c.last.waiting), (1, 4));
        assert!(poll(second.as_mut()).is_pending());
        assert_eq!(first.await.unwrap(), bytes);
        step(&mut c);
        assert_eq!((c.last.reused, c.last.waiting), (1, 3));
        assert_eq!(second.await.unwrap(), bytes);
        step(&mut c);
        assert!(c.last.rate_limited && c.last.released == 0);
        for job in [&mut parent, &mut away, &mut unlicensed] {
            assert!(poll(job.as_mut()).is_pending());
        }
        assert_eq!(source.budget.stats().reads, 1);
        assert_eq!(restricted.budget.stats().reads, 0);
    });
}
