use super::*;
use crate::pmtiles_out::tests::building;
use mlt_core::{Decoder, Parser};
use std::io::Read;

fn config() -> MeshTilesConfig {
    MeshTilesConfig {
        min_zoom: 15,
        ..MeshTilesConfig::new("Midtown".into(), "Test".into())
    }
}

fn shifted(offset: f64) -> BuildingRecord {
    let mut record = building();
    for corner in &mut record.footprint.exterior {
        corner.lon += offset;
    }
    record
}

fn contents(data: &[u8]) -> (Vec<u64>, usize, usize) {
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(data)
        .read_to_end(&mut raw)
        .unwrap();
    let (mut ids, mut triangles, mut lamps) = (Vec::new(), 0, 0);
    for layer in Parser::default().parse_layers(&raw).unwrap() {
        let decoded = layer.into_tile(&mut Decoder::default()).unwrap().unwrap();
        if decoded.is_meshes() {
            for feature in decoded.features() {
                ids.push(feature.id().unwrap());
                triangles += feature.triangles().unwrap().len();
            }
        } else {
            assert_eq!(decoded.name(), "street_lights");
            lamps += decoded.features().len();
        }
    }
    (ids, triangles, lamps)
}

#[test]
fn dense_pair_splits_without_losing_remote_buildings_or_lamps() {
    let cfg = config();
    let records = [building(), shifted(-0.003), shifted(0.05)];
    let lamps = [(
        LonLat {
            lon: -73.96,
            lat: 40.748,
        },
        RoadClass::Local,
    )];
    let mut pyramid = Pyramid::default();
    let mut budget = MeshTileBudget::default();
    let mut single = Pyramid::default();
    single
        .append(&records[..1], &[], &cfg, MeshDetail::Full, None)
        .unwrap();
    budget.triangles = contents(&single.tiles[0].1).1;
    let (_, refine) = pyramid
        .append(&records, &lamps, &cfg, MeshDetail::Full, Some(budget))
        .unwrap();
    assert!(refine);
    let base = pyramid.tiles.len();
    let finer = MeshTilesConfig {
        min_zoom: 16,
        zoom: 16,
        ..cfg.clone()
    };
    let (_, more) = pyramid
        .append(&records, &lamps, &finer, MeshDetail::Full, Some(budget))
        .unwrap();
    assert!(!more);
    for (i, level) in [&pyramid.tiles[..base], &pyramid.tiles[base..]]
        .iter()
        .enumerate()
    {
        let (mut ids, mut points) = (Vec::new(), 0);
        for (_, bytes) in *level {
            let (features, triangles, lights) = contents(bytes);
            assert!(i == 0 || triangles <= budget.triangles);
            ids.extend(features);
            points += lights;
        }
        ids.sort_unstable();
        assert_eq!(ids, [1, 2, 3]);
        assert_eq!(points, 1);
    }
    let out = std::env::temp_dir().join(format!("earth3d_split_{}.pmtiles", std::process::id()));
    let bounds = GeoBbox::new(-73.99, 40.74, -73.93, 40.75).unwrap();
    let stats =
        build_mesh_archive_with_budget_blocking(&records, &lamps, bounds, &cfg, budget, &out)
            .unwrap();
    let bytes = std::fs::read(&out).unwrap();
    std::fs::remove_file(out).unwrap();
    assert_eq!(stats.tile_count, pyramid.tiles.len());
    assert_eq!(stats.vector_layers[0].maxzoom, 16);
    assert_eq!(&bytes[100..102], &[15, 16]);
}

#[test]
fn street_only_tile_obeys_both_exact_byte_limits() {
    let cfg = config();
    let lights = [(
        LonLat {
            lon: -73.986,
            lat: 40.748,
        },
        RoadClass::Local,
    )];
    let mut original = Pyramid::default();
    original
        .append(&[], &lights, &cfg, MeshDetail::Full, None)
        .unwrap();
    let data = &original.tiles[0].1;
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(data.as_slice())
        .read_to_end(&mut raw)
        .unwrap();
    let exact = MeshTileBudget {
        gzip_bytes: data.len(),
        raw_bytes: raw.len(),
        triangles: 0,
        max_zoom: 15,
    };
    let mut bounded = Pyramid::default();
    let (_, more) = bounded
        .append(&[], &lights, &cfg, MeshDetail::Full, Some(exact))
        .unwrap();
    assert!(!more);
    assert_eq!(bounded.tiles, original.tiles);
    for budget in [
        MeshTileBudget {
            gzip_bytes: data.len() - 1,
            ..exact
        },
        MeshTileBudget {
            raw_bytes: raw.len() - 1,
            ..exact
        },
    ] {
        let result = Pyramid::default().append(&[], &lights, &cfg, MeshDetail::Full, Some(budget));
        assert!(matches!(
            result,
            Err(PackError::MeshBudget {
                zoom: 15,
                triangles: 0,
                ..
            })
        ));
    }
}

