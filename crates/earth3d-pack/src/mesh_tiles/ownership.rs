//! MapLibre suppresses an entire coarse mesh when its bounding-box
//! midpoint is inside a drawn descendant. Derive that descendant from the
//! wire geometry, since grid welding and roof details can change the bounds.
use super::*;
use earth3d_core::vector_layer::{DETAIL_ZOOM, SKYLINE_ZOOM};
use mlt_core::{Decoder, Parser};

type Cell = (u32, u32);

#[derive(Default)]
pub(super) struct Owners {
    children: BTreeMap<u64, Cell>,
}

impl Owners {
    pub(super) fn locate(
        &self,
        id: u64,
        zoom: u8,
        anchor: Cell,
        mesh: &mut TileMesh,
        extent: u32,
    ) -> Result<Cell, PackError> {
        let failure = || PackError::MeshCoverage { zoom, id };
        let cell = match zoom {
            SKYLINE_ZOOM => {
                let (x, y) = midpoint_sum(&mesh.points).ok_or_else(failure)?;
                let axis = |base: u32, sum: i64| {
                    let offset = sum.checked_div_euclid(2 * i64::from(extent))?;
                    u32::try_from((i64::from(base) + offset).clamp(0, (1_i64 << zoom) - 1)).ok()
                };
                (
                    axis(anchor.0, x).ok_or_else(failure)?,
                    axis(anchor.1, y).ok_or_else(failure)?,
                )
            }
            DETAIL_ZOOM => *self.children.get(&id).ok_or_else(failure)?,
            _ => return Err(failure()),
        };
        if anchor != cell {
            // An integer translation keeps all world positions and triangles
            // unchanged, even for corners lying outside the owning cell.
            let shift = |value: i32, from: u32, to: u32| {
                let delta = (i64::from(from) - i64::from(to)).checked_mul(i64::from(extent))?;
                i32::try_from(i64::from(value).checked_add(delta)?).ok()
            };
            for point in &mut mesh.points {
                *point = Point::new(
                    shift(point.x(), anchor.0, cell.0).ok_or_else(failure)?,
                    shift(point.y(), anchor.1, cell.1).ok_or_else(failure)?,
                );
            }
        }
        Ok(cell)
    }

    pub(super) fn encode(
        &mut self,
        (zoom, x, y): MeshTileKey,
        meshes: TileBuildings<'_>,
        cfg: &MeshTilesConfig,
    ) -> Result<Vec<u8>, PackError> {
        let mut expected: BTreeMap<_, _> = meshes
            .iter()
            .map(|(id, _, m)| (*id, m.triangles.len()))
            .collect();
        let bytes = encode_tile((x, y), meshes, cfg)?;
        let fail = |reason: &str| PackError::MeshTile {
            x,
            y,
            reason: format!("z{zoom} {reason}"),
        };
        let decode = |err| mlt_error((x, y), &err);
        let mut layers = Parser::default().parse_layers(&bytes).map_err(decode)?;
        let layer = layers
            .pop()
            .ok_or_else(|| fail("missing mesh layer"))?
            .into_tile(&mut Decoder::default())
            .map_err(decode)?
            .ok_or_else(|| fail("unreadable mesh layer"))?;
        if !layers.is_empty() || !layer.is_meshes() || layer.extent().get() != cfg.extent {
            return Err(fail("unexpected mesh profile"));
        }
        for f in layer.features() {
            let id = f.id().ok_or_else(|| fail("missing mesh id"))?;
            let missing = || PackError::MeshCoverage { zoom, id };
            let count = expected.remove(&id).ok_or_else(missing)?;
            if f.triangles().map(|t| t.len()) != Some(count) {
                return Err(missing());
            }
            if zoom == SKYLINE_ZOOM {
                let Geometry::MultiPoint(points) = f.geometry() else {
                    return Err(missing());
                };
                let (u, v) = midpoint_sum(&points.0).ok_or_else(missing)?;
                // MapLibre stores the scaled midpoint as f32. Compare in
                // half-tile units so rounding agrees even for large extents.
                let scale = 1.0 / f64::from(cfg.extent);
                let bit = |sum: i64| u32::from((sum as f64 * scale) as f32 >= 1.0);
                if self
                    .children
                    .insert(id, (2 * x + bit(u), 2 * y + bit(v)))
                    .is_some()
                {
                    return Err(missing());
                }
            } else if self.children.get(&id) != Some(&(x, y)) {
                return Err(missing());
            }
        }
        if let Some((&id, _)) = expected.first_key_value() {
            return Err(PackError::MeshCoverage { zoom, id });
        }
        Ok(bytes)
    }
}

// Twice the midpoint preserves half-unit ties. The east and south
// quadrants include their starting coordinate.
fn midpoint_sum(points: &[Point<i32>]) -> Option<(i64, i64)> {
    let first = points.first()?;
    let (mut west, mut east, mut north, mut south) = (first.x(), first.x(), first.y(), first.y());
    for p in points {
        west = west.min(p.x());
        east = east.max(p.x());
        north = north.min(p.y());
        south = south.max(p.y());
    }
    Some((
        i64::from(west) + i64::from(east),
        i64::from(north) + i64::from(south),
    ))
}
