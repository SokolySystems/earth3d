//! Read the signed source outside the timed replay. The renderer can
//! discard degenerate triangles, so use its resident feature spans for
//! index boundaries and check their order against the MLT feature centres.
use super::*;
use earth3d_maplibre::audit::MeshDraw;
use maplibre::{coords::EXTENT, mesh::MeshLayerBucketComponent, tcs::world::World};
use mlt_core::{Decoder, Parser};
use pmtiles::TileCoord;
use std::collections::BTreeMap;

struct Feature {
    id: usize,
    center: [f32; 2],
}

type Tile = (u8, u32, u32);

#[derive(Default)]
pub(super) struct Archive {
    tiles: BTreeMap<Tile, Vec<Feature>>,
    pub points: BTreeMap<usize, (Geodetic, [u32; 2])>,
}

fn center(points: &geo_types::MultiPoint<i32>, extent: u32) -> [f32; 2] {
    let midpoint = |axis: fn(&geo_types::Point<i32>) -> i32| {
        let lo = points.iter().map(axis).min().unwrap();
        let hi = points.iter().map(axis).max().unwrap();
        ((f64::from(lo) + f64::from(hi)) * 0.5 * (EXTENT / f64::from(extent))) as f32
    };
    [midpoint(|p| p.x()), midpoint(|p| p.y())]
}

fn anchor(cell: TileCoord, center: [f32; 2], scene: &CatalogScenery) -> Geodetic {
    let unit = 2_f64.powi(-i32::from(cell.z()));
    let axis = |tile: u32, v: f32| (f64::from(tile) + f64::from(v) / EXTENT) * unit;
    let lon = axis(cell.x(), center[0]) * 360. - 180.;
    let lat = ((1. - 2. * axis(cell.y(), center[1])) * std::f64::consts::PI)
        .sinh()
        .atan()
        .to_degrees();
    let ground = scene
        .orthometric_ground_height_m(&Geodetic::from_degrees(lat, lon, 0.))
        .unwrap()
        .unwrap();
    // The projection helper accepts orthometric input with zero separation.
    Geodetic::from_degrees(lat, lon, ground.0)
}

impl Archive {
    pub fn read_blocking(region: &Region, scene: &CatalogScenery) -> Self {
        assert!(region.map.has_mesh_skyline());
        let budget = ReadBudget::new(1, 8 << 20).unwrap();
        let reader = transport::reader_blocking(
            &region.map,
            &budget,
            earth3d_core::ArtifactKind::MeshPmtiles,
        )
        .unwrap();
        let mut db = Self::default();
        let mut children = std::collections::BTreeSet::new();
        for entry in reader.entries() {
            let entry = entry.unwrap();
            for cell in entry.iter_coords().map(TileCoord::from) {
                let key = (cell.z(), cell.x(), cell.y());
                let bytes = reader.get_tile_decompressed(cell).unwrap().unwrap();
                for layer in Parser::default().parse_layers(&bytes).unwrap() {
                    let layer = layer.into_tile(&mut Decoder::default()).unwrap().unwrap();
                    if !layer.is_meshes() {
                        continue;
                    }
                    let mut features = Vec::new();
                    for f in layer.features() {
                        let id = usize::try_from(f.id().unwrap()).unwrap();
                        let geo_types::Geometry::MultiPoint(points) = f.geometry() else {
                            panic!("expected mesh")
                        };
                        let center = center(points, layer.extent().get());
                        match cell.z() {
                            15 => {
                                assert!(
                                    db.points
                                        .insert(
                                            id,
                                            (anchor(cell, center, scene), [cell.x(), cell.y()])
                                        )
                                        .is_none()
                                )
                            }
                            16 => assert!(children.insert(id)),
                            _ => panic!("unexpected mesh level"),
                        }
                        features.push(Feature { id, center });
                    }
                    assert!(db.tiles.insert(key, features).is_none());
                }
            }
        }
        assert!(!children.is_empty());
        assert!(children.into_iter().eq(db.points.keys().copied()));
        assert!(db.points.keys().copied().eq(1..=db.points.len()));
        db
    }

    pub fn submitted(&self, world: &World, draws: &[MeshDraw], eye: usize) -> Vec<u8> {
        let mut drawn = vec![0; self.points.len() + 1];
        for draw in draws.iter().filter(|d| d.eye == eye) {
            let tile = draw.tile;
            let z = u8::from(tile.z);
            let features = &self.tiles[&(z, tile.x as u32, tile.y as u32)];
            let bucket = world
                .tiles
                .query::<&MeshLayerBucketComponent>(tile)
                .unwrap();
            let spans = &bucket
                .layers
                .iter()
                .find(|l| l.style_layer_id == "buildings-meshes")
                .unwrap()
                .features;
            assert_eq!(spans.len(), features.len(), "missing feature in {tile:?}");
            let first = spans.partition_point(|s| s.index_range.end <= draw.indices.start);
            let last = spans.partition_point(|s| s.index_range.start < draw.indices.end);
            assert!(first < last);
            assert_eq!(spans[first].index_range.start, draw.indices.start);
            assert_eq!(spans[last - 1].index_range.end, draw.indices.end);
            for (span, f) in spans[first..last].iter().zip(&features[first..last]) {
                assert_eq!(span.bbox_center, f.center, "MLT feature order {tile:?}");
                assert_eq!(
                    drawn[f.id], 0,
                    "duplicate draw for building {} at {tile:?} eye {eye}",
                    f.id
                );
                drawn[f.id] = z;
            }
        }
        drawn
    }
}
