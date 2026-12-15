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
            window,
            loader,
            prefix: format!("https://sim.earth3d/{name}/"),
        },
        calls,
    )
}

fn router(packs: Vec<Pack>) -> Router {
    Router {
        zoom: 13,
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
