use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone)]
struct Source {
    calls: Arc<AtomicUsize>,
    status: u16,
}

#[async_trait::async_trait]
impl HttpClient for Source {
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceFetchError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        match self.status {
            200 => Ok(url.as_bytes().to_vec()),
            404 => Err(SourceFetchError::not_found(url)),
            status => Err(SourceFetchError::http_response(
                url,
                status,
                std::io::Error::other("rejected read"),
            )),
        }
    }
}

fn pack(x: u32, status: u16, name: &str) -> (Pack, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let bounds = earth3d_core::tile_bounds(13, x, 3077);
    let window = Window::new(bounds, 13).unwrap().around(x, 3077, 0).unwrap();
    let loader = SharedLoader::new(Source {
        calls: calls.clone(),
        status,
    });
    (
        Pack {
            windows: vec![(13, window)],
            loader,
            prefix: format!("https://sim.earth3d/{name}/"),
        },
        calls,
    )
}

fn router(packs: Vec<Pack>) -> Router {
    Router {
        packs: packs.into(),
        catalog: CatalogTileLoader::new(Arc::new(CatalogScenery::new())),
    }
}

#[test]
fn gaps_and_invalid_paths_never_open_either_archive() {
    let (west, a) = pack(2415, 200, "west");
    let (east, b) = pack(2418, 200, "east");
    let route = router(vec![west, east]);
    let get = |path: &str| pollster::block_on(route.fetch(&format!("{PREFIX}{path}")));
    for path in [
        "13/2416/3077",
        "13/2415/3076",
        "12/2415/3077",
        "13/2418/3077?key=x",
        "../13/2418/3077",
        "13/02415/3077",
        "13/8192/3077",
        "13/2415/3077/",
    ] {
        assert!(get(path).unwrap_err().is_not_found());
    }
    assert_eq!(
        get("13/2418/3077").unwrap(),
        b"https://sim.earth3d/east/13/2418/3077"
    );
    assert_eq!(a.load(Ordering::Relaxed), 0);
    assert_eq!(b.load(Ordering::Relaxed), 1);
}

#[test]
fn overlaps_choose_one_owner_and_only_sparse_tiles_fall_through() {
    for status in [200, 404, 413, 416] {
        let (local, a) = pack(2415, status, "local");
        let (wide, b) = pack(2415, 200, "wide");
        let route = router(vec![local, wide]);
        let result = pollster::block_on(route.fetch(&format!("{PREFIX}13/2415/3077")));
        match status {
            200 => assert_eq!(result.unwrap(), b"https://sim.earth3d/local/13/2415/3077"),
            404 => assert_eq!(result.unwrap(), b"https://sim.earth3d/wide/13/2415/3077"),
            _ => assert!(!result.unwrap_err().is_not_found()),
        }
        assert_eq!(a.load(Ordering::Relaxed), 1);
        assert_eq!(b.load(Ordering::Relaxed), usize::from(status == 404));
    }
}

#[test]
fn secondary_eye_promotes_an_in_view_payload_and_aged_work_gets_its_turn() {
    use crate::{
        CityStreaming,
        transport::pacing::{Controller, TILE},
    };
    use maplibre::io::source_client::ByteRange;
    use std::task::{Context, Waker};
    let (mut c, s) = Controller::new();
    c.configure(CityStreaming {
        prioritize_view: true,
        bytes_per_second: std::num::NonZeroU64::new(4),
    });
    let eye = crate::preview::tests::midtown_eye();
    let step =
        |c: &mut Controller, ms| c.advance(None, 0, Duration::from_millis(ms), [None, Some(&eye)]);
    let mut cx = Context::from_waker(Waker::noop());
    let gate = s.gate(BuildingFormat::Mvt, 100..200);
    let fetch = |lon, lat| {
        let (x, y) = earth3d_core::lon_lat_to_tile_xy(lon, lat, 15);
        Box::pin(TILE.scope(
            (15, x, y),
            gate.wait(ByteRange {
                offset: 100,
                length: 1,
            }),
        ))
    };
    step(&mut c, 0);
    let mut old = fetch(-74.1, 40.6);
    let mut visible = fetch(-73.988, 40.755);
    assert!(old.as_mut().poll(&mut cx).is_pending());
    assert!(visible.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 0);
    assert_eq!(c.last.promoted, 1);
    assert!(visible.as_mut().poll(&mut cx).is_ready());
    assert!(old.as_mut().poll(&mut cx).is_pending());
    let mut next = fetch(-73.982, 40.761);
    assert!(next.as_mut().poll(&mut cx).is_pending());
    step(&mut c, 1000);
    assert!(old.as_mut().poll(&mut cx).is_ready());
    assert!(next.as_mut().poll(&mut cx).is_pending());
    assert_eq!(c.last.promoted, 0);
}

#[test]
fn adjacent_levels_only_serve_coordinates_inside_their_own_window() {
    let (mut city, calls) = pack(2415, 200, "compact");
    let bounds = earth3d_core::tile_bounds(14, 4831, 6154);
    city.windows.push((
        14,
        Window::new(bounds, 14)
            .unwrap()
            .around(4831, 6154, 0)
            .unwrap(),
    ));
    let route = router(vec![city]);
    let get = |path: &str| pollster::block_on(route.fetch(&format!("{PREFIX}{path}")));
    for path in ["13/2415/3077", "14/4831/6154"] {
        let bytes = get(path).unwrap();
        assert_eq!(
            bytes,
            format!("https://sim.earth3d/compact/{path}").as_bytes()
        );
    }
    for path in [
        "14/2415/3077",
        "13/4831/6154",
        "15/4831/6154",
        "14/4830/6154",
    ] {
        assert!(get(path).unwrap_err().is_not_found());
    }
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}
