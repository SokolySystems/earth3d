//! Account for physical reads separately from the number of visible tile jobs.
//! Directory inspection uses an independent budget outside the measured frames.
use super::*;
use pmtiles::{TileCoord, TileId};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::mpsc,
};

pub(super) struct Ledger(mpsc::Receiver<(String, u64, u64)>);

impl Ledger {
    pub(super) fn watch(budget: &ReadBudget) -> Self {
        let (tx, rx) = mpsc::sync_channel(4096);
        budget.observe_ranges(tx);
        Self(rx)
    }

    pub(super) fn finish_blocking(&self, region: &Region, day: &Value) -> Value {
        let mut files = BTreeMap::<String, Vec<(u64, u64)>>::new();
        for (archive, offset, length) in self.0.try_iter() {
            files.entry(archive).or_default().push((offset, length));
        }
        let count: usize = files.values().map(Vec::len).sum();
        let bytes: u64 = files.values().flatten().map(|(_, n)| n).sum();
        assert_eq!(day["reads"], count);
        assert_eq!(day["bytes"], bytes);
        let mut result = json!({});
        for (url, mut ranges) in files {
            let path = url.strip_prefix("https://sim.earth3d").unwrap();
            let kind = region.map.archive_for_path(path).unwrap();
            let payload = region.map.tile_payload(kind).unwrap();
            let budget = ReadBudget::new(1, 8 << 20).unwrap();
            let reader = crate::transport::reader_blocking(&region.map, &budget, kind).unwrap();
            let mut levels = BTreeMap::new();
            if reader.get_header().leaf_length() == 0 {
                for entry in reader.entries() {
                    let e = entry.unwrap();
                    let z = TileCoord::from(TileId::new(e.tile_id()).unwrap()).z();
                    levels.insert(payload.start + e.offset(), (z, u64::from(e.length())));
                }
            }
            ranges.sort_unstable();
            let mut seen = BTreeSet::new();
            let mut adjacent = 0_usize;
            let mut joined = 0_usize;
            let mut end = None;
            let mut by_zoom = BTreeMap::<u8, (usize, u64)>::new();
            let mut metadata = 0_usize;
            for &(offset, length) in &ranges {
                if !payload.contains(&offset) {
                    metadata = metadata.wrapping_add(1);
                    continue;
                }
                if end == Some(offset) {
                    adjacent = adjacent.wrapping_add(1);
                }
                end = Some(offset + length);
                let mut cursor = offset;
                for (&start, &(z, n)) in levels.range(offset..offset + length) {
                    assert_eq!(start, cursor, "read crossed an unrequested gap");
                    if start != offset {
                        joined = joined.wrapping_add(1);
                    }
                    cursor = cursor.saturating_add(n);
                    let row = by_zoom.entry(z).or_default();
                    row.0 = row.0.wrapping_add(1);
                    row.1 = row.1.saturating_add(n);
                }
                if !levels.is_empty() {
                    assert_eq!(cursor, offset + length, "read ended inside a tile");
                }
                seen.insert((offset, length));
            }
            result[format!("{kind:?}")] = json!({"metadata_reads":metadata,"payload_reads":ranges.len()-metadata,
                "repeated_payloads":ranges.len()-metadata-seen.len(),"adjacent":adjacent,
                "joined": (!levels.is_empty()).then_some(joined),
                "tiles_and_bytes_by_zoom":by_zoom,"physical_ranges":ranges});
        }
        result
    }
}
