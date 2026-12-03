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

/// Built-in runway exclusion corridors for NYC metro airports (LGA, JFK, EWR, TEB).
#[must_use]
pub fn nyc_metro_runway_exclusions() -> Vec<ExclusionPolygon> {
    let segments = [
        (
            "KLGA-RWY-04-22",
            (-73.883_2, 40.768_2),
            (-73.864_5, 40.783_6),
            65.0,
        ),
        (
            "KLGA-RWY-13-31",
            (-73.887_3, 40.781_7),
            (-73.863_4, 40.772_8),
            65.0,
        ),
        (
            "KJFK-RWY-13R-31L",
            (-73.813_2, 40.651_8),
            (-73.767_6, 40.625_1),
            75.0,
        ),
        (
            "KJFK-RWY-13L-31R",
            (-73.794_6, 40.657_3),
            (-73.760_1, 40.637_0),
            75.0,
        ),
        (
            "KJFK-RWY-04L-22R",
            (-73.788_8, 40.628_2),
            (-73.761_1, 40.655_6),
            75.0,
        ),
        (
            "KJFK-RWY-04R-22L",
            (-73.776_7, 40.621_8),
            (-73.753_6, 40.644_6),
            75.0,
        ),
        (
            "KEWR-RWY-04L-22R",
            (-74.181_1, 40.677_7),
            (-74.161_6, 40.703_9),
            75.0,
        ),
        (
            "KEWR-RWY-04R-22L",
            (-74.177_7, 40.676_9),
            (-74.159_0, 40.701_9),
            75.0,
        ),
        (
            "KEWR-RWY-11-29",
            (-74.183_9, 40.695_2),
            (-74.162_2, 40.688_5),
            65.0,
        ),
        (
            "KTEB-RWY-01-19",
            (-74.063_3, 40.840_6),
            (-74.058_3, 40.859_2),
            55.0,
        ),
        (
            "KTEB-RWY-06-24",
            (-74.068_9, 40.844_5),
            (-74.053_1, 40.855_7),
            55.0,
        ),
    ];
    segments
        .into_iter()
        .filter_map(|(name, a, b, hw)| ExclusionPolygon::from_runway_segment(name, a, b, hw))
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
