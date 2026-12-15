use super::super::tests::{catalog, source, tile};
use super::*;
use maplibre::{render::ShaderVertex, vector::tessellation::OverAlignedVertexBuffer};

fn bucket() -> AvailableVectorLayerBucket {
    let vertices = [0., 1024., 2048., 4352., 4608., 4864.].map(|x| {
        let mut v = ShaderVertex::new([x, 0.], [0., 0.]);
        v.distance = 2.;
        v.elevation = 19.;
        v.corner_code = pack_extrusion_code(3., 2, 0);
        v
    });
    AvailableVectorLayerBucket {
        coords: tile(0),
        style_layer_id: "buildings".into(),
        source_layer: "buildings".into(),
        feature_indices: vec![3, 0, 3],
        buffer: OverAlignedVertexBuffer::from_vecs(vertices.to_vec(), (0..6).collect(), 6),
        feature_colors: Vec::new(),
        feature_sort_keys: Vec::new(),
    }
}

#[test]
fn both_ends_use_one_centroid_sample_and_keep_the_zoom_code() {
    let mut b = bucket();
    let ground = catalog(true);
    let src = source();
    anchor(&mut b, &ground, &src);
    anchor(&mut b, &ground, &src);
    let msl = ElevationDatum::Msl;
    for (v, meters) in b.buffer.vertices.iter().zip([11., 11., 11., 20., 20., 20.]) {
        assert_eq!((v.distance, v.elevation), (2. + meters, 19. + meters));
        assert_eq!(unpack_datum_pair(v.corner_code), (msl, msl));
        assert_eq!(
            v.corner_code,
            pack_extrusion_code(3., 2, ElevationDatum::pack_pair(msl, msl))
        );
    }
}

#[test]
fn partial_or_unsupported_geometry_keeps_every_original_height() {
    for case in 0..6 {
        let mut b = bucket();
        match case {
            0 => b.feature_indices[2] = 4,
            1 => b.buffer.vertices[5].corner_code = pack_extrusion_code(0., 2, 1),
            2 => b.buffer.vertices[4].corner_code = pack_extrusion_code(0.125, 2, 0),
            3 => b.buffer.set_shared_geometry_key(Some(5)),
            4 => b.style_layer_id = "earth3d-curbs".into(),
            _ => {}
        }
        let before = b
            .buffer
            .vertices
            .iter()
            .map(|v| v.corner_code)
            .collect::<Vec<_>>();
        anchor(&mut b, &catalog(case != 5), &source());
        for (v, code) in b.buffer.vertices.iter().zip(before) {
            assert_eq!((v.distance, v.elevation, v.corner_code), (2., 19., code));
        }
    }
}

#[test]
fn dense_block_is_grounded_even_when_too_large_for_per_frame_elevation() {
    let mut b = bucket();
    let vertex = b.buffer.vertices[0];
    b.buffer.vertices.clear();
    b.buffer.vertices.resize(550_000, vertex);
    b.feature_indices = vec![100; 5500];
    anchor(&mut b, &catalog(true), &source());
    assert!(
        b.buffer
            .vertices
            .iter()
            .all(|v| v.distance == 12. && v.elevation == 29.)
    );
}

#[test]
fn lamp_ground_survives_marker_refresh_and_uncovered_points_keep_their_radius() {
    let mut b = bucket();
    b.style_layer_id = "earth3d-curbs".into();
    for (i, v) in b.buffer.vertices.iter_mut().enumerate() {
        v.position = if i < 4 { [1024., 0.] } else { [4352., 0.] };
        v.distance = -1.;
        v.edge_distance = 2.;
    }
    lamps(&mut b, &catalog(false), &source());
    for (i, v) in b.buffer.vertices.iter().enumerate() {
        let expected = if i < 4 { (11., -1.) } else { (-1., 2.) };
        assert_eq!((v.distance, v.edge_distance), expected);
        assert_eq!(v.elevation, 19.);
    }
}
