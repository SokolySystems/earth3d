use super::*;
use gltf::binary::{Glb, Header};
use serde_json::{Value, json};
use std::borrow::Cow;

fn tileset() -> Value {
    let volume = json!({"sphere":[0.,0.,1.,3.]});
    json!({"asset":{"version":"1.1","gltfUpAxis":"Y"},"root":{
        "refine":"REPLACE","content":{"uri":"coarse.glb"},"geometricError":2.0,
        "transform":earth3d_core::enu_to_ecef_matrix(-73.99,40.75,18.5),
        "boundingVolume":volume,"children":[{"geometricError":0,"boundingVolume":volume,
            "content":{"uri":"fine.glb"}}]
    }})
}

fn bytes(doc: Value, bin: Vec<u8>) -> Vec<u8> {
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

fn pair(n: u32, edit: impl FnOnce(&mut Value, &mut Vec<u8>)) -> Vec<u8> {
    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut add = |ty: &str, count: u32, values: Vec<f32>| {
        let offset = bin.len();
        for v in values {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        accessors.push(json!({"bufferView":views.len(),"type":ty,"count":count,
            "componentType":if ty=="SCALAR"{5125}else{5126}}));
        views.push(json!({"buffer":0,"byteOffset":offset,"byteLength":bin.len()-offset}));
    };
    add("VEC3", 3, vec![0., 0., 0., 1., 0., 0., 0., 1., 0.]);
    add("VEC3", 3, [0., 0., 1.].repeat(3));
    add("SCALAR", 3, [0, 1, 2].map(f32::from_bits).to_vec());
    add("VEC3", n, (0..n).flat_map(|i| [0., i as f32, 0.]).collect());
    add("VEC4", n, [0., 0., 0., 1.].repeat(n as usize));
    add("VEC3", n, [1., 1., 1.].repeat(n as usize));
    let mut doc = json!({
        "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"mesh":0,"extensions":{"EXT_mesh_gpu_instancing":{
            "attributes":{"TRANSLATION":3,"ROTATION":4,"SCALE":5}}}}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1},"indices":2,"material":0}]}],
        "materials":[{"doubleSided":true,"pbrMetallicRoughness":{"baseColorFactor":[1.,0.,0.,1.]}}],
        "buffers":[{"byteLength":bin.len()}],"bufferViews":views,"accessors":accessors,
        "extensionsRequired":["EXT_mesh_gpu_instancing"]
    });
    edit(&mut doc, &mut bin);
    bytes(doc, bin)
}

fn fixture(limit: u64) -> Result<Landmark, LandmarkError> {
    Landmark::decode(
        tileset().to_string().as_bytes(),
        &pair(1, |_, _| {}),
        Some(&pair(2, |_, _| {})),
        limit,
        |rgb, p| if p[1] > 0.5 { rgb } else { [0; 3] },
    )
}

#[test]
fn budget_reserves_a_uniform_once_and_preserves_shared_geometry() {
    let single = fixture(228).unwrap();
    assert!(single.0.fine.is_none());
    assert!(matches!(
        fixture(227),
        Err(LandmarkError::Budget { needed: 228, .. })
    ));
    let full = fixture(408).unwrap();
    let site = &full.0;
    assert!((site.origin.height_m - 18.5).abs() < 0.00001);
    assert!((site.origin.lat_deg() - 40.75).abs() < 1e-8);
    let fine = site.fine.as_ref().unwrap();
    assert_eq!(fine.batches.len(), 1);
    assert_eq!(fine.batches[0].instances, 2);
    assert_eq!(fine.triangles, 2);
    assert_eq!(fine.data.len(), 180);
    assert_eq!(&fine.data[164..172], &[255, 0, 0, 255, 0, 0, 0, 255]);
    assert_eq!(&fine.data[172..], &[255, 0, 0, 255, 255, 0, 0, 255]);
}

#[test]
fn malformed_buffers_and_external_references_are_refused() {
    for invalid in [
        pair(1, |doc, _| {
            doc["buffers"][0]["uri"] = json!("elsewhere.bin")
        }),
        pair(1, |doc, _| doc["accessors"][5]["count"] = json!(2)),
        pair(1, |doc, _| {
            doc["bufferViews"][0]["byteOffset"] = json!(u64::MAX)
        }),
        pair(1, |_, bin| {
            bin[72..76].copy_from_slice(&3_u32.to_le_bytes())
        }),
        pair(1, |_, bin| {
            bin[0..4].copy_from_slice(&f32::NAN.to_le_bytes())
        }),
        pair(1, |_, bin| {
            bin[112..116].copy_from_slice(&0_f32.to_le_bytes())
        }),
        vec![0; 23],
    ] {
        assert!(decode::level(&invalid, 0, 4096, &|_, _| [0; 3]).is_err());
    }
    let mut doc = tileset();
    doc["root"]["children"][0]["transform"] = json!([]);
    assert!(anchor(doc.to_string().as_bytes()).is_err());
}

#[test]
fn projected_error_is_finite_and_independent_of_near_clip() {
    let mut eye = crate::preview::tests::midtown_eye();
    let mut layer = Layer::new(720);
    layer.asset = Some(fixture(408).unwrap());
    let measure = |eye: &ConformalFrameStamp| {
        layer.update(eye, 1., DVec3::Z);
        let state = layer.frame.borrow();
        let frame = state.as_ref().unwrap();
        assert!(frame.params.is_some());
        frame.error_px
    };
    let first = measure(&eye);
    assert!(first.is_finite() && first > 0.);
    eye.external_view.frustum.near *= 3.;
    assert!((measure(&eye) - first).abs() < 1e-6);
}

#[test]
fn over_budget_detail_skips_per_instance_material_generation() {
    let calls = std::cell::Cell::new(0_u32);
    let coarse = pair(1, |_, _| {});
    let fine = pair(2, |_, _| {});
    let site = Landmark::decode(
        tileset().to_string().as_bytes(),
        &coarse,
        Some(&fine),
        407,
        |_, _| {
            calls.set(calls.get().wrapping_add(1));
            [0; 3]
        },
    )
    .unwrap();
    assert!(site.0.fine.is_none());
    assert_eq!(calls.get(), 1);
}
