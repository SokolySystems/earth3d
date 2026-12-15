use super::*;
use maplibre::{
    coords::ZoomLevel,
    mesh::MeshFeatureSpan,
    render::{resource::OverAlignedVertexBuffer, shaders::MeshVertex},
    style::Style,
};
use sim_scenery::TerrariumTile;

pub(super) fn source() -> DemSource {
    let style: Style = serde_json::from_value(serde_json::json!({
        "version":8,
        "sources":{"dem":{"type":"raster-dem","tiles":["https://sim.catalog/dem/{z}/{x}/{y}"],
            "tileSize":256,"maxzoom":1,"encoding":"terrarium"}},
        "terrain":{"source":"dem","exaggeration":1.0},
        "layers":[]
    }))
    .unwrap();
    dem_source(&style).unwrap()
}

pub(super) fn tile(x: i32) -> WorldTileCoords {
    WorldTileCoords {
        x,
        y: 0,
        z: ZoomLevel::new(1),
    }
}

pub(super) fn catalog(east: bool) -> CatalogScenery {
    let mut catalog = CatalogScenery::new();
    for x in 0..=u32::from(east) {
        let heights = if x == 0 {
            vec![10.0, 12.0, 14.0, 16.0]
        } else {
            vec![20.0; 4]
        };
        catalog
            .insert_elevation(
                TileId { x, y: 0, zoom: 1 },
                TerrariumTile::from_heights(2, 2, heights).unwrap(),
            )
            .unwrap();
    }
    catalog
}

fn payload() -> AvailableMeshLayerBucket {
    let vertices = [-2., 5., 20., -1., 0., 8.]
        .into_iter()
        .map(|z| MeshVertex::new([0., 0.], z, [0., 0., 1.]))
        .collect();
    let span = |x, start| MeshFeatureSpan {
        bbox_center: [x, 0.],
        vertex_range: start..start + 3,
        index_range: start..start + 3,
    };
    AvailableMeshLayerBucket {
        coords: tile(0),
        style_layer_id: "buildings-meshes".into(),
        source_layer: "landmarks".into(),
        height_mode: MeshHeightMode::Ground,
        buffer: OverAlignedVertexBuffer::from_vecs(vertices, (0..6).collect(), 6),
        features: vec![span(0., 0), span(4352., 3)],
        vertex_colors: Vec::new(),
        cpu_released: false,
    }
}

fn install(bucket: AvailableMeshLayerBucket) -> Tiles {
    let mut tiles = Tiles::default();
    let mut component = MeshLayerBucketComponent::default();
    component.ingest_bucket(bucket);
    tiles.spawn_mut(tile(0)).unwrap().insert(component);
    tiles
}

fn heights(bucket: &AvailableMeshLayerBucket) -> Vec<f32> {
    bucket.buffer.vertices.iter().map(|v| v.elevation).collect()
}

#[test]
fn samples_are_rigid_and_once_only_even_for_a_replacement() {
    let mut tiles = install(payload());
    let bind = |tiles: &mut Tiles| anchor(tiles, tile(0), &source(), &catalog(true));
    bind(&mut tiles);
    bind(&mut tiles);
    let data = tiles
        .query_mut::<&mut MeshLayerBucketComponent>(tile(0))
        .unwrap();
    let bucket = &mut data.layers[0];
    assert_eq!(heights(bucket), [8., 15., 30., 19., 20., 28.]);
    assert_eq!(bucket.height_mode, MeshHeightMode::Absolute);
    bucket.release_cpu_geometry_if_absolute();
    assert!(bucket.cpu_released && bucket.buffer.vertices.is_empty());
    data.ingest_bucket(payload());
    bind(&mut tiles);
    let data = tiles.query::<&MeshLayerBucketComponent>(tile(0)).unwrap();
    assert!(data.layers[0].cpu_released);
    assert_eq!(
        heights(&data.pending_replacements[0]),
        [8., 15., 30., 19., 20., 28.]
    );
}

#[test]
fn incomplete_dem_or_overlapping_spans_leave_every_vertex_relative() {
    for missing in [true, false] {
        let mut bucket = payload();
        if !missing {
            bucket.features[1].vertex_range.start = 2;
        }
        let before = heights(&bucket);
        let mut tiles = install(bucket);
        anchor(&mut tiles, tile(0), &source(), &catalog(!missing));
        let data = tiles.query::<&MeshLayerBucketComponent>(tile(0)).unwrap();
        assert_eq!(heights(&data.layers[0]), before);
        assert_eq!(data.layers[0].height_mode, MeshHeightMode::Ground);
    }
}

#[test]
fn integer_texels_interpolate_across_tile_boundaries_and_world_wrap() {
    let c = catalog(true);
    let s = source();
    assert_eq!(sample(&c, &s, tile(0), [1024., 1024.]), Some(13.));
    assert_eq!(sample(&c, &s, tile(0), [3072., 0.]), Some(16.));
    assert_eq!(sample(&c, &s, tile(1), [4096., 0.]), Some(10.));
    assert_eq!(sample(&c, &s, tile(1), [-1024., 0.]), Some(16.));
    assert_eq!(sample(&c, &s, tile(1), [0., -1.]), None);
    assert_eq!(sample(&c, &s, tile(0), [f32::NAN, 0.]), None);
}

#[test]
fn host_heights_match_terrarium_encoding_before_interpolation() {
    let mut catalog = CatalogScenery::new();
    catalog
        .insert_elevation(
            TileId {
                x: 0,
                y: 0,
                zoom: 1,
            },
            TerrariumTile::from_heights(2, 2, vec![0.001, 0.002, 0.001, 0.001]).unwrap(),
        )
        .unwrap();
    // Exactly one of four neighbours rounds up by one Terrarium step.
    assert_eq!(
        sample(&catalog, &source(), tile(0), [1024., 1024.]),
        Some(1. / 1024.)
    );
}

#[test]
fn route_uses_local_dem_before_ancestor_and_keeps_uncovered_mesh_relative() {
    let mut ground = catalog(false);
    assert!(offsets(&ground, &payload(), &source()).is_none());
    ground
        .insert_elevation(
            TileId {
                x: 0,
                y: 0,
                zoom: 0,
            },
            TerrariumTile::from_heights(2, 2, vec![34.; 4]).unwrap(),
        )
        .unwrap();
    assert_eq!(offsets(&ground, &payload(), &source()).unwrap(), [10., 34.]);
}
