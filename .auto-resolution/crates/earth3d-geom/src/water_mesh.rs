//! Vector water clipping (`i_overlay`) and `earcutr` triangulation for `tiles/water_*.glb`.

use earth3d_core::{
    FootprintPolygon, GeoBbox, LonLat, MeshSurfaceKind, WaterClass, WaterPolygon, geodetic_to_enu,
};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::FloatOverlay;

use crate::mesh::BuildingMesh;

/// Vertex alpha marker for vector water surfaces (`COLOR_0.a == 10`).
pub const WATER_SURFACE_ALPHA: u8 = 10;

/// Clips and triangulates `waters` over a `grid_cols x grid_rows` grid around `clip_bbox`.
#[must_use]
pub fn generate_water_tile_meshes(
    waters: &[WaterPolygon],
    clip_bbox: GeoBbox,
    grid_cols: usize,
    grid_rows: usize,
) -> Vec<(GeoBbox, (f64, f64, f64), BuildingMesh)> {
    if waters.is_empty() || grid_cols == 0 || grid_rows == 0 {
        return Vec::new();
    }
    let dl = (clip_bbox.max_lon - clip_bbox.min_lon) / (grid_cols as f64);
    let dp = (clip_bbox.max_lat - clip_bbox.min_lat) / (grid_rows as f64);
    let mut cells = Vec::new();

    for r in 0..grid_rows {
        for c in 0..grid_cols {
            let min_lon = clip_bbox.min_lon + (c as f64) * dl;
            let min_lat = clip_bbox.min_lat + (r as f64) * dp;
            let Some(cell_box) = GeoBbox::new(min_lon, min_lat, min_lon + dl, min_lat + dp) else {
                continue;
            };
            let center = cell_box.center();
            let origin = (center.lon, center.lat, 0.0);
            let mut mesh = BuildingMesh::default();
            for (idx, wp) in waters.iter().enumerate() {
                if !wp.polygon.bbox().is_some_and(|b| b.intersects(&cell_box)) {
                    continue;
                }
                let Ok(fid) = u32::try_from(idx) else {
                    break;
                };
                append_clipped_water(wp, cell_box, origin, fid, &mut mesh);
            }
            if !mesh.indices.is_empty() {
                cells.push((cell_box, origin, mesh));
            }
        }
    }
    cells
}

fn append_clipped_water(
    wp: &WaterPolygon,
    cell: GeoBbox,
    origin: (f64, f64, f64),
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let clipped = clip_polygon_to_box(&wp.polygon, cell);
    let rgba = water_rgba(wp);
    let y = (wp.elev_m - (origin.2 as f32)) + 0.08;

    for poly in clipped {
        triangulate_water_poly(&poly, origin, y, rgba, fid, mesh);
    }
}

fn water_rgba(wp: &WaterPolygon) -> [u8; 4] {
    if wp.is_salt || matches!(wp.class, WaterClass::Ocean | WaterClass::River) {
        [32, 56, 52, WATER_SURFACE_ALPHA]
    } else {
        [34, 68, 76, WATER_SURFACE_ALPHA]
    }
}

fn clip_polygon_to_box(poly: &FootprintPolygon, cell: GeoBbox) -> Vec<FootprintPolygon> {
    let mut subject: Vec<Vec<[f64; 2]>> = Vec::with_capacity(1 + poly.interiors.len());
    subject.push(poly.exterior.iter().map(|p| [p.lon, p.lat]).collect());
    for hole in &poly.interiors {
        subject.push(hole.iter().map(|p| [p.lon, p.lat]).collect());
    }
    let clip = vec![vec![
        [cell.min_lon, cell.min_lat],
        [cell.max_lon, cell.min_lat],
        [cell.max_lon, cell.max_lat],
        [cell.min_lon, cell.max_lat],
    ]];
    let shapes = FloatOverlay::with_subj_and_clip(&subject, &clip)
        .overlay(OverlayRule::Intersect, FillRule::EvenOdd);

    let mut out = Vec::with_capacity(shapes.len());
    for shape in shapes {
        let Some(ext_raw) = shape.first() else {
            continue;
        };
        if ext_raw.len() < 3 {
            continue;
        }
        let exterior = ext_raw
            .iter()
            .map(|p| LonLat {
                lon: p[0],
                lat: p[1],
            })
            .collect();
        let interiors = shape
            .iter()
            .skip(1)
            .filter(|r| r.len() >= 3)
            .map(|r| {
                r.iter()
                    .map(|p| LonLat {
                        lon: p[0],
                        lat: p[1],
                    })
                    .collect()
            })
            .collect();
        out.push(FootprintPolygon {
            exterior,
            interiors,
        });
    }
    out
}

