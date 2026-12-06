//! NYC Open Data Building Footprints (`5zhs-2jue`) GeoJSON Socrata API reader.

use earth3d_core::{
    BuildingClass, BuildingRecord, FootprintPolygon, GeoBbox, LonLat, RoofShape, SourceProvenance,
    SourceTier, assign_facade_style, style::RegionArchetype,
};
use serde::Deserialize;

use crate::error::IngestError;
use crate::http_cache::HttpCache;

/// Geographic bounding box covering New York City's five boroughs.
pub const NYC_OPEN_DATA_BBOX: GeoBbox = GeoBbox {
    min_lon: -74.260,
    min_lat: 40.495,
    max_lon: -73.700,
    max_lat: 40.920,
};

const NYC_FOOTPRINTS_ENDPOINT: &str = "https://data.cityofnewyork.us/resource/5zhs-2jue.geojson";
const FEET_TO_METERS: f64 = 0.3048;
const PAGE_SIZE: usize = 50_000;

#[derive(Debug, Deserialize)]
struct GeoJsonCollection {
    features: Vec<GeoJsonFeature>,
}

#[derive(Debug, Deserialize)]
struct GeoJsonFeature {
    geometry: Option<GeoJsonGeometry>,
    properties: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct GeoJsonGeometry {
    #[serde(rename = "type")]
    geom_type: String,
    coordinates: serde_json::Value,
}

/// Fetches NYC Open Data Building Footprints intersecting `bbox` (in meters, converted from feet).
///
/// # Errors
///
/// Returns [`IngestError`] if the Socrata endpoint fails or returns malformed GeoJSON.
pub fn fetch_nyc_footprints(
    cache: &HttpCache,
    bbox: GeoBbox,
) -> Result<(Vec<BuildingRecord>, Option<SourceProvenance>), IngestError> {
    if !bbox.intersects(&NYC_OPEN_DATA_BBOX) {
        return Ok((Vec::new(), None));
    }
    let clipped = GeoBbox::new(
        bbox.min_lon.max(NYC_OPEN_DATA_BBOX.min_lon),
        bbox.min_lat.max(NYC_OPEN_DATA_BBOX.min_lat),
        bbox.max_lon.min(NYC_OPEN_DATA_BBOX.max_lon),
        bbox.max_lat.min(NYC_OPEN_DATA_BBOX.max_lat),
    )
    .unwrap_or(bbox);

    let mut records = Vec::new();
    let mut offset = 0_usize;
    loop {
        let url = format!(
            "{NYC_FOOTPRINTS_ENDPOINT}?$where=within_box(the_geom,{:.6},{:.6},{:.6},{:.6})&$order=objectid&$limit={PAGE_SIZE}&$offset={offset}",
            clipped.max_lat, clipped.min_lon, clipped.min_lat, clipped.max_lon
        );
        let page: GeoJsonCollection = cache.get_json(&url)?;
        let count = page.features.len();
        for feat in page.features {
            push_nyc_feature(feat, &mut records);
        }
        if count < PAGE_SIZE {
            break;
        }
        offset = offset.saturating_add(PAGE_SIZE);
    }

    let provenance = SourceProvenance {
        source: "nyc-opendata-footprints".to_string(),
        license: "NYC Open Data Terms of Use".to_string(),
        reference: NYC_FOOTPRINTS_ENDPOINT.to_string(),
        feature_count: records.len(),
    };
    Ok((records, Some(provenance)))
}

fn push_nyc_feature(feat: GeoJsonFeature, out: &mut Vec<BuildingRecord>) {
    let Some(geom) = feat.geometry else {
        return;
    };
    let polys = parse_geojson_polygons(&geom);
    if polys.is_empty() {
        return;
    }
    let props = &feat.properties;
    let base_id = prop_str(props, "doitt_id")
        .or_else(|| prop_str(props, "bin"))
        .or_else(|| prop_str(props, "objectid"))
        .unwrap_or_else(|| format!("nyc_{}", out.len()));
    let height_m = prop_f64(props, "height_roof")
        .map(|ft| (ft * FEET_TO_METERS) as f32)
        .unwrap_or(0.0);
    let ground_elev_m = prop_f64(props, "ground_elevation")
        .map(|ft| (ft * FEET_TO_METERS) as f32)
        .unwrap_or(0.0);
    let feat_code = prop_str(props, "feature_code").unwrap_or_default();
    let class = match feat_code.as_str() {
        "5110" => BuildingClass::Outbuilding,
        _ if height_m >= 80.0 => BuildingClass::Skyscraper,
        _ => BuildingClass::Unknown,
    };

    for (idx, poly) in polys.into_iter().enumerate() {
        let Some(pbox) = poly.bbox() else {
            continue;
        };
        let center = poly.centroid().unwrap_or_else(|| pbox.center());
        let (facade_style_id, floor_height_m) = assign_facade_style(
            class,
            height_m,
            poly.area_m2(),
            None,
            None,
            RegionArchetype::from_lon_lat(center.lon, center.lat),
        );
        let id = if idx == 0 {
            format!("nyc:{base_id}")
        } else {
            format!("nyc:{base_id}#{idx}")
        };
        out.push(BuildingRecord {
            id,
            parent_id: None,
            is_part: false,
            has_parts: false,
            tier: SourceTier::Tier1MunicipalLod2,
            source: "nyc-opendata-footprints".to_string(),
            footprint: poly,
            height_m,
            min_height_m: 0.0,
            ground_elev_m,
            skirt_depth_m: 3.0,
            num_floors: None,
            floor_height_m,
            roof_shape: RoofShape::Flat,
            roof_height_m: 0.0,
            roof_direction_deg: None,
            roof_rgb: [128, 128, 132],
            facade_rgb: None,
            facade_style_id,
            class,
            explicit_lod2: None,
        });
    }
}

fn parse_geojson_polygons(geom: &GeoJsonGeometry) -> Vec<FootprintPolygon> {
    match geom.geom_type.as_str() {
        "Polygon" => parse_polygon_rings(&geom.coordinates).into_iter().collect(),
        "MultiPolygon" => geom
            .coordinates
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(parse_polygon_rings)
            .collect(),
        _ => Vec::new(),
    }
}

fn parse_polygon_rings(val: &serde_json::Value) -> Option<FootprintPolygon> {
    let rings = val.as_array()?;
    let exterior = parse_ring(rings.first()?)?;
    if exterior.len() < 3 {
        return None;
    }
    let interiors = rings
        .iter()
        .skip(1)
        .filter_map(parse_ring)
        .filter(|r| r.len() >= 3)
        .collect();
    Some(FootprintPolygon {
        exterior,
        interiors,
    })
}

fn parse_ring(val: &serde_json::Value) -> Option<Vec<LonLat>> {
    let arr = val.as_array()?;
    let mut pts = Vec::with_capacity(arr.len());
    for pair in arr {
        let coords = pair.as_array()?;
        let lon = coords.first()?.as_f64()?;
        let lat = coords.get(1)?.as_f64()?;
        if lon.is_finite() && lat.is_finite() {
            pts.push(LonLat { lon, lat });
        }
    }
    Some(pts)
}

fn prop_str(props: &serde_json::Value, key: &str) -> Option<String> {
    let val = props.get(key)?;
    match val {
        serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn prop_f64(props: &serde_json::Value, key: &str) -> Option<f64> {
    let val = props.get(key)?;
    match val {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}
