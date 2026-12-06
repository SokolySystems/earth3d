//! Airport runway exclusion zone clipping via `i_overlay` polygon boolean difference.

use std::path::Path;

use earth3d_core::{BuildingRecord, FootprintPolygon, GeoBbox, LonLat};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::FloatOverlay;
use serde::Deserialize;

use crate::error::GeomError;

/// Named runway or approach exclusion polygon in WGS84 degrees.
#[derive(Clone, Debug)]
pub struct ExclusionPolygon {
    /// Runway/airport identifier (e.g. `"KLGA-RWY-04-22"`).
    pub name: String,
    /// Bounding box for fast pre-filtering.
    pub bbox: GeoBbox,
    /// Exterior polygon ring in WGS84 `(lon, lat)`.
    pub exterior: Vec<LonLat>,
}

impl ExclusionPolygon {
    /// Constructs an [`ExclusionPolygon`] from an oriented rectangle `(lon0,lat0) -> (lon1,lat1)` with half-width in degrees.
    #[must_use]
    pub fn from_runway_segment(
        name: &str,
        a: (f64, f64),
        b: (f64, f64),
        half_width_m: f64,
    ) -> Option<Self> {
        let mid_lat = 0.5 * (a.1 + b.1);
        let m_per_deg_lon = 111_320.0 * mid_lat.to_radians().cos().abs().max(0.1);
        let m_per_deg_lat = 110_574.0;
        let dx_m = (b.0 - a.0) * m_per_deg_lon;
        let dy_m = (b.1 - a.1) * m_per_deg_lat;
        let len = dx_m.hypot(dy_m).max(1.0);
        let nx_m = -dy_m / len * half_width_m;
        let ny_m = dx_m / len * half_width_m;
        let dlon = nx_m / m_per_deg_lon;
        let dlat = ny_m / m_per_deg_lat;
        let exterior = vec![
            LonLat {
                lon: a.0 + dlon,
                lat: a.1 + dlat,
            },
            LonLat {
                lon: b.0 + dlon,
                lat: b.1 + dlat,
            },
            LonLat {
                lon: b.0 - dlon,
                lat: b.1 - dlat,
            },
            LonLat {
                lon: a.0 - dlon,
                lat: a.1 - dlat,
            },
        ];
        let poly = FootprintPolygon {
            exterior: exterior.clone(),
            interiors: Vec::new(),
        };
        let bbox = poly.bbox()?;
        Some(Self {
            name: name.to_string(),
            bbox,
            exterior,
        })
    }
}

/// Clearance half-width around a runway centreline (metres): roughly the graded runway strip,
/// so terminals and hangars beside the strip survive while anything on it is cut.
pub const RUNWAY_CLEARANCE_HALF_WIDTH_M: f64 = 75.0;

