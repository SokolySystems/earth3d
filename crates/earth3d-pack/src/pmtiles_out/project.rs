//! Web Mercator projection, tile coverage and tile-local clipping shared by every MVT layer.

use std::f64::consts::PI;

use earth3d_core::{GeoBbox, LonLat};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::FloatOverlay;

use crate::mvt::TilePolygon;

pub(super) const TILE_EXTENT: f64 = 4_096.0;
/// Tile units kept beyond each tile edge so strokes and outlines meet across tiles.
pub(super) const CLIP_BUFFER: f64 = 64.0;
const MAX_MERCATOR_LAT: f64 = 85.051_128_78;

/// Unit-square Web Mercator position (`0..1` on both axes, `y` down).
pub(super) fn mercator(pt: LonLat) -> [f64; 2] {
    let x = (pt.lon + 180.0) / 360.0;
    let lat_rad = pt
        .lat
        .clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT)
        .to_radians();
    let y = (1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / PI) * 0.5;
    [x, y]
}

pub(super) fn project_ring(pts: &[LonLat]) -> Vec<[f64; 2]> {
    pts.iter().map(|pt| mercator(*pt)).collect()
}

/// Axis-aligned extent of a projected geometry.
#[derive(Clone, Copy, Debug)]
pub(super) struct MercBox {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

impl MercBox {
    pub(super) fn of(points: &[[f64; 2]]) -> Option<Self> {
        let &first = points.first()?;
        let mut bx = Self {
            min: first,
            max: first,
        };
        for &[x, y] in points {
            bx.min = [bx.min[0].min(x), bx.min[1].min(y)];
            bx.max = [bx.max[0].max(x), bx.max[1].max(y)];
        }
        Some(bx)
    }

    /// Extent of a geographic bounding box.
    pub(super) fn of_bounds(bounds: GeoBbox) -> Option<Self> {
        let corner = |lon, lat| mercator(LonLat { lon, lat });
        Self::of(&[
            corner(bounds.min_lon, bounds.max_lat),
            corner(bounds.max_lon, bounds.min_lat),
        ])
    }

    /// Longer side in tile units at `zoom`.
    pub(super) fn span_units(&self, zoom: u8) -> f64 {
        let n = f64::from(1_u32 << zoom) * TILE_EXTENT;
        (self.max[0] - self.min[0]).max(self.max[1] - self.min[1]) * n
    }

    /// Inclusive `(x0, y0, x1, y1)` tile range at `zoom` touched by the box plus `pad_units`.
    pub(super) fn covered_tiles(&self, zoom: u8, pad_units: f64) -> Option<(u32, u32, u32, u32)> {
        let n = 1_u32 << zoom;
        let nf = f64::from(n);
        let pad = pad_units / TILE_EXTENT;
        let tile = |v: f64| (v.floor() as i64).clamp(0, i64::from(n) - 1) as u32;
        let x0 = tile(self.min[0] * nf - pad);
        let x1 = tile(self.max[0] * nf + pad);
        let y0 = tile(self.min[1] * nf - pad);
        let y1 = tile(self.max[1] * nf + pad);
        (x0 <= x1 && y0 <= y1).then_some((x0, y0, x1, y1))
    }
}

fn to_tile(pt: [f64; 2], zoom: u8, tile_x: u32, tile_y: u32) -> [f64; 2] {
    let n = f64::from(1_u32 << zoom);
    [
        (pt[0] * n - f64::from(tile_x)) * TILE_EXTENT,
        (pt[1] * n - f64::from(tile_y)) * TILE_EXTENT,
    ]
}

fn quantize(pt: [f64; 2]) -> (i32, i32) {
    (pt[0].round() as i32, pt[1].round() as i32)
}

/// Clips a polygon with holes to the buffered tile square, in integer tile coordinates.
pub(super) fn clip_polygon_to_tile(
    exterior: &[[f64; 2]],
    interiors: &[Vec<[f64; 2]>],
    (zoom, tile_x, tile_y): (u8, u32, u32),
) -> Vec<TilePolygon> {
    if exterior.len() < 3 {
        return Vec::new();
    }
    let local = |ring: &[[f64; 2]]| -> Vec<[f64; 2]> {
        ring.iter()
            .map(|&pt| to_tile(pt, zoom, tile_x, tile_y))
            .collect()
    };
    let mut shape = Vec::with_capacity(1 + interiors.len());
    shape.push(local(exterior));
    shape.extend(interiors.iter().filter(|h| h.len() >= 3).map(|h| local(h)));
    let (lo, hi) = (-CLIP_BUFFER, TILE_EXTENT + CLIP_BUFFER);
    let clip_rect = vec![[lo, lo], [hi, lo], [hi, hi], [lo, hi]];
    let clipped = FloatOverlay::with_subj_and_clip(&[shape], &clip_rect)
        .overlay(OverlayRule::Intersect, FillRule::EvenOdd);

    let ring = |pts: &[[f64; 2]]| -> Vec<(i32, i32)> { pts.iter().map(|&p| quantize(p)).collect() };
    let mut out = Vec::with_capacity(clipped.len());
    for part in clipped {
        let Some((ext, holes)) = part.split_first() else {
            continue;
        };
        let exterior = ring(ext);
        if exterior.len() < 3 {
            continue;
        }
        let interiors = holes
            .iter()
            .map(|h| ring(h))
            .filter(|h| h.len() >= 3)
            .collect();
        out.push(TilePolygon {
            exterior,
            interiors,
        });
    }
    out
}

/// Liang–Barsky clip of segment `a`–`b` to the square `lo..=hi`.
fn clip_segment(a: [f64; 2], b: [f64; 2], lo: f64, hi: f64) -> Option<([f64; 2], [f64; 2])> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (p, q) in [
        (-dx, a[0] - lo),
        (dx, hi - a[0]),
        (-dy, a[1] - lo),
        (dy, hi - a[1]),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let r = q / p;
        if p < 0.0 {
            t0 = t0.max(r);
        } else {
            t1 = t1.min(r);
        }
        if t0 > t1 {
            return None;
        }
    }
    // Unclipped ends stay bit-identical to the input so consecutive segments chain.
    let at = |t: f64| [a[0] + dx * t, a[1] + dy * t];
    Some((
        if t0 == 0.0 { a } else { at(t0) },
        if t1 == 1.0 { b } else { at(t1) },
    ))
}

