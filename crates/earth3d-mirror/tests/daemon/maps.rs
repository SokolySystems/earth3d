use earth3d_core::{
    ArtifactKind, ArtifactRecord, BuildingClass, BuildingRecord, FootprintPolygon, GeoBbox, LonLat,
    RoofShape, SourceTier,
};
use earth3d_pack::{
    MeshTilesConfig, PmtilesBuildConfig, PmtilesBuildStats, build_mesh_archive,
    build_pmtiles_archive,
};
use earth3d_publish::{
    download::release::{MapScope, sign_resumable_release_blocking},
    hash_file_sha256,
    library::{Library, Source},
};
use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use serde_json::json;
use std::{fs, path::Path};

const REGION: &str = "model-city";
const VECTOR: &str = "buildings.pmtiles";
const MESH: &str = "landmarks.pmtiles";

fn building(i: u32) -> BuildingRecord {
    let digest = ring::digest::digest(&ring::digest::SHA256, &i.to_le_bytes());
    let d = digest.as_ref();
    let x = -74.0 + f64::from(i % 256) * 0.0003;
    let y = 40.7 + f64::from(i / 256) * 0.0003;
    let right = x + 0.0001 + f64::from(d[1]) * 0.0000005;
    let top = y + 0.0001 + f64::from(d[2]) * 0.0000005;
    let p = |lon, lat| LonLat { lon, lat };
    BuildingRecord {
        id: format!("example-{i}"),
        source: "generated".into(),
        tier: SourceTier::Tier1MunicipalLod2,
        parent_id: None,
        is_part: false,
        has_parts: false,
        footprint: FootprintPolygon {
            exterior: vec![p(x, y), p(right, y), p(right, top), p(x, top)],
            interiors: Vec::new(),
        },
        height_m: f32::from(d[0]) + 7.,
        min_height_m: 0.,
        ground_elev_m: 8.,
        skirt_depth_m: 3.,
        num_floors: Some(24),
        floor_height_m: 3.75,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.,
        roof_direction_deg: None,
        roof_rgb: [145, 150, 155],
        facade_rgb: None,
        facade_style_id: 1,
        class: BuildingClass::Skyscraper,
        explicit_lod2: None,
    }
}

fn artifact(kind: ArtifactKind, path: &str, stats: PmtilesBuildStats) -> ArtifactRecord {
    ArtifactRecord {
        kind,
        path: path.into(),
        size_bytes: stats.size_bytes,
        sha256_hex: stats.sha256_hex,
        ipfs_cid: None,
    }
}

fn compile(dir: &Path, count: u32) -> u64 {
    let city: Vec<_> = (0..count).map(building).collect();
    let bounds = GeoBbox::new(-74.0, 40.7, -73.92, 40.78).unwrap();
    let vector = build_pmtiles_archive(
        &city,
        bounds,
        &PmtilesBuildConfig {
            title: "City".into(),
            attribution: "generated".into(),
            ..Default::default()
        },
        &dir.join(VECTOR),
    )
    .unwrap();
    let mesh = build_mesh_archive(
        &city,
        bounds,
        &MeshTilesConfig::new("City".into(), "generated".into()),
        &dir.join(MESH),
    )
    .unwrap();
    let bytes = vector.size_bytes + mesh.size_bytes;
    let tiles = vector.tile_count;
    let manifest = json!({
        "schema_version":2,"region_id":REGION,"created_utc":"2026-01-01T00:00:00Z",
        "license":"CC0","attribution":"generated","bounds":[-74.0,40.7,-73.92,40.78],
        "sources":[{"source":"generated","license":"CC0","reference":"local","feature_count":count}],
        "artifacts":[artifact(ArtifactKind::Pmtiles,VECTOR,vector),artifact(ArtifactKind::MeshPmtiles,MESH,mesh)],
        "stats":{"building_count":count,"building_part_count":0,"airport_clipped_count":0,"max_height_m":city.iter().map(|b| b.height_m).fold(0.0, f32::max),"pmtiles_tile_count":tiles,"tiles3d_glb_count":0}
    });
    fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    bytes
}

pub(super) fn prepare(root: &Path, count: u32) -> u64 {
    let dist = root.join("origin").join(REGION);
    fs::create_dir_all(&dist).unwrap();
    let bytes = compile(&dist, count);
    let grant = json!({"origin":"generated","uses":["offline","peer_share","redistribute"],"share_alike":false});
    let policy = json!({
        "region_id":REGION,"revision":1,"manifest_sha256":hash_file_sha256(&dist.join("manifest.json")).unwrap().1,
        "valid_from":"2000-01-01T00:00:00Z","expires":"9999-01-01T00:00:00Z",
        "layers":{(VECTOR):grant,(MESH):grant}
    });
    let file = root.join("policy.json");
    fs::write(&file, policy.to_string()).unwrap();
    let key = root.join("signing.der");
    fs::write(
        &key,
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .unwrap()
            .as_ref(),
    )
    .unwrap();
    let (_, pubkey) = sign_resumable_release_blocking(&dist, &file, &key).unwrap();
    let trust = json!({"region_id":REGION,"keys":[pubkey],"min_revision":1});
    for name in ["host", "viewer", "simulator"] {
        let dir = root.join(name);
        let keys = dir.join("keys");
        fs::create_dir_all(&keys).unwrap();
        fs::write(keys.join(format!("{REGION}.json")), trust.to_string()).unwrap();
        let lib = Library::new(&dir, &keys);
        if name == "host" {
            lib.sync_blocking(
                "nas",
                REGION,
                MapScope::Compact,
                Source::Publisher(root.join("origin").to_str().unwrap()),
            )
            .unwrap();
        } else {
            lib.set_interest_blocking(name, REGION, MapScope::Compact)
                .unwrap();
        }
    }
    fs::remove_file(dist.join(VECTOR)).unwrap();
    fs::remove_file(dist.join(MESH)).unwrap();
    bytes
}

pub(super) fn verify(root: &Path, name: &str) {
    let dir = root.join(name);
    let map = Library::new(&dir, &dir.join("keys"))
        .open_blocking(name, REGION)
        .unwrap();
    assert_eq!(map.verified().scope(), MapScope::Compact);
    assert_eq!(map.verified().manifest().artifacts.len(), 2);
}
