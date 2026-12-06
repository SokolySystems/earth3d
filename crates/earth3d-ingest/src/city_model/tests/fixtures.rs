//! Byte-level fixtures: the tile containers and glTF flavours publishers serve, small enough
//! to read, and an offline cache to serve them from.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::http_cache::HttpCache;

const WGS84_A: f64 = 6_378_137.0;
const WGS84_E2: f64 = 0.006_694_379_990_141_316;

/// Earth-centred point of a geodetic position.
pub(super) fn ecef(lon_deg: f64, lat_deg: f64, height: f64) -> [f64; 3] {
    let (lon, lat) = (lon_deg.to_radians(), lat_deg.to_radians());
    let n = WGS84_A / (1.0 - WGS84_E2 * lat.sin().powi(2)).sqrt();
    [
        (n + height) * lat.cos() * lon.cos(),
        (n + height) * lat.cos() * lon.sin(),
        (n * (1.0 - WGS84_E2) + height) * lat.sin(),
    ]
}

/// A region volume over a box in degrees.
pub(super) fn region(w: f64, s: f64, e: f64, n: f64, heights: [f64; 2]) -> Value {
    json!([
        w.to_radians(),
        s.to_radians(),
        e.to_radians(),
        n.to_radians(),
        heights[0],
        heights[1]
    ])
}

fn padded(mut bytes: Vec<u8>, fill: u8) -> Vec<u8> {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(fill);
    }
    bytes
}

fn le(value: usize) -> [u8; 4] {
    u32::try_from(value).expect("fits u32").to_le_bytes()
}

/// Three vertices a few metres from the model origin, as little-endian `f32` triples.
pub(super) fn triangle_bytes() -> Vec<u8> {
    [[0.0_f32, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 0.0, -10.0]]
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// A version-2 binary glTF.
pub(super) fn glb(json: &Value, bin: &[u8]) -> Vec<u8> {
    let json = padded(serde_json::to_vec(json).expect("json"), b' ');
    let bin = padded(bin.to_vec(), 0);
    let mut out = b"glTF".to_vec();
    out.extend(le(2));
    out.extend(le(12 + 8 + json.len() + 8 + bin.len()));
    out.extend(le(json.len()));
    out.extend(b"JSON");
    out.extend(&json);
    out.extend(le(bin.len()));
    out.extend(b"BIN\0");
    out.extend(&bin);
    out
}

/// One triangle the way city-model exporters write it: a shader-technique material, the
/// default scene listed twice over the same node, and a per-vertex batch id.
pub(super) fn technique_glb() -> Vec<u8> {
    let mut bin = triangle_bytes();
    bin.extend([0.0_f32; 3].iter().flat_map(|v| v.to_le_bytes()));
    let json = json!({
        "asset": { "version": "2.0" },
        "extensionsUsed": ["KHR_techniques_webgl"],
        "extensionsRequired": ["KHR_techniques_webgl"],
        "extensions": { "KHR_techniques_webgl": {
            "techniques": [{ "uniforms": { "u_diffuse": { "type": 35666 } } }]
        } },
        "scene": 0,
        "scenes": [{ "nodes": [0] }, { "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{
            "attributes": { "POSITION": 0, "_BATCHID": 1 }, "material": 0
        }] }],
        "materials": [{ "extensions": { "KHR_techniques_webgl": {
            "technique": 0, "values": { "u_diffuse": [0.5, 0.25, 0.125, 1.0] }
        } } }],
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
            { "buffer": 0, "byteOffset": 36, "byteLength": 12 }
        ],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
              "min": [0.0, 0.0, -10.0], "max": [10.0, 0.0, 0.0] },
            { "bufferView": 1, "componentType": 5126, "count": 3, "type": "SCALAR" }
        ]
    });
    glb(&json, &bin)
}

/// A version-1 binary glTF (`KHR_binary_glTF`) of one triangle around `center`.
pub(super) fn legacy_glb(center: [f64; 3]) -> Vec<u8> {
    let scene = json!({
        "scene": "s",
        "scenes": { "s": { "nodes": ["n"] } },
        "nodes": { "n": { "meshes": ["m"] } },
        "meshes": { "m": { "primitives": [{ "attributes": { "POSITION": "a" } }] } },
        "accessors": { "a": {
            "bufferView": "v", "byteOffset": 0, "componentType": 5126, "count": 3, "type": "VEC3"
        } },
        "bufferViews": { "v": { "buffer": "binary_glTF", "byteOffset": 0, "byteLength": 36 } },
        "extensions": { "CESIUM_RTC": { "center": center } }
    });
    let scene = padded(serde_json::to_vec(&scene).expect("json"), b' ');
    let body = triangle_bytes();
    let mut out = b"glTF".to_vec();
    out.extend(le(1));
    out.extend(le(20 + scene.len() + body.len()));
    out.extend(le(scene.len()));
    out.extend(le(0));
    out.extend(&scene);
    out.extend(&body);
    out
}

/// A batched tile around `glb` with the given feature and batch tables.
pub(super) fn b3dm(feature_table: &Value, batch_table: &Value, glb: &[u8]) -> Vec<u8> {
    let feature = padded(serde_json::to_vec(feature_table).expect("json"), b' ');
    let batch = if batch_table.is_null() {
        Vec::new()
    } else {
        padded(serde_json::to_vec(batch_table).expect("json"), b' ')
    };
    let mut out = b"b3dm".to_vec();
    out.extend(le(1));
    out.extend(le(28 + feature.len() + batch.len() + glb.len()));
    out.extend(le(feature.len()));
    out.extend(le(0));
    out.extend(le(batch.len()));
    out.extend(le(0));
    out.extend(&feature);
    out.extend(&batch);
    out.extend(glb);
    out
}

/// A composite of `inner` tiles.
pub(super) fn cmpt(inner: &[Vec<u8>]) -> Vec<u8> {
    let body: usize = inner.iter().map(Vec::len).sum();
    let mut out = b"cmpt".to_vec();
    out.extend(le(1));
    out.extend(le(16 + body));
    out.extend(le(inner.len()));
    for tile in inner {
        out.extend(tile);
    }
    out
}

/// A vector tile header: a payload with no glTF form.
pub(super) fn vctr() -> Vec<u8> {
    let mut out = b"vctr".to_vec();
    out.extend(le(1));
    out.extend(le(12));
    out
}

/// A cache that answers only for the URLs seeded into it.
pub(super) struct Offline {
    pub root: PathBuf,
    pub cache: HttpCache,
}

impl Offline {
    pub(super) fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("earth3d_city_model_{name}_{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let cache = HttpCache::new(&root.join("cache")).expect("cache");
        Self { root, cache }
    }

    pub(super) fn seed(&self, url: &str, bytes: &[u8]) {
        let dir = self.root.join("cache").join("http");
        std::fs::create_dir_all(&dir).expect("cache dir");
        let key: String = Sha256::digest(url.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        std::fs::write(dir.join(format!("{key}.bin")), bytes).expect("seed");
    }

    pub(super) fn out_dir(&self) -> PathBuf {
        self.root.join("out")
    }
}

impl Drop for Offline {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

pub(super) fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).expect("file")).expect("json")
}