#[test]
fn unsplittable_building_never_replaces_an_installed_archive() {
    let cfg = config();
    let bounds = GeoBbox::new(-73.99, 40.74, -73.93, 40.75).unwrap();
    let out = std::env::temp_dir().join(format!("earth3d_limit_{}.pmtiles", std::process::id()));
    build_mesh_archive(&[building()], bounds, &cfg, &out).unwrap();
    let original = std::fs::read(&out).unwrap();
    let build = |budget| {
        build_mesh_archive_with_budget_blocking(&[building()], &[], bounds, &cfg, budget, &out)
    };
    let limit = MeshTileBudget {
        triangles: 0,
        ..MeshTileBudget::default()
    };
    assert!(matches!(
        build(limit),
        Err(PackError::MeshBudget {
            zoom: 17,
            triangles: 1..,
            ..
        })
    ));
    for max_zoom in [14, 25] {
        assert!(matches!(
            build(MeshTileBudget { max_zoom, ..limit }),
            Err(PackError::MeshZoom { .. })
        ));
    }
    assert_eq!(std::fs::read(&out).unwrap(), original);
    std::fs::remove_file(out).unwrap();
}

#[test]
fn skyline_preserves_ownership_and_full_children_across_a_tile_edge() {
    let buildings = [building(), shifted(-0.003), shifted(0.05)];
    let lamps = [(
        LonLat {
            lon: -73.96,
            lat: 40.748,
        },
        RoadClass::Local,
    )];
    let mut pyramid = Pyramid::default();
    let mut owners = BTreeMap::new();
    let mut counts = Vec::new();
    for (zoom, detail) in [(15, MeshDetail::Skyline), (16, MeshDetail::Full)] {
        let cfg = MeshTilesConfig {
            min_zoom: zoom,
            zoom,
            ..config()
        };
        let start = pyramid.tiles.len();
        pyramid
            .append(
                &buildings,
                &lamps,
                &cfg,
                detail,
                Some(MeshTileBudget::default()),
            )
            .unwrap();
        let mut ids = Vec::new();
        let (mut triangles, mut lights) = (0, 0);
        for (key, bytes) in &pyramid.tiles[start..] {
            let tile = TileCoord::from(*key);
            let (features, n, points) = contents(bytes);
            assert_eq!(tile.z(), zoom);
            for &id in &features {
                if zoom == 15 {
                    owners.insert(id, (tile.x(), tile.y()));
                } else {
                    assert_eq!(owners[&id], (tile.x() / 2, tile.y() / 2));
                }
            }
            ids.extend(features);
            triangles += n;
            lights += points;
        }
        ids.sort_unstable();
        assert_eq!(ids, [1, 2, 3]);
        assert_eq!(lights, 1);
        counts.push(triangles);
    }
    assert!(counts[0] < counts[1]);
}

#[test]
fn the_signed_profile_requires_every_building_at_both_levels() {
    let bounds = GeoBbox::new(-73.99, 40.74, -73.93, 40.75).unwrap();
    let out = std::env::temp_dir().join(format!("earth3d_skyline_{}.pmtiles", std::process::id()));
    let build = |r| build_skyline_archive_blocking(&[r], &[], bounds, &config(), &out);
    build(building()).unwrap();
    let archive = std::fs::read(&out).unwrap();
    assert_eq!(&archive[100..102], &[15, 16]);
    let offset = |i| u64::from_le_bytes(archive[i..i + 8].try_into().unwrap()) as usize;
    let metadata = &archive[offset(24)..offset(24) + offset(32)];
    let json: serde_json::Value =
        serde_json::from_reader(flate2::read::GzDecoder::new(metadata)).unwrap();
    assert_eq!(json["earth3d"]["encoding"], SKYLINE_ENCODING);
    let mut invalid = building();
    invalid.footprint.exterior.clear();
    assert!(matches!(
        build(invalid),
        Err(PackError::MeshCoverage { zoom: 15, id: 1 })
    ));
    assert_eq!(std::fs::read(&out).unwrap(), archive);
    std::fs::remove_file(&out).unwrap();
}

