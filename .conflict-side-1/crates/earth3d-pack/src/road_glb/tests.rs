use super::*;

fn sample_mesh() -> RoadMesh {
    let mut mesh = RoadMesh::default();
    for (k, v) in [0.0_f32, 3_456.75].into_iter().enumerate() {
        let z = k as f32 * 40.0;
        for u in [-3.25_f32, 3.25] {
            mesh.positions.push([u, 12.5, -z]);
            mesh.normals.push([0.0, 1.0, 0.0]);
            mesh.colors.push([76, 76, 78, 255]);
            mesh.uv0.push([u, v]);
            mesh.uv1.push([3.25, 2.0]);
            mesh.uv2.push([66.0, 3.2]);
        }
    }
    mesh.indices = vec![0, 1, 2, 2, 1, 3];
    mesh
}

#[test]
fn metre_uvs_round_trip_as_float32() {
    let mesh = sample_mesh();
    let glb = encode_road_glb(&mesh).expect("encode");
    let parsed = gltf::Gltf::from_slice_without_validation(&glb).expect("parse");
    let blob = parsed.blob.clone().expect("bin chunk");
    let prim = parsed
        .meshes()
        .next()
        .and_then(|m| m.primitives().next())
        .expect("primitive");
    for (set, expected) in [(0_u32, &mesh.uv0), (1, &mesh.uv1), (2, &mesh.uv2)] {
        let acc = prim
            .get(&gltf::Semantic::TexCoords(set))
            .expect("texcoord accessor");
        assert_eq!(acc.data_type(), gltf::accessor::DataType::F32);
        assert!(!acc.normalized());
        let reader = prim.reader(|_| Some(&blob));
        let got: Vec<[f32; 2]> = reader
            .read_tex_coords(set)
            .expect("texcoords")
            .into_f32()
            .collect();
        assert_eq!(&got, expected);
    }
    assert!(prim.get(&gltf::Semantic::Colors(0)).is_some());
    assert!(prim.get(&gltf::Semantic::Normals).is_some());
}

#[test]
fn rejects_inconsistent_streams() {
    let mut mesh = sample_mesh();
    mesh.uv1.pop();
    assert!(encode_road_glb(&mesh).is_err());
    assert!(encode_road_glb(&RoadMesh::default()).is_err());
}
