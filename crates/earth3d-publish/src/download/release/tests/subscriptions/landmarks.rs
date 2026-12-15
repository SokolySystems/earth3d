use super::*;
use earth3d_ingest::city_model::{LandmarkPlacement, LandmarkPrototype, instance_landmark};

mod tests;

fn glb(count: u8) -> Vec<u8> {
    instance_landmark(&[LandmarkPrototype {
        positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
        normals: vec![[0., 0., 1.]; 3],
        indices: vec![0, 1, 2],
        color: [1., 0., 0.],
        roughness: 0.5,
        metallic: 0.,
        double_sided: true,
        placements: (0..count)
            .map(|i| LandmarkPlacement {
                translation: [f32::from(i), 0., 0.],
                rotation: [0., 0., 0., 1.],
                scale: [1.; 3],
            })
            .collect(),
    }])
    .unwrap()
}

fn write_site(f: &mut Shared, id: &str, height: f64) {
    let dir = f.site.dist.join("landmarks").join(id);
    fs::create_dir_all(&dir).unwrap();
    let volume = json!({"sphere":[0.,0.,0.,5.]});
    let index = json!({"asset":{"version":"1.1","gltfUpAxis":"Y"},"root":{
        "refine":"REPLACE","content":{"uri":"coarse.glb"},"geometricError":2.0,
        "transform":earth3d_core::enu_to_ecef_matrix(-73.99,40.75,height),
        "boundingVolume":volume,"children":[{"geometricError":0,"boundingVolume":volume,
            "content":{"uri":"fine.glb"}}]
    }});
    fs::write(dir.join("tileset.json"), index.to_string()).unwrap();
    fs::write(dir.join("coarse.glb"), glb(1)).unwrap();
    fs::write(dir.join("fine.glb"), glb(2)).unwrap();
    let sha = register_landmark_blocking(&f.site.dist, id, "CC0", "procedural triangle", "fixture")
        .unwrap();
    f.site.policy["manifest_sha256"] = json!(sha);
    for name in ["tileset.json", "coarse.glb", "fine.glb"] {
        f.site.policy["layers"][format!("landmarks/{id}/{name}")] =
            json!({"origin":"generated","uses":["offline"],"share_alike":false});
    }
}