#[test]
fn simplification_keeps_height_skirt_and_sensitive_footprints() {
    use earth3d_core::{BuildingClass, RoofShape};
    let mut rec = building();
    rec.height_m = 18.0;
    rec.footprint.exterior.insert(
        1,
        LonLat {
            lon: -73.9855,
            lat: 40.7480005,
        },
    );
    let mesh = |r: &BuildingRecord| building_mesh(r, MeshDetail::Skyline).unwrap();
    let shell = mesh(&rec);
    assert!(shell.positions.iter().any(|p| p[1] == -3.0));
    assert!(shell.positions.iter().any(|p| p[1] == 18.0));
    assert!(!shell.surface_kinds.contains(&MeshSurfaceKind::Skirt));
    let walls = |m: &BuildingMesh| {
        m.surface_kinds
            .iter()
            .filter(|&&kind| kind == MeshSurfaceKind::Wall)
            .count()
    };
    assert_eq!(walls(&shell), 8);
    for protected in [
        BuildingRecord {
            class: BuildingClass::Airport,
            ..rec.clone()
        },
        BuildingRecord {
            class: BuildingClass::Landmark,
            ..rec.clone()
        },
        BuildingRecord {
            is_part: true,
            ..rec.clone()
        },
        BuildingRecord {
            roof_shape: RoofShape::Gabled,
            roof_height_m: 3.0,
            ..rec.clone()
        },
    ] {
        assert!(walls(&mesh(&protected)) >= 10);
    }
    rec.footprint.exterior[1].lat += 0.0002;
    assert_eq!(walls(&mesh(&rec)), 10);
}

type Cells = BTreeMap<u64, (u32, u32)>;
fn mixed_frame_owners(pyramid: &Pyramid) -> (Cells, Cells) {
    let mut hidden_by = BTreeMap::new();
    let mut rendered_by = BTreeMap::new();
    for (key, bytes) in &pyramid.tiles {
        let tile = TileCoord::from(*key);
        let mut raw = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_slice())
            .read_to_end(&mut raw)
            .unwrap();
        for layer in Parser::default().parse_layers(&raw).unwrap() {
            let layer = layer.into_tile(&mut Decoder::default()).unwrap().unwrap();
            if !layer.is_meshes() {
                continue;
            }
            for mesh in layer.features() {
                let id = mesh.id().unwrap();
                if tile.z() == DETAIL_ZOOM {
                    assert!(rendered_by.insert(id, (tile.x(), tile.y())).is_none());
                    continue;
                }
                let Geometry::MultiPoint(points) = mesh.geometry() else {
                    panic!("mesh corners")
                };
                // Match the pinned renderer's scaled f32 span centre and half-open quadrants.
                let bit = |axis: fn(&Point<i32>) -> i32| {
                    let min = points.iter().map(axis).min().unwrap();
                    let max = points.iter().map(axis).max().unwrap();
                    let center = (f64::from(min) + f64::from(max)) * 0.5 * 4096.0
                        / f64::from(layer.extent().get());
                    u32::from(center as f32 >= 2048.0)
                };
                let owner = (tile.x() * 2 + bit(|p| p.x()), tile.y() * 2 + bit(|p| p.y()));
                assert!(hidden_by.insert(id, owner).is_none());
            }
        }
    }
    (hidden_by, rendered_by)
}

#[test]
fn every_ready_child_mask_draws_each_crossing_building_once() {
    let (x, y) = earth3d_core::lon_lat_to_tile_xy(-73.986, 40.748, SKYLINE_ZOOM);
    let quadrant = earth3d_core::tile_bounds(DETAIL_ZOOM, x * 2 + 1, y * 2 + 1);
    let records: Vec<_> = (0..4)
        .map(|q| {
            let mut r = building();
            for p in &mut r.footprint.exterior {
                p.lon += quadrant.min_lon + 73.9855 + if q & 1 == 0 { -0.0002 } else { 0.0002 };
                p.lat += quadrant.max_lat - 40.7485 + if q & 2 == 0 { 0.0002 } else { -0.0002 };
            }
            r
        })
        .collect();
    let mut pyramid = Pyramid::default();
    for (zoom, detail) in [
        (SKYLINE_ZOOM, MeshDetail::Skyline),
        (DETAIL_ZOOM, MeshDetail::Full),
    ] {
        let cfg = MeshTilesConfig {
            min_zoom: zoom,
            zoom,
            ..config()
        };
        pyramid
            .append(&records, &[], &cfg, detail, Some(MeshTileBudget::default()))
            .unwrap();
    }
    let (hidden_by, rendered_by) = mixed_frame_owners(&pyramid);
    assert_eq!(hidden_by.len(), 4);
    assert_eq!(rendered_by.len(), 4);
    for mask in 0_u32..16 {
        let ready = |(tx, ty): (u32, u32)| {
            assert_eq!((tx / 2, ty / 2), (x, y));
            mask & (1 << (2 * (ty % 2) + tx % 2)) != 0
        };
        for (&id, &parent) in &hidden_by {
            let draws = u8::from(!ready(parent)) + u8::from(ready(rendered_by[&id]));
            assert_eq!(draws, 1, "mask {mask:04b}, building {id}");
        }
    }
}

