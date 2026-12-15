//! Compare physical PMTiles payload reads, keeping the cost of concurrent
//! metadata opens visible without depending on task completion order.
use super::*;

pub(super) struct Reads {
    requests: std::sync::mpsc::Receiver<(String, u64, u64)>,
    before: ReadStats,
}

impl Reads {
    pub(super) fn watch(preview: &Preview) -> Self {
        let (tx, requests) = std::sync::mpsc::sync_channel(256);
        preview.budget.observe_ranges(tx);
        Self {
            requests,
            before: preview.read_stats(),
        }
    }

    pub(super) fn finish(self, preview: &Preview, root: [u64; 2]) -> Value {
        let mut headers = 0u64;
        let mut directories = 0u64;
        let mut tiles = vec![];
        let mut total = 0;
        let mut archive = None;
        for (source, offset, length) in self.requests.try_iter() {
            assert_eq!(archive.get_or_insert_with(|| source.clone()), &source);
            total += length;
            match [offset, length] {
                [0, 127] => headers = headers.wrapping_add(1),
                pair if pair == root => directories = directories.wrapping_add(1),
                pair => tiles.push(pair),
            }
        }
        let stats = preview.read_stats();
        assert_eq!(stats.failed, self.before.failed);
        assert_eq!(total, stats.bytes - self.before.bytes);
        assert_eq!(
            headers + directories + tiles.len() as u64,
            stats.reads - self.before.reads
        );
        // At most one open per requested tile. A cached directory and a
        // cached header may become visible to concurrent requests separately.
        assert!((1..=tiles.len() as u64).contains(&headers));
        assert!((1..=tiles.len() as u64).contains(&directories));
        tiles.sort_unstable();
        json!({"headers":headers, "directories":directories, "root_range":root,
            "payload":{"archive":archive,"ranges":tiles}})
    }
}

pub(super) fn root_blocking(region: &Region) -> [u64; 2] {
    let budget = ReadBudget::new(1, 512 << 10).unwrap();
    let reader =
        transport::reader_blocking(&region.map, &budget, earth3d_core::ArtifactKind::Pmtiles)
            .unwrap();
    let header = reader.get_header();
    assert_eq!(header.leaf_length(), 0);
    [header.root_offset(), header.root_length()]
}
