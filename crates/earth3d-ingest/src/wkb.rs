//! Pure-Rust ISO WKB / EWKB parser for the point, linear and polygonal geometries of open
//! vector datasets.

use earth3d_core::{FootprintPolygon, LonLat};

use crate::error::IngestError;

const WKB_SRID_FLAG: u32 = 0x2000_0000;
const WKB_Z_FLAG: u32 = 0x8000_0000;
const WKB_M_FLAG: u32 = 0x4000_0000;

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], IngestError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| IngestError::Wkb("offset overflow".to_string()))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| IngestError::Wkb("unexpected EOF".to_string()))?;
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, IngestError> {
        let b = self.take(1)?;
        b.first()
            .copied()
            .ok_or_else(|| IngestError::Wkb("unexpected EOF".to_string()))
    }

    fn read_u32(&mut self, little_endian: bool) -> Result<u32, IngestError> {
        let b = self.take(4)?;
        let arr: [u8; 4] = b
            .try_into()
            .map_err(|_| IngestError::Wkb("failed reading u32".to_string()))?;
        Ok(if little_endian {
            u32::from_le_bytes(arr)
        } else {
            u32::from_be_bytes(arr)
        })
    }

    fn read_f64(&mut self, little_endian: bool) -> Result<f64, IngestError> {
        let b = self.take(8)?;
        let arr: [u8; 8] = b
            .try_into()
            .map_err(|_| IngestError::Wkb("failed reading f64".to_string()))?;
        Ok(if little_endian {
            f64::from_le_bytes(arr)
        } else {
            f64::from_be_bytes(arr)
        })
    }
}

/// Decodes a WKB or EWKB `Polygon` or `MultiPolygon` byte buffer into [`FootprintPolygon`]s.
///
/// # Errors
///
/// Returns [`IngestError::Wkb`] if the buffer is malformed or not a polygonal geometry.
pub fn parse_wkb_polygons(bytes: &[u8]) -> Result<Vec<FootprintPolygon>, IngestError> {
    let mut cursor = Cursor::new(bytes);
    parse_geom(&mut cursor)
}

/// Decodes a WKB or EWKB `LineString` or `MultiLineString` into `(lon, lat)` vertex runs.
///
/// # Errors
///
/// Returns [`IngestError::Wkb`] if the buffer is malformed or not a linear geometry.
pub fn parse_wkb_linestrings(bytes: &[u8]) -> Result<Vec<Vec<LonLat>>, IngestError> {
    let mut cursor = Cursor::new(bytes);
    let le = read_endian(&mut cursor)?;
    let raw_type = cursor.read_u32(le)?;
    let (base_type, dims) = decode_type_and_dims(&mut cursor, le, raw_type)?;
    match base_type {
        2 => Ok(vec![parse_ring(&mut cursor, le, dims)?]),
        5 => {
            let count = cursor.read_u32(le)?;
            let mut lines = Vec::with_capacity((count as usize).min(1024));
            for _ in 0..count {
                let sub_le = read_endian(&mut cursor)?;
                let sub_raw = cursor.read_u32(sub_le)?;
                let (sub_base, sub_dims) = decode_type_and_dims(&mut cursor, sub_le, sub_raw)?;
                if sub_base != 2 {
                    return Err(IngestError::Wkb(format!(
                        "MultiLineString child is type {sub_base}, expected 2"
                    )));
                }
                lines.push(parse_ring(&mut cursor, sub_le, sub_dims)?);
            }
            Ok(lines)
        }
        other => Err(IngestError::Wkb(format!(
            "unsupported linear WKB geometry type {other}"
        ))),
    }
}

