use super::*;
use gltf::binary::{Glb, Header};
use serde_json::Value;
use std::borrow::Cow;

fn source(nodes: Value, indices: [u8; 3]) -> Vec<u8> {
    let mut bin: Vec<_> = [
        0.0_f32, 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 1., 0., 0., 1.,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .collect();
    bin.extend(indices);
    let doc = json!({
        "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":nodes,
        "buffers":[{"byteLength":bin.len()}],
        "bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":36},
            {"buffer":0,"byteOffset":72,"byteLength":3}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"},
            {"bufferView":2,"componentType":5121,"count":3,"type":"SCALAR"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1},"indices":2,"material":0}]}],
        "materials":[{"pbrMetallicRoughness":{"baseColorFactor":[0.1,0.6,0.8,1]}}]
    });
    Glb {
        header: Header {
            magic: *b"glTF",
            version: 2,
            length: 0,
        },
        json: Cow::Owned(doc.to_string().into_bytes()),
        bin: Some(Cow::Owned(bin)),
    }
    .to_vec()
    .unwrap()
}

fn document(bytes: &[u8]) -> Value {
    serde_json::from_slice(&Glb::from_slice(bytes).unwrap().json).unwrap()
}

#[test]
fn bakes_hierarchy_winding_and_linear_color_without_building_attributes() {
    let input = source(
        json!([{"translation":[1,2,3],"children":[1]},{"mesh":0,"scale":[-2,1,1]}]),
        [0, 1, 2],
    );
    let path = Path::new("mirror.glb");
    assert!(import::parse(path, &input, true).is_err());
    let model = import::parse(path, &input, false).unwrap();
    assert_eq!(model.mesh.positions[1], [-1., 2., 3.]);
    assert_eq!(model.mesh.indices, [0, 2, 1]);
    assert_eq!(model.mesh.colors[0], [26, 153, 204, 255]);
    let output = document(&encode(model).unwrap());
    assert_eq!(
        output["meshes"][0]["primitives"][0]["attributes"],
        json!({"POSITION":0,"NORMAL":1,"COLOR_0":2})
    );
    let scale = &output["nodes"][0]["scale"];
    assert_eq!(scale[0], scale[1]);
    assert_eq!(scale[0], scale[2]);
}

#[test]
fn refuses_cycles_degenerate_transforms_and_bad_indices() {
    for bytes in [
        source(json!([{"mesh":0,"children":[0]}]), [0, 1, 2]),
        source(json!([{"mesh":0,"scale":[1,0,1]}]), [0, 1, 2]),
        source(json!([{"mesh":0}]), [0, 1, 3]),
    ] {
        assert!(import::parse(Path::new("bad.glb"), &bytes, false).is_err());
    }
}

#[test]
fn cli_places_both_lods_in_one_frame_without_overwriting_an_install() {
    let root = std::env::temp_dir().join(format!("earth3d-wheel-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let coarse = root.join("far.glb");
    let fine = root.join("near.glb");
    let out = root.join("tiles");
    fs::write(
        &coarse,
        source(json!([{"mesh":0,"translation":[0,0,1]}]), [0, 1, 2]),
    )
    .unwrap();
    fs::write(
        &fine,
        source(
            json!([{"children":[1,2],"translation":[0,0,1]},
        {"mesh":0},{"mesh":0,"translation":[1,0,0]}]),
            [0, 1, 2],
        ),
    )
    .unwrap();
    let run = |error: &str| {
        let args = command()
            .try_get_matches_from([
                "pack-landmark",
                "--origin",
                "0,0,2",
                "--coarse",
                coarse.to_str().unwrap(),
                "--fine",
                fine.to_str().unwrap(),
                "--instances",
                "--night-palette",
                "[[[255,255,255],[8,50,220]]]",
                "--error-m",
                error,
                "--out-dir",
                out.to_str().unwrap(),
            ])
            .unwrap();
        run_blocking(&args)
    };
    assert!(run("0.5").is_err());
    assert!(!out.exists());
    run("1").unwrap();
    let tile: Value = serde_json::from_slice(&fs::read(out.join("tileset.json")).unwrap()).unwrap();
    let parent = &tile["root"];
    assert_eq!(
        parent["extras"]["earth3d_night_palette"],
        json!([[[255, 255, 255], [8, 50, 220]]])
    );
    assert_eq!(parent["refine"], "REPLACE");
    assert_eq!(parent["transform"][12], 6378139.0);
    assert_eq!(parent["boundingVolume"]["sphere"][1], -1.0);
    assert_eq!(
        parent["boundingVolume"],
        parent["children"][0]["boundingVolume"]
    );
    assert_eq!(parent["children"][0]["geometricError"], 0);
    let path = out.join("fine.glb");
    let bytes = fs::read(&path).unwrap();
    let glb = document(&bytes);
    assert_eq!(
        glb["extensionsRequired"],
        json!(["EXT_mesh_gpu_instancing"])
    );
    let trs = &glb["nodes"][0]["extensions"]["EXT_mesh_gpu_instancing"]["attributes"];
    for attr in ["TRANSLATION", "ROTATION", "SCALE"] {
        assert_eq!(
            glb["accessors"][trs[attr].as_u64().unwrap() as usize]["count"],
            2
        );
    }
    assert!(run("2").is_err());
    assert_eq!(fs::read(path).unwrap(), bytes);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn instance_cost_tracks_drawn_triangles_without_expanding_index_buffers() {
    let input = source(json!([{"mesh":0,"children":[1]},{"mesh":0}]), [0, 1, 2]);
    let model = import::parse(Path::new("repeated.glb"), &input, true).unwrap();
    assert_eq!(model.index_count, 6);
    assert_eq!(model.parts.len(), 1);
    assert!(model.mesh.indices.is_empty());
    assert_eq!(model.parts.values().next().unwrap().indices.len(), 3);
}

#[test]
fn disallows_external_resources_invalid_ranges_and_material_loss() {
    let input = source(json!([{"mesh":0}]), [0, 1, 2]);
    for (path, value) in [
        (
            "/buffers/0",
            json!({"byteLength":75,"uri":"file:///missing.bin"}),
        ),
        ("/accessors/0/count", json!(0)),
        ("/accessors/0/count", json!(999999)),
        ("/materials/0", json!({"alphaMode":"BLEND"})),
        ("/materials/0", json!({"emissiveFactor":[0,0,1]})),
    ] {
        let mut glb = Glb::from_slice(&input).unwrap();
        let mut doc = document(&input);
        *doc.pointer_mut(path).unwrap() = value;
        glb.json = Cow::Owned(doc.to_string().into_bytes());
        assert!(
            import::parse(Path::new("unsupported.glb"), &glb.to_vec().unwrap(), false).is_err()
        );
    }
}

#[test]
fn reject_ambiguous_or_unbounded_night_palettes() {
    for bad in [
        "[]",
        "[[[0,0,1],[0,0,0]],[[0,0,1],[255,0,0]]]",
        "[[[1,0,2],[256,0,0]]]",
        "[[[1,2],[2,3,4]]]",
    ] {
        assert!(night_palette(bad).is_err(), "{bad}");
    }
    let mut pairs: Vec<_> = (0..8).map(|i| [[i, 1, 2], [5, 6, 7]]).collect();
    assert_eq!(night_palette(&json!(pairs).to_string()).unwrap(), pairs);
    pairs.push([[8, 1, 2], [5, 6, 7]]);
    assert!(night_palette(&json!(pairs).to_string()).is_err());
}