fn triangulate_water_poly(
    poly: &FootprintPolygon,
    origin: (f64, f64, f64),
    y: f32,
    rgba: [u8; 4],
    fid: u32,
    mesh: &mut BuildingMesh,
) {
    let mut flat = Vec::with_capacity(poly.exterior.len().saturating_mul(2));
    let mut holes = Vec::with_capacity(poly.interiors.len());
    for pt in &poly.exterior {
        let enu = geodetic_to_enu(pt.lon, pt.lat, origin.2, origin);
        flat.push(enu[0]);
        flat.push(enu[1]);
    }
    for hole in &poly.interiors {
        holes.push(flat.len() / 2);
        for pt in hole {
            let enu = geodetic_to_enu(pt.lon, pt.lat, origin.2, origin);
            flat.push(enu[0]);
            flat.push(enu[1]);
        }
    }
    let Ok(tris) = earcutr::earcut(&flat, &holes, 2) else {
        return;
    };
    let Ok(base) = u32::try_from(mesh.positions.len()) else {
        return;
    };
    for &[ef, nf] in flat.as_chunks::<2>().0 {
        let e = ef as f32;
        let n = nf as f32;
        mesh.positions.push([e, y, -n]);
        mesh.normals.push([0.0, 1.0, 0.0]);
        mesh.colors.push(rgba);
        mesh.uvs.push([e, -n]);
        mesh.feature_ids.push(fid);
    }
    for &[t0, t1, t2] in tris.as_chunks::<3>().0 {
        if let (Ok(a), Ok(b), Ok(c)) = (u32::try_from(t0), u32::try_from(t1), u32::try_from(t2))
            && let (Some(va), Some(vb), Some(vc)) = (
                mesh.positions.get((base + a) as usize),
                mesh.positions.get((base + b) as usize),
                mesh.positions.get((base + c) as usize),
            )
        {
            let ex = vb[0] - va[0];
            let ez = vb[2] - va[2];
            let fx = vc[0] - va[0];
            let fz = vc[2] - va[2];
            let cross_y = ez * fx - ex * fz;
            if cross_y >= 0.0 {
                mesh.indices
                    .extend_from_slice(&[base + a, base + b, base + c]);
            } else {
                mesh.indices
                    .extend_from_slice(&[base + a, base + c, base + b]);
            }
            mesh.surface_kinds.push(MeshSurfaceKind::Ground);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_and_triangulates_water_with_island_hole() {
        let outer = vec![
            LonLat {
                lon: -74.03,
                lat: 40.70,
            },
            LonLat {
                lon: -73.99,
                lat: 40.70,
            },
            LonLat {
                lon: -73.99,
                lat: 40.73,
            },
            LonLat {
                lon: -74.03,
                lat: 40.73,
            },
        ];
        let island = vec![
            LonLat {
                lon: -74.015,
                lat: 40.705,
            },
            LonLat {
                lon: -74.005,
                lat: 40.705,
            },
            LonLat {
                lon: -74.005,
                lat: 40.720,
            },
            LonLat {
                lon: -74.015,
                lat: 40.720,
            },
        ];
        let water = WaterPolygon {
            id: "hudson".to_string(),
            class: WaterClass::River,
            is_salt: true,
            elev_m: 0.0,
            polygon: FootprintPolygon {
                exterior: outer,
                interiors: vec![island],
            },
        };
        let clip = GeoBbox::new(-74.025, 40.70, -73.995, 40.73).expect("clip");
        let tiles = generate_water_tile_meshes(&[water], clip, 2, 2);
        assert_eq!(tiles.len(), 4);
        for (_, _, m) in tiles {
            assert!(!m.indices.is_empty());
            assert!(m.colors.iter().all(|c| c[3] == WATER_SURFACE_ALPHA));
            assert!(m.normals.iter().all(|n| n[1] > 0.99));
        }
    }
}
