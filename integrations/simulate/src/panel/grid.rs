use crate::{panel::Library, resources::APP};
use earth3d_core::{ArtifactKind, ArtifactRecord};
use earth3d_publish::{
    download::release::{MapScope, sign_resumable_release_blocking},
    hash_file_sha256,
};
use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use serde_json::json;
use std::{fs, path::Path};

pub(crate) const REGION: &str = "sample-city";
const FILE: &str = "buildings.pmtiles";

const PER_TILE: u32 = 1024;

fn tile(index: u32) -> Vec<u8> {
    use fast_mvt::{MvtCoord, MvtGeomType, MvtLayerBuilder};
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;
    let mut layer = MvtLayerBuilder::new("buildings").unwrap();
    for i in 0..PER_TILE {
        let id = u64::from(index * PER_TILE + i);
        let digest = ring::digest::digest(&ring::digest::SHA256, &id.to_le_bytes());
        let [a, b, c, d, h, ..] = *digest.as_ref() else {
            panic!("short digest")
        };
        let x = (i % 32) as i32 * 128 + i32::from(a % 32);
        let y = (i / 32) as i32 * 128 + i32::from(b % 32);
        let r = x + 32 + i32::from(c % 60);
        let t = y + 32 + i32::from(d % 60);
        let coords = [(x, y), (r, y), (r, t), (x, t), (x, y)].map(|(x, y)| MvtCoord { x, y });
        let mut feature = layer.feature_of(MvtGeomType::Polygon);
        feature
            .id(Some(id))
            .tag_uint("height", u64::from(h) + 5)
            .unwrap()
            .ring(coords, true)
            .unwrap();
        layer = feature.end();
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&layer.encode()).unwrap();
    encoder.finish().unwrap()
}

fn archive(path: &Path, edge: u32) -> ArtifactRecord {
    use pmtiles_write::{Compression, PmTilesWriter, TileCoord, TileId, TileType};
    let mut writer = PmTilesWriter::new(TileType::Mvt)
        .min_zoom(14)
        .max_zoom(14)
        .internal_compression(Compression::Gzip)
        .tile_compression(Compression::Gzip)
        .metadata(r#"{"format":"pbf"}"#)
        .create(fs::File::create(path).unwrap())
        .unwrap();
    let mut ids = (0..edge * edge)
        .map(|i| TileId::from(TileCoord::new(14, 4817 + i % edge, 6150 + i / edge).unwrap()))
        .collect::<Vec<_>>();
    ids.sort_unstable();
    for (index, id) in ids.into_iter().enumerate() {
        writer
            .add_raw_tile(TileCoord::from(id), &tile(index as u32))
            .unwrap();
    }
    writer.finalize().unwrap();
    let (size_bytes, sha256_hex) = hash_file_sha256(path).unwrap();
    ArtifactRecord {
        kind: ArtifactKind::Pmtiles,
        path: FILE.into(),
        size_bytes,
        sha256_hex,
        ipfs_cid: None,
    }
}

pub(crate) fn publish_grid(root: &Path, edge: u32) -> (Library, String) {
    publish_with_uses(root, edge, &["offline", "redistribute", "peer_share"])
}

pub(crate) fn publish_with_uses(root: &Path, edge: u32, uses: &[&str]) -> (Library, String) {
    publish_layers(root, edge, uses, None)
}

pub(crate) fn publish_layers(
    root: &Path,
    edge: u32,
    uses: &[&str],
    mesh: Option<fn(&Path) -> ArtifactRecord>,
) -> (Library, String) {
    let parent = root.join("publisher");
    let dir = parent.join(REGION);
    let keys = root.join("keys");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir(&keys).unwrap();
    let source = dir.join(FILE);
    let features = edge * edge * PER_TILE;
    let lon = |x: u32| f64::from(x) * 360. / 16384. - 180.;
    let lat = |y: u32| {
        (std::f64::consts::PI * (1. - f64::from(y) / 8192.))
            .sinh()
            .atan()
            .to_degrees()
    };
    let mut artifacts = vec![archive(&source, edge)];
    if let Some(build) = mesh {
        artifacts.push(build(&dir));
    }
    let mut layers = json!({});
    for layer in &artifacts {
        layers[&layer.path] = json!({"origin":"generated","uses":uses,"share_alike":false});
    }
    let manifest = json!({
        "schema_version":2, "region_id":REGION, "created_utc":"2026-01-01T00:00:00Z",
        "license":"CC0","attribution":"sample","bounds":[lon(4817),lat(6150+edge),lon(4817+edge),lat(6150)],
        "sources":[{"source":"sample","license":"CC0","reference":"local","feature_count":features}],
        "artifacts":artifacts,
        "stats":{"building_count":features,"building_part_count":0,"airport_clipped_count":0,
            "max_height_m":260.0,"pmtiles_tile_count":edge*edge,"tiles3d_glb_count":0}
    });
    let path = dir.join("manifest.json");
    fs::write(&path, manifest.to_string()).unwrap();
    let policy = json!({
        "region_id":REGION,"revision":1,"manifest_sha256":hash_file_sha256(&path).unwrap().1,
        "valid_from":"2000-01-01T00:00:00Z","expires":"9999-01-01T00:00:00Z",
        "layers":layers
    });
    let grant = root.join("policy.json");
    fs::write(&grant, policy.to_string()).unwrap();
    let key = root.join("key.der");
    fs::write(
        &key,
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .unwrap()
            .as_ref(),
    )
    .unwrap();
    let (_, public) = sign_resumable_release_blocking(&dir, &grant, &key).unwrap();
    let trust = json!({"region_id":REGION,"keys":[public],"min_revision":1});
    fs::write(keys.join(format!("{REGION}.json")), trust.to_string()).unwrap();
    let guest = Library::new(&root.join("guest"), &keys);
    let scope = if mesh.is_some() {
        MapScope::Compact
    } else {
        MapScope::Vector
    };
    guest.set_interest_blocking(APP, REGION, scope).unwrap();
    (guest, parent.to_str().unwrap().to_owned())
}