/// A line part being assembled: its quantized vertices and its exact last position.
type OpenPart = (Vec<(i32, i32)>, [f64; 2]);

/// Clips a polyline to the buffered tile square; a line leaving and re-entering the tile
/// yields one part per visit.
pub(super) fn clip_line_to_tile(
    points: &[[f64; 2]],
    (zoom, tile_x, tile_y): (u8, u32, u32),
) -> Vec<Vec<(i32, i32)>> {
    let (lo, hi) = (-CLIP_BUFFER, TILE_EXTENT + CLIP_BUFFER);
    let mut parts: Vec<Vec<(i32, i32)>> = Vec::new();
    let mut open: Option<OpenPart> = None;
    let mut close = |part: Option<OpenPart>| {
        if let Some((pts, _)) = part
            && pts.len() >= 2
        {
            parts.push(pts);
        }
    };
    for pair in points.windows(2) {
        let [a, b] = pair else { continue };
        let (a, b) = (
            to_tile(*a, zoom, tile_x, tile_y),
            to_tile(*b, zoom, tile_x, tile_y),
        );
        let Some((ca, cb)) = clip_segment(a, b, lo, hi) else {
            close(open.take());
            continue;
        };
        let continues = open.as_ref().is_some_and(|(_, end)| *end == ca);
        if !continues {
            close(open.take());
            open = Some((vec![quantize(ca)], ca));
        }
        if let Some((pts, end)) = open.as_mut() {
            let q = quantize(cb);
            if pts.last() != Some(&q) {
                pts.push(q);
            }
            *end = cb;
        }
    }
    close(open.take());
    parts
}

/// MLT point layers use the same extent, boundary ownership and rounding as MVT.
pub(crate) fn owned_point(pt: LonLat, zoom: u8) -> Option<((u32, u32), (i32, i32))> {
    let xy = mercator(pt);
    let (x, y, _, _) = MercBox::of(&[xy])?.covered_tiles(zoom, 0.0)?;
    Some(((x, y), point_in_tile(xy, (zoom, x, y))?))
}

/// Tile-local position of a point that lies inside the tile proper (points are written to
/// exactly one tile).
pub(super) fn point_in_tile(
    pt: [f64; 2],
    (zoom, tile_x, tile_y): (u8, u32, u32),
) -> Option<(i32, i32)> {
    let local = to_tile(pt, zoom, tile_x, tile_y);
    let inside = |v: f64| (0.0..TILE_EXTENT).contains(&v);
    (inside(local[0]) && inside(local[1])).then(|| quantize(local))
}
