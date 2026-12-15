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
    assert_eq!(fine.geometry.data.len(), 164);
    assert_eq!(&fine.palette.data[..8], &[255, 0, 0, 255, 0, 0, 0, 255]);
    assert_eq!(&fine.palette.data[8..], &[255, 0, 0, 255, 255, 0, 0, 255]);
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
    layer.sites = LandmarkSet::new([fixture(408).unwrap()]);
    let measure = |eye: &ConformalFrameStamp| {
        layer.update(eye, None, 1., DVec3::Z);
        let state = layer.frame.borrow();
        let frame = state.visible.first().unwrap();
        assert!(
            frame
                .params
                .iter()
                .flatten()
                .flatten()
                .all(|n| n.is_finite())
        );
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

fn placed(lat: f64, rgb: [u8; 3]) -> Landmark {
    let mut doc = tileset();
    doc["root"]["transform"] = json!(earth3d_core::enu_to_ecef_matrix(-73.99, lat, 18.5));
    Landmark::decode(
        doc.to_string().as_bytes(),
        &pair(1, |_, _| {}),
        Some(&pair(2, |_, _| {})),
        408,
        |_, _| rgb,
    )
    .unwrap()
}

fn collection(budget: LandmarkBudget) -> Layer {
    let mut layer = Layer::new(1440);
    layer.sites = LandmarkSet::new([40.751, 40.7505, 40.75].map(|lat| placed(lat, [0, 1, 2])));
    layer.budget = budget;
    layer.update(&crate::preview::tests::midtown_eye(), None, 0., DVec3::Z);
    assert_eq!(layer.frame.borrow().visible.len(), 3);
    layer
}

#[test]
fn preserve_three_silhouettes_before_refining_the_nearest() {
    let layer = collection(LandmarkBudget {
        triangles: 4,
        ..LandmarkBudget::UNLIMITED
    });
    let view = layer.frame.borrow();
    let plan = schedule::Plan::build(&view, |_| None, |_| false);
    assert_eq!(plan.active.len(), 3);
    assert!(plan.active[&2].fine);
    assert!(!plan.active[&0].fine);
    assert!(!plan.active[&1].fine);
    assert_eq!(plan.cost.triangles, 4);
    assert_eq!(plan.cost.resident_bytes, 3 * 96 + 132 + 180);
    assert_eq!(plan.cost.upload_bytes, plan.cost.resident_bytes);
}

#[test]
fn equal_models_share_geometry_but_never_mix_night_palettes() {
    let red = placed(40.75, [255, 0, 0]);
    let blue = placed(40.7505, [0, 0, 255]);
    let set = LandmarkSet::new([red.clone(), blue, red]);
    let first = &set.0[0].0.coarse;
    let second = &set.0[1].0.coarse;
    let third = &set.0[2].0.coarse;
    assert!(Arc::ptr_eq(&first.geometry.data, &second.geometry.data));
    assert!(!Arc::ptr_eq(&first.palette.data, &second.palette.data));
    assert!(Arc::ptr_eq(&first.palette.data, &third.palette.data));
    assert_ne!(first.palette.id, second.palette.id);
    assert_eq!(first.geometry.id, second.geometry.id);
}

#[test]
fn cold_allocation_honours_exact_caps_and_prioritizes_screen_size() {
    for (budget, count, triangles) in [
        (LandmarkBudget::default(), 0, 0),
        (
            LandmarkBudget {
                draws: 1,
                ..LandmarkBudget::UNLIMITED
            },
            1,
            2,
        ),
        (
            LandmarkBudget {
                resident_bytes: 420,
                ..LandmarkBudget::UNLIMITED
            },
            3,
            3,
        ),
        (
            LandmarkBudget {
                upload_bytes: 419,
                ..LandmarkBudget::UNLIMITED
            },
            2,
            4,
        ),
        (
            LandmarkBudget {
                upload_bytes: 468,
                ..LandmarkBudget::UNLIMITED
            },
            3,
            6,
        ),
        (
            LandmarkBudget {
                triangles: 2,
                ..LandmarkBudget::UNLIMITED
            },
            2,
            2,
        ),
    ] {
        let layer = collection(budget);
        let view = layer.frame.borrow();
        let plan = schedule::Plan::build(&view, |_| None, |_| false);
        assert_eq!(plan.active.len(), count, "{budget:?}");
        assert_eq!(plan.cost.triangles, triangles);
        assert!(plan.cost.resident_bytes <= budget.resident_bytes);
        assert!(plan.cost.upload_bytes <= budget.upload_bytes);
        if count > 0 {
            assert!(plan.active.contains_key(&2));
        }
    }
}

#[test]
fn deferred_palette_preserves_coverage_and_unlocks_detail_next_frame() {
    let layer = collection(LandmarkBudget {
        upload_bytes: 440,
        resident_bytes: 468,
        ..LandmarkBudget::UNLIMITED
    });
    let view = layer.frame.borrow();
    let first = schedule::Plan::build(&view, |_| None, |_| false);
    assert_eq!(first.active.len(), 3);
    assert_eq!(first.cost.triangles, 3);
    assert_eq!(first.cost.upload_bytes, 436);
    assert_eq!(first.staged.len(), 1);
    let next = schedule::Plan::build(
        &view,
        |i| first.active.get(&i).map(|p| (p.candidate.params, p.fine)),
        |id| first.references.contains_key(&id) || first.staged.contains_key(&id),
    );
    assert_eq!(next.active.len(), 3);
    assert_eq!(next.cost.triangles, 6);
    assert_eq!(next.cost.upload_bytes, 164);
    assert_eq!(next.cost.resident_bytes, 468);
    let warm = schedule::Plan::build(
        &view,
        |i| next.active.get(&i).map(|p| (p.candidate.params, p.fine)),
        |id| next.references.contains_key(&id),
    );
    assert_eq!(warm.cost.upload_bytes, 0);
    assert_eq!(warm.cost.triangles, 6);
}

#[test]
fn pair_reserves_both_eyes_and_charges_only_changed_transforms() {
    let mut layer = collection(LandmarkBudget::UNLIMITED);
    let left = crate::preview::tests::midtown_eye();
    let mut right = left;
    right.external_view.frustum.top *= 0.8;
    let mono_error = layer.frame.borrow().visible[0].error_px;
    layer.update(&left, Some(&right), 0., DVec3::Z);
    let previous = {
        let view = layer.frame.borrow();
        assert!(view.visible[0].error_px > mono_error);
        let plan = schedule::Plan::build(&view, |_| None, |_| false);
        assert_eq!(plan.cost.resident_bytes, 180 + 6 * 96);
        assert_eq!(plan.cost.upload_bytes, plan.cost.resident_bytes);
        assert_eq!(plan.cost.triangles, 12);
        assert_eq!(plan.cost.draws, 6);
        view.visible.iter().map(|v| v.params).collect::<Vec<_>>()
    };
    right.external_view.frustum.top *= 0.95;
    layer.budget.upload_bytes = 3 * 96;
    layer.update(&left, Some(&right), 0., DVec3::Z);
    let view = layer.frame.borrow();
    let plan = schedule::Plan::build(&view, |i| Some((previous[i], true)), |_| true);
    assert_eq!(plan.cost.upload_bytes, 3 * 96);
    assert_eq!(plan.active.len(), 3);
}

#[test]
fn right_only_placements_do_not_charge_an_invisible_primary() {
    let layer = collection(LandmarkBudget::UNLIMITED);
    let right = crate::preview::tests::midtown_eye();
    let mut left = right;
    left.external_view.frustum.far = 10.;
    layer.update(&left, Some(&right), 0., DVec3::Z);
    let view = layer.frame.borrow();
    assert!(
        view.visible
            .iter()
            .all(|v| matches!(v.params, [None, Some(_)]))
    );
    let plan = schedule::Plan::build(&view, |_| None, |_| false);
    assert_eq!(plan.cost.resident_bytes, 180 + 3 * 96);
    assert_eq!(plan.cost.draws, 3);
}
