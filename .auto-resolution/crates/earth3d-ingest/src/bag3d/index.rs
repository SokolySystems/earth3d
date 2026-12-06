//! FlatGeobuf reader for the official 3DBAG `tile_index.fgb` (tile rectangles in EPSG:28992).

use super::error::Bag3dError;
use super::flatbuf::Buf;

const RD_EPSG: i32 = 28992;
const MAGIC: [u8; 4] = [0x66, 0x67, 0x62, 0x03];
const MAGIC_LEN: usize = 8;
/// Bytes per packed R-tree node: four f64 bounds plus a u64 offset.
const RTREE_NODE_BYTES: u64 = 40;
const DEFAULT_NODE_SIZE: u16 = 16;

/// Axis-aligned rectangle in RD metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RdRect {
    pub(super) min_x: f64,
    pub(super) min_y: f64,
    pub(super) max_x: f64,
    pub(super) max_y: f64,
}

impl RdRect {
    pub(super) fn overlaps(&self, other: &Self) -> bool {
        self.min_x < other.max_x
            && self.max_x > other.min_x
            && self.min_y < other.max_y
            && self.max_y > other.min_y
    }
}

/// One downloadable CityJSON tile.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct TileEntry {
    pub(super) tile_id: String,
    pub(super) download_url: String,
    pub(super) sha256: String,
    pub(super) rect: RdRect,
}

struct Column<'a> {
    name: &'a str,
    kind: u8,
}

pub(super) fn parse_tile_index(bytes: &[u8], url: &str) -> Result<Vec<TileEntry>, Bag3dError> {
    let fail = |reason: &str| Bag3dError::Index {
        url: url.to_string(),
        reason: reason.to_string(),
    };
    if bytes.get(..MAGIC.len()) != Some(&MAGIC[..]) {
        return Err(fail("missing FlatGeobuf v3 magic bytes"));
    }
    let header_len = Buf(bytes)
        .u32_at(MAGIC_LEN)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| fail("truncated header size"))?;
    let header_start = MAGIC_LEN + 4;
    let header_buf = bytes
        .get(header_start..header_start.saturating_add(header_len))
        .ok_or_else(|| fail("header extends past end of file"))?;
    let header = Buf(header_buf)
        .root()
        .ok_or_else(|| fail("unreadable header table"))?;

    let crs = header.table_field(10).and_then(|c| c.i32_field(1));
    if crs != Some(RD_EPSG) {
        return Err(fail(&format!(
            "tile rectangles must be EPSG:{RD_EPSG}, index declares {crs:?}"
        )));
    }
    let columns: Vec<Column<'_>> = header
        .table_vec_field(7)
        .ok_or_else(|| fail("no attribute columns"))?
        .into_iter()
        .map(|c| Column {
            name: c.str_field(0).unwrap_or(""),
            kind: c.u8_field(1).unwrap_or(0),
        })
        .collect();
    let count = header
        .u64_field(8)
        .ok_or_else(|| fail("no feature count"))?;
    let node_size = header.u16_field(9).unwrap_or(DEFAULT_NODE_SIZE);
    let features_start = header_start
        .checked_add(header_len)
        .and_then(|p| p.checked_add(usize::try_from(rtree_bytes(count, node_size)).ok()?))
        .ok_or_else(|| fail("spatial index size overflows"))?;
    read_features(bytes, features_start, count, &columns).ok_or_else(|| fail("malformed feature"))
}

/// Size of the packed Hilbert R-tree that precedes the features, per the FlatGeobuf spec.
fn rtree_bytes(count: u64, node_size: u16) -> u64 {
    if node_size < 2 || count == 0 {
        return 0;
    }
    let node_size = u64::from(node_size);
    let mut level = count;
    let mut nodes = count;
    loop {
        level = level.div_ceil(node_size);
        nodes = nodes.saturating_add(level);
        if level == 1 {
            break;
        }
    }
    nodes.saturating_mul(RTREE_NODE_BYTES)
}

fn read_features(
    bytes: &[u8],
    start: usize,
    count: u64,
    columns: &[Column<'_>],
) -> Option<Vec<TileEntry>> {
    let mut pos = start;
    let mut out = Vec::new();
    for _ in 0..count {
        let len = usize::try_from(Buf(bytes).u32_at(pos)?).ok()?;
        let body_start = pos.checked_add(4)?;
        let body = bytes.get(body_start..body_start.checked_add(len)?)?;
        out.push(read_feature(body, columns)?);
        pos = body_start.checked_add(len)?;
    }
    Some(out)
}

fn read_feature(body: &[u8], columns: &[Column<'_>]) -> Option<TileEntry> {
    let feature = Buf(body).root()?;
    let xy = feature.table_field(0)?.bytes_field(1, 8)?;
    let mut rect = RdRect {
        min_x: f64::INFINITY,
        min_y: f64::INFINITY,
        max_x: f64::NEG_INFINITY,
        max_y: f64::NEG_INFINITY,
    };
    let coords = Buf(xy);
    for i in 0..xy.len() / 16 {
        let x = coords.f64_at(i * 16)?;
        let y = coords.f64_at(i * 16 + 8)?;
        rect.min_x = rect.min_x.min(x);
        rect.max_x = rect.max_x.max(x);
        rect.min_y = rect.min_y.min(y);
        rect.max_y = rect.max_y.max(y);
    }
    if !(rect.min_x <= rect.max_x && rect.min_y <= rect.max_y) {
        return None;
    }
    let props = feature.bytes_field(1, 1)?;
    let (mut tile_id, mut url, mut sha) = (None, None, None);
    for (name, value) in string_properties(props, columns)? {
        match name {
            "tile_id" => tile_id = Some(value),
            "cj_download" => url = Some(value),
            "cj_sha256" => sha = Some(value),
            _ => {}
        }
    }
    Some(TileEntry {
        tile_id: tile_id?,
        download_url: url?,
        sha256: sha?,
        rect,
    })
}

/// Decodes the FlatGeobuf property blob, returning string-typed values by column name.
fn string_properties<'a>(
    props: &'a [u8],
    columns: &[Column<'a>],
) -> Option<Vec<(&'a str, String)>> {
    let buf = Buf(props);
    let mut pos = 0;
    let mut out = Vec::new();
    while pos < props.len() {
        let column = columns.get(usize::from(buf.u16_at(pos)?))?;
        pos += 2;
        let width = match column.kind {
            0..=2 => 1,
            3 | 4 => 2,
            5 | 6 | 9 => 4,
            7 | 8 | 10 => 8,
            _ => {
                let len = usize::try_from(buf.u32_at(pos)?).ok()?;
                let text = props.get(pos + 4..(pos + 4).checked_add(len)?)?;
                if column.kind == 11 {
                    out.push((column.name, String::from_utf8_lossy(text).into_owned()));
                }
                pos += 4 + len;
                continue;
            }
        };
        pos += width;
    }
    Some(out)
}

/// Tiles whose rectangle overlaps `area`, ordered by tile id for reproducible output.
pub(super) fn select_tiles<'a>(entries: &'a [TileEntry], area: &RdRect) -> Vec<&'a TileEntry> {
    let mut hits: Vec<&TileEntry> = entries.iter().filter(|t| t.rect.overlaps(area)).collect();
    hits.sort_by(|a, b| a.tile_id.cmp(&b.tile_id));
    hits
}

#[cfg(test)]
pub(super) fn rtree_size_for_tests(count: u64, node_size: u16) -> u64 {
    rtree_bytes(count, node_size)
}