/// Decodes a WKB or EWKB `Point` or `MultiPoint` into `(lon, lat)` positions.
///
/// # Errors
///
/// Returns [`IngestError::Wkb`] if the buffer is malformed or not a point geometry.
pub fn parse_wkb_points(bytes: &[u8]) -> Result<Vec<LonLat>, IngestError> {
    let mut cursor = Cursor::new(bytes);
    let le = read_endian(&mut cursor)?;
    let raw_type = cursor.read_u32(le)?;
    let (base_type, dims) = decode_type_and_dims(&mut cursor, le, raw_type)?;
    match base_type {
        1 => Ok(parse_position(&mut cursor, le, dims)?.into_iter().collect()),
        4 => {
            let count = cursor.read_u32(le)?;
            let mut points = Vec::with_capacity((count as usize).min(1024));
            for _ in 0..count {
                let sub_le = read_endian(&mut cursor)?;
                let sub_raw = cursor.read_u32(sub_le)?;
                let (sub_base, sub_dims) = decode_type_and_dims(&mut cursor, sub_le, sub_raw)?;
                if sub_base != 1 {
                    return Err(IngestError::Wkb(format!(
                        "MultiPoint child is type {sub_base}, expected 1"
                    )));
                }
                points.extend(parse_position(&mut cursor, sub_le, sub_dims)?);
            }
            Ok(points)
        }
        other => Err(IngestError::Wkb(format!(
            "unsupported point WKB geometry type {other}"
        ))),
    }
}

fn parse_geom(cursor: &mut Cursor<'_>) -> Result<Vec<FootprintPolygon>, IngestError> {
    let le = read_endian(cursor)?;
    let raw_type = cursor.read_u32(le)?;
    let (base_type, dims) = decode_type_and_dims(cursor, le, raw_type)?;
    match base_type {
        3 => Ok(vec![parse_polygon_body(cursor, le, dims)?]),
        6 => {
            let count = cursor.read_u32(le)?;
            let mut polys = Vec::with_capacity((count as usize).min(1024));
            for _ in 0..count {
                let sub_le = read_endian(cursor)?;
                let sub_raw = cursor.read_u32(sub_le)?;
                let (sub_base, sub_dims) = decode_type_and_dims(cursor, sub_le, sub_raw)?;
                if sub_base != 3 {
                    return Err(IngestError::Wkb(format!(
                        "MultiPolygon child is type {sub_base}, expected 3"
                    )));
                }
                polys.push(parse_polygon_body(cursor, sub_le, sub_dims)?);
            }
            Ok(polys)
        }
        other => Err(IngestError::Wkb(format!(
            "unsupported WKB geometry type {other}"
        ))),
    }
}

fn read_endian(cursor: &mut Cursor<'_>) -> Result<bool, IngestError> {
    match cursor.read_u8()? {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(IngestError::Wkb(format!("invalid byte order {other}"))),
    }
}

fn decode_type_and_dims(
    cursor: &mut Cursor<'_>,
    le: bool,
    raw_type: u32,
) -> Result<(u32, usize), IngestError> {
    let has_srid = (raw_type & WKB_SRID_FLAG) != 0;
    let has_ewkb_z = (raw_type & WKB_Z_FLAG) != 0;
    let has_ewkb_m = (raw_type & WKB_M_FLAG) != 0;
    let masked = raw_type & 0x0FFF_FFFF;
    let base_type = masked % 1000;
    let iso_flag = masked / 1000;
    let mut dims = 2_usize;
    if has_ewkb_z || iso_flag == 1 || iso_flag == 3 {
        dims = dims.wrapping_add(1);
    }
    if has_ewkb_m || iso_flag == 2 || iso_flag == 3 {
        dims = dims.wrapping_add(1);
    }
    if has_srid {
        let _ = cursor.read_u32(le)?;
    }
    Ok((base_type, dims))
}

fn parse_polygon_body(
    cursor: &mut Cursor<'_>,
    le: bool,
    dims: usize,
) -> Result<FootprintPolygon, IngestError> {
    let num_rings = cursor.read_u32(le)?;
    if num_rings == 0 {
        return Err(IngestError::Wkb("polygon has 0 rings".to_string()));
    }
    let exterior = parse_ring(cursor, le, dims)?;
    let mut interiors = Vec::with_capacity((num_rings as usize).saturating_sub(1).min(64));
    for _ in 1..num_rings {
        let ring = parse_ring(cursor, le, dims)?;
        if ring.len() >= 3 {
            interiors.push(ring);
        }
    }
    Ok(FootprintPolygon {
        exterior,
        interiors,
    })
}

