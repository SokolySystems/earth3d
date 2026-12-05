//! Minimal MVT reader for asserting on the tiles the encoder writes.

use std::collections::BTreeMap;
use std::io::Read;

use pmtiles::TileId;

/// Minimal protobuf reader: `(field, wire type, varint value, length-delimited bytes)`.
fn fields(mut buf: &[u8]) -> Vec<(u64, u64, u64, &[u8])> {
    fn varint(buf: &mut &[u8]) -> u64 {
        let (mut value, mut shift) = (0_u64, 0);
        while let Some((&byte, rest)) = buf.split_first() {
            *buf = rest;
            value |= u64::from(byte & 0x7f) << shift;
            shift += 7;
            if byte & 0x80 == 0 {
                break;
            }
        }
        value
    }
    let mut out = Vec::new();
    while !buf.is_empty() {
        let key = varint(&mut buf);
        let (field, wire) = (key >> 3, key & 7);
        match wire {
            0 => out.push((field, wire, varint(&mut buf), &[][..])),
            2 => {
                let len = varint(&mut buf) as usize;
                let (bytes, rest) = buf.split_at(len);
                buf = rest;
                out.push((field, wire, 0, bytes));
            }
            5 => {
                let (bytes, rest) = buf.split_at(4);
                buf = rest;
                out.push((field, wire, 0, bytes));
            }
            _ => {
                let (bytes, rest) = buf.split_at(8);
                buf = rest;
                out.push((field, wire, 0, bytes));
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Text(String),
    Number(f64),
    Flag(bool),
}

fn decode_value(bytes: &[u8]) -> Value {
    let (field, _, varint, payload) = fields(bytes)[0];
    match field {
        1 => Value::Text(String::from_utf8_lossy(payload).into_owned()),
        2 => Value::Number(f64::from(f32::from_le_bytes(
            payload.try_into().expect("f32"),
        ))),
        3 => Value::Number(f64::from_le_bytes(payload.try_into().expect("f64"))),
        6 => Value::Number(((varint >> 1) as i64 ^ -((varint & 1) as i64)) as f64),
        7 => Value::Flag(varint != 0),
        _ => Value::Number(varint as f64),
    }
}

type Feature = (u64, BTreeMap<String, Value>);

/// Every feature of every tile, keyed by layer name, as `(geometry type, attributes)`.
pub(super) fn decode_tiles(tiles: &[(TileId, Vec<u8>)]) -> BTreeMap<String, Vec<Feature>> {
    let mut layers: BTreeMap<String, Vec<Feature>> = BTreeMap::new();
    for (_, gz) in tiles {
        let mut mvt = Vec::new();
        flate2::read::GzDecoder::new(gz.as_slice())
            .read_to_end(&mut mvt)
            .expect("gunzip tile");
        for (_, _, _, layer) in fields(&mvt).into_iter().filter(|f| f.0 == 3) {
            let parts = fields(layer);
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            let name = parts
                .iter()
                .find(|f| f.0 == 1)
                .map(|f| text(f.3))
                .expect("name");
            let keys: Vec<String> = parts
                .iter()
                .filter(|f| f.0 == 3)
                .map(|f| text(f.3))
                .collect();
            let values: Vec<Value> = parts
                .iter()
                .filter(|f| f.0 == 4)
                .map(|f| decode_value(f.3))
                .collect();
            for feature in parts.iter().filter(|f| f.0 == 2) {
                let parts = fields(feature.3);
                let geom_type = parts.iter().find(|f| f.0 == 3).map_or(0, |f| f.2);
                let mut tags = parts.iter().find(|f| f.0 == 2).map_or(&[][..], |f| f.3);
                let mut attrs = BTreeMap::new();
                while !tags.is_empty() {
                    let pair = fields_packed(&mut tags);
                    attrs.insert(keys[pair.0].clone(), values[pair.1].clone());
                }
                layers
                    .entry(name.clone())
                    .or_default()
                    .push((geom_type, attrs));
            }
        }
    }
    layers
}

/// Reads one `(key index, value index)` pair of a packed tag list.
fn fields_packed(buf: &mut &[u8]) -> (usize, usize) {
    let mut next = || {
        let (mut value, mut shift) = (0_usize, 0);
        while let Some((&byte, rest)) = buf.split_first() {
            *buf = rest;
            value |= usize::from(byte & 0x7f) << shift;
            shift += 7;
            if byte & 0x80 == 0 {
                break;
            }
        }
        value
    };
    (next(), next())
}