/// Builds exclusion rectangles along every edge of each named runway centreline.
#[must_use]
pub fn runway_exclusions(
    runways: &[(String, Vec<LonLat>)],
    half_width_m: f64,
) -> Vec<ExclusionPolygon> {
    runways
        .iter()
        .flat_map(|(name, line)| {
            line.windows(2).filter_map(move |w| match w {
                [a, b] => ExclusionPolygon::from_runway_segment(
                    name,
                    (a.lon, a.lat),
                    (b.lon, b.lat),
                    half_width_m,
                ),
                _ => None,
            })
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct GeoJsonFile {
    features: Vec<GeoJsonFeature>,
}

#[derive(Debug, Deserialize)]
struct GeoJsonFeature {
    properties: Option<serde_json::Value>,
    geometry: Option<GeoJsonGeom>,
}

#[derive(Debug, Deserialize)]
struct GeoJsonGeom {
    #[serde(rename = "type")]
    kind: String,
    coordinates: serde_json::Value,
}

/// Loads custom airport exclusion polygons from a GeoJSON `FeatureCollection` file.
///
/// # Errors
///
/// Returns [`GeomError::Io`] or [`GeomError::Json`] if the file cannot be read or parsed.
pub fn load_exclusions_geojson(path: &Path) -> Result<Vec<ExclusionPolygon>, GeomError> {
    let raw = std::fs::read(path).map_err(|source| GeomError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let fc: GeoJsonFile =
        serde_json::from_slice(&raw).map_err(|err| GeomError::Json(err.to_string()))?;
    let mut out = Vec::new();
    for (idx, feat) in fc.features.into_iter().enumerate() {
        let name = feat
            .properties
            .as_ref()
            .and_then(|p| p.get("name"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("zone_{idx}"));
        let Some(geom) = feat.geometry else {
            continue;
        };
        if geom.kind == "Polygon"
            && let Some(ring_val) = geom.coordinates.as_array().and_then(|a| a.first())
            && let Some(exterior) = parse_ring_json(ring_val)
            && let Some(bbox) = (FootprintPolygon {
                exterior: exterior.clone(),
                interiors: Vec::new(),
            })
            .bbox()
        {
            out.push(ExclusionPolygon {
                name,
                bbox,
                exterior,
            });
        }
    }
    Ok(out)
}

fn parse_ring_json(val: &serde_json::Value) -> Option<Vec<LonLat>> {
    let arr = val.as_array()?;
    let mut pts = Vec::with_capacity(arr.len());
    for item in arr {
        let pair = item.as_array()?;
        let lon = pair.first()?.as_f64()?;
        let lat = pair.get(1)?.as_f64()?;
        pts.push(LonLat { lon, lat });
    }
    (pts.len() >= 3).then_some(pts)
}

/// Removes or clips any building footprints encroaching upon `exclusions`, returning clipped count.
pub fn apply_airport_clearance(
    buildings: &mut Vec<BuildingRecord>,
    exclusions: &[ExclusionPolygon],
) -> usize {
    if exclusions.is_empty() {
        return 0;
    }
    let mut affected = 0_usize;
    let mut kept = Vec::with_capacity(buildings.len());

    for mut rec in std::mem::take(buildings) {
        let Some(bbox) = rec.footprint.bbox() else {
            continue;
        };
        let overlapping: Vec<&ExclusionPolygon> = exclusions
            .iter()
            .filter(|ex| ex.bbox.intersects(&bbox))
            .collect();
        if overlapping.is_empty() {
            kept.push(rec);
            continue;
        }
        let subj = vec![footprint_to_overlay(&rec.footprint)];
        let clips: Vec<Vec<Vec<[f64; 2]>>> = overlapping
            .iter()
            .map(|ex| vec![ex.exterior.iter().map(|p| [p.lon, p.lat]).collect()])
            .collect();
        let diff = FloatOverlay::with_subj_and_clip(&subj, &clips)
            .overlay(OverlayRule::Difference, FillRule::EvenOdd);
        let original_area = rec.footprint.area_m2();
        let Some(first_shape) = diff.into_iter().next() else {
            affected = affected.saturating_add(1);
            continue;
        };
        let Some(new_poly) = shape_to_footprint(&first_shape) else {
            affected = affected.saturating_add(1);
            continue;
        };
        let new_area = new_poly.area_m2();
        if new_area < 4.0 {
            affected = affected.saturating_add(1);
            continue;
        }
        if new_area < original_area * 0.99 {
            affected = affected.saturating_add(1);
        }
        rec.footprint = new_poly;
        kept.push(rec);
    }

    *buildings = kept;
    affected
}

fn footprint_to_overlay(poly: &FootprintPolygon) -> Vec<Vec<[f64; 2]>> {
    let mut rings = Vec::with_capacity(1 + poly.interiors.len());
    rings.push(poly.exterior.iter().map(|p| [p.lon, p.lat]).collect());
    for hole in &poly.interiors {
        rings.push(hole.iter().map(|p| [p.lon, p.lat]).collect());
    }
    rings
}

fn shape_to_footprint(shape: &[Vec<[f64; 2]>]) -> Option<FootprintPolygon> {
    let ext = shape.first()?;
    if ext.len() < 3 {
        return None;
    }
    let exterior = ext.iter().map(|&[lon, lat]| LonLat { lon, lat }).collect();
    let interiors = shape
        .iter()
        .skip(1)
        .filter(|r| r.len() >= 3)
        .map(|r| r.iter().map(|&[lon, lat]| LonLat { lon, lat }).collect())
        .collect();
    Some(FootprintPolygon {
        exterior,
        interiors,
    })
}

#[cfg(test)]
mod tests;
