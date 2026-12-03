//! Pure-Rust OpenStreetMap `.osm.pbf` reader for buildings and `building:part`s.

use std::collections::HashMap;
use std::path::Path;

use earth3d_core::{
    BuildingClass, BuildingRecord, FootprintPolygon, GeoBbox, LonLat, RoofShape, SourceTier,
    assign_facade_style, parse_color_hex_or_name, style::RegionArchetype,
};
use osmpbf::{Element, ElementReader};

use crate::error::IngestError;

struct RawOsmBuilding {
    id: i64,
    is_part: bool,
    refs: Vec<i64>,
    tags: HashMap<String, String>,
}

/// Reads closed `building` and `building:part` ways inside `bbox` from an `.osm.pbf` file.
///
/// # Errors
///
/// Returns [`IngestError::OsmPbf`] if the PBF file cannot be opened or decoded.
pub fn read_osm_pbf(path: &Path, bbox: GeoBbox) -> Result<Vec<BuildingRecord>, IngestError> {
    let reader =
        ElementReader::from_path(path).map_err(|err| IngestError::OsmPbf(err.to_string()))?;
    let mut raw_ways: Vec<RawOsmBuilding> = Vec::new();
    let mut needed_nodes: HashMap<i64, LonLat> = HashMap::new();

    reader
        .for_each(|elem| {
            if let Element::Way(way) = elem {
                let mut has_building = false;
                let mut is_part = false;
                let mut tags = HashMap::new();
                for (k, v) in way.tags() {
                    if k == "building" && v != "no" {
                        has_building = true;
                    } else if k == "building:part" && v != "no" {
                        is_part = true;
                    }
                    tags.insert(k.to_string(), v.to_string());
                }
                if has_building || is_part {
                    let refs: Vec<i64> = way.refs().collect();
                    for &nid in &refs {
                        needed_nodes.insert(nid, LonLat { lon: 0.0, lat: 0.0 });
                    }
                    raw_ways.push(RawOsmBuilding {
                        id: way.id(),
                        is_part,
                        refs,
                        tags,
                    });
                }
            }
        })
        .map_err(|err| IngestError::OsmPbf(err.to_string()))?;

    if raw_ways.is_empty() {
        return Ok(Vec::new());
    }

    let reader2 =
        ElementReader::from_path(path).map_err(|err| IngestError::OsmPbf(err.to_string()))?;
    reader2
        .for_each(|elem| match elem {
            Element::DenseNode(dn) => {
                if let Some(slot) = needed_nodes.get_mut(&dn.id()) {
                    *slot = LonLat {
                        lon: dn.lon(),
                        lat: dn.lat(),
                    };
                }
            }
            Element::Node(n) => {
                if let Some(slot) = needed_nodes.get_mut(&n.id()) {
                    *slot = LonLat {
                        lon: n.lon(),
                        lat: n.lat(),
                    };
                }
            }
            _ => {}
        })
        .map_err(|err| IngestError::OsmPbf(err.to_string()))?;

    let mut out = Vec::with_capacity(raw_ways.len());
    for way in raw_ways {
        if let Some(rec) = convert_way(way, &needed_nodes, bbox) {
            out.push(rec);
        }
    }
    Ok(out)
}

fn convert_way(
    way: RawOsmBuilding,
    nodes: &HashMap<i64, LonLat>,
    target_bbox: GeoBbox,
) -> Option<BuildingRecord> {
    let mut exterior = Vec::with_capacity(way.refs.len());
    for nid in way.refs {
        let &pt = nodes.get(&nid)?;
        if pt.lon == 0.0 && pt.lat == 0.0 {
            return None;
        }
        exterior.push(pt);
    }
    if exterior.len() < 3 {
        return None;
    }
    let poly = FootprintPolygon {
        exterior,
        interiors: Vec::new(),
    };
    let pbox = poly.bbox()?;
    if !pbox.intersects(&target_bbox) {
        return None;
    }
    let center = poly.centroid().unwrap_or_else(|| pbox.center());
    Some(build_osm_record(
        way.id,
        way.is_part,
        &way.tags,
        poly,
        center,
    ))
}

fn build_osm_record(
    id: i64,
    is_part: bool,
    tags: &HashMap<String, String>,
    poly: FootprintPolygon,
    center: LonLat,
) -> BuildingRecord {
    let height_m = tags
        .get("height")
        .and_then(|v| parse_osm_meters(v))
        .unwrap_or(0.0);
    let min_height_m = tags
        .get("min_height")
        .and_then(|v| parse_osm_meters(v))
        .unwrap_or(0.0);
    let num_floors = tags
        .get("building:levels")
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&v| v > 0);
    let class = BuildingClass::from_tags(
        tags.get("building").map(String::as_str),
        tags.get("amenity").map(String::as_str),
        height_m,
    );
    let (facade_style_id, floor_height_m) = assign_facade_style(
        class,
        height_m,
        poly.area_m2(),
        tags.get("building:material").map(String::as_str),
        tags.get("building:colour").map(String::as_str),
        RegionArchetype::from_lon_lat(center.lon, center.lat),
    );
    BuildingRecord {
        id: format!("osm:w{id}"),
        parent_id: None,
        is_part,
        has_parts: false,
        tier: if is_part {
            SourceTier::Tier0Landmark
        } else {
            SourceTier::Tier3GlobalBase
        },
        source: "osm-pbf".to_string(),
        footprint: poly,
        height_m,
        min_height_m,
        ground_elev_m: 0.0,
        skirt_depth_m: 3.0,
        num_floors,
        floor_height_m,
        roof_shape: tags
            .get("roof:shape")
            .map(|s| RoofShape::from_tag(s))
            .unwrap_or(RoofShape::Flat),
        roof_height_m: tags
            .get("roof:height")
            .and_then(|v| parse_osm_meters(v))
            .unwrap_or(0.0),
        roof_direction_deg: None,
        roof_rgb: tags
            .get("roof:colour")
            .and_then(|s| parse_color_hex_or_name(s))
            .unwrap_or([128, 128, 132]),
        facade_rgb: tags
            .get("building:colour")
            .and_then(|s| parse_color_hex_or_name(s)),
        facade_style_id,
        class,
        explicit_lod2: None,
    }
}

fn parse_osm_meters(raw: &str) -> Option<f32> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let num = trimmed.strip_suffix('m').unwrap_or(&trimmed).trim();
    num.parse::<f32>().ok()
}