#[test]
fn recentering_across_an_ancestor_edge_preserves_quantized_world_positions() {
    let (x, y) = earth3d_core::lon_lat_to_tile_xy(-73.986, 40.748, SKYLINE_ZOOM);
    let bounds = earth3d_core::tile_bounds(SKYLINE_ZOOM, x, y);
    let mut record = building();
    for point in &mut record.footprint.exterior {
        point.lon += bounds.min_lon + 73.9858;
        point.lat += bounds.max_lat - 40.7482;
    }
    let mut owners = ownership::Owners::default();
    let cfg = config();
    for (z, detail) in [
        (SKYLINE_ZOOM, MeshDetail::Skyline),
        (DETAIL_ZOOM, MeshDetail::Full),
    ] {
        let mesh = building_mesh(&record, detail).unwrap();
        let (old, mut tiled) = tile_mesh(&record, &mesh, z, &cfg).unwrap();
        let world = |(col, row): (u32, u32), points: &[Point<i32>]| {
            let axis = |tile: u32, u: i32| i64::from(tile) * i64::from(cfg.extent) + i64::from(u);
            points
                .iter()
                .map(|p| (axis(col, p.x()), axis(row, p.y())))
                .collect::<Vec<_>>()
        };
        let before = world(old, &tiled.points);
        let cell = owners.locate(1, z, old, &mut tiled, cfg.extent).unwrap();
        assert_ne!(old, cell);
        assert_eq!(
            cell,
            if z == SKYLINE_ZOOM {
                (x, y - 1)
            } else {
                (2 * x, 2 * y - 1)
            }
        );
        assert_eq!(world(cell, &tiled.points), before);
        delivery::compress(
            (z, cell.0, cell.1),
            vec![(1, &record, tiled)],
            Vec::new(),
            &cfg,
            Some(&mut owners),
            None,
        )
        .unwrap();
    }
}

#[test]
fn refinement_charges_the_stored_payload_and_keeps_geometry_exact() {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    let records = (0..128)
        .map(|i| shifted(f64::from(i) * 0.00003))
        .collect::<Vec<_>>();
    let cfg = config();
    let mut expected = encode_mesh_tiles(&records, &cfg).unwrap();
    let mut pyramid = Pyramid::default();
    pyramid
        .append(&records, &[], &cfg, MeshDetail::Full, None)
        .unwrap();
    let mut fast_peak = 0;
    let mut stored_peak = 0;
    for (id, bytes) in &pyramid.tiles {
        let tile = TileCoord::from(*id);
        let raw = expected.remove(&(tile.z(), tile.x(), tile.y())).unwrap();
        let mut decoded = vec![];
        flate2::read::GzDecoder::new(bytes.as_slice())
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded, raw);
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(&raw).unwrap();
        let fast = encoder.finish().unwrap();
        assert!(bytes.len() <= fast.len());
        fast_peak = fast_peak.max(fast.len());
        stored_peak = stored_peak.max(bytes.len());
    }
    assert!(expected.is_empty());
    assert!(stored_peak < fast_peak);
    let limit = MeshTileBudget {
        gzip_bytes: stored_peak,
        max_zoom: cfg.zoom,
        ..MeshTileBudget::default()
    };
    let mut bounded = Pyramid::default();
    let (_, more) = bounded
        .append(&records, &[], &cfg, MeshDetail::Full, Some(limit))
        .unwrap();
    assert!(!more);
    assert_eq!(bounded.tiles, pyramid.tiles);
}