fn parse_ring(cursor: &mut Cursor<'_>, le: bool, dims: usize) -> Result<Vec<LonLat>, IngestError> {
    let num_pts = cursor.read_u32(le)?;
    let mut pts = Vec::with_capacity((num_pts as usize).min(4096));
    for _ in 0..num_pts {
        pts.extend(parse_position(cursor, le, dims)?);
    }
    Ok(pts)
}

/// One coordinate tuple; `None` for a non-finite position (WKB writes an empty point as NaNs).
fn parse_position(
    cursor: &mut Cursor<'_>,
    le: bool,
    dims: usize,
) -> Result<Option<LonLat>, IngestError> {
    let lon = cursor.read_f64(le)?;
    let lat = cursor.read_f64(le)?;
    for _ in 2..dims {
        cursor.read_f64(le)?;
    }
    Ok((lon.is_finite() && lat.is_finite()).then_some(LonLat { lon, lat }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_wkb_polygon() {
        let mut buf = Vec::new();
        buf.push(1); // LE
        buf.extend_from_slice(&3_u32.to_le_bytes()); // Polygon
        buf.extend_from_slice(&1_u32.to_le_bytes()); // 1 ring
        buf.extend_from_slice(&4_u32.to_le_bytes()); // 4 pts
        for (lon, lat) in [
            (-74.0_f64, 40.7_f64),
            (-73.9, 40.7),
            (-73.9, 40.8),
            (-74.0, 40.7),
        ] {
            buf.extend_from_slice(&lon.to_le_bytes());
            buf.extend_from_slice(&lat.to_le_bytes());
        }
        let polys = parse_wkb_polygons(&buf).expect("valid wkb");
        assert_eq!(polys.len(), 1);
        assert_eq!(polys[0].exterior.len(), 4);
    }

    #[test]
    fn decodes_wkb_linestring_and_multilinestring() {
        let line = |buf: &mut Vec<u8>, pts: &[(f64, f64)]| {
            buf.push(1);
            buf.extend_from_slice(&2_u32.to_le_bytes());
            buf.extend_from_slice(&(pts.len() as u32).to_le_bytes());
            for (lon, lat) in pts {
                buf.extend_from_slice(&lon.to_le_bytes());
                buf.extend_from_slice(&lat.to_le_bytes());
            }
        };
        let mut single = Vec::new();
        line(&mut single, &[(2.0, 48.0), (2.1, 48.1)]);
        let lines = parse_wkb_linestrings(&single).expect("linestring");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].len(), 2);

        let mut multi = vec![1];
        multi.extend_from_slice(&5_u32.to_le_bytes());
        multi.extend_from_slice(&2_u32.to_le_bytes());
        line(&mut multi, &[(0.0, 0.0), (1.0, 1.0)]);
        line(&mut multi, &[(2.0, 2.0), (3.0, 3.0), (4.0, 4.0)]);
        let lines = parse_wkb_linestrings(&multi).expect("multilinestring");
        assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), [2, 3]);
        assert!(parse_wkb_polygons(&single).is_err());
    }

    #[test]
    fn decodes_wkb_point_and_multipoint() {
        let point = |buf: &mut Vec<u8>, lon: f64, lat: f64| {
            buf.push(1);
            buf.extend_from_slice(&1_u32.to_le_bytes());
            buf.extend_from_slice(&lon.to_le_bytes());
            buf.extend_from_slice(&lat.to_le_bytes());
        };
        let mut single = Vec::new();
        point(&mut single, 139.77, 35.68);
        let pts = parse_wkb_points(&single).expect("point");
        assert_eq!(pts.len(), 1);
        assert_eq!((pts[0].lon, pts[0].lat), (139.77, 35.68));

        let mut multi = vec![1];
        multi.extend_from_slice(&4_u32.to_le_bytes());
        multi.extend_from_slice(&2_u32.to_le_bytes());
        point(&mut multi, 4.47, 51.91);
        point(&mut multi, 4.48, 51.92);
        assert_eq!(parse_wkb_points(&multi).expect("multipoint").len(), 2);

        let mut empty = Vec::new();
        point(&mut empty, f64::NAN, f64::NAN);
        assert!(parse_wkb_points(&empty).expect("empty point").is_empty());
        assert!(parse_wkb_linestrings(&single).is_err());
    }
}
