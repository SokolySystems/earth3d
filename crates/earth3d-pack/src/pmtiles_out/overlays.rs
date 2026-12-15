//! Roads, water, bridges, tunnels and trees as MVT features, projected from the core types the
//! region build already holds.

use earth3d_core::{BridgeSpec, LonLat, RoadClass, RoadSegment, TunnelPortalSpec, WaterPolygon};
use serde::Serialize;

use super::project::{
    MercBox, clip_line_to_tile, clip_polygon_to_tile, mercator, point_in_tile, project_ring,
};
use super::schema::OverlayLayer;
use crate::mvt::{AttributeValue, EncodedFeature, FeatureGeometry};

/// A tunnelled portion of a road or rail centreline.
#[derive(Clone, Debug, PartialEq)]
pub struct TunnelWay {
    /// Name from the source, if any.
    pub name: Option<String>,
    /// Render bucket.
    pub class: RoadClass,
    /// Paved or track width in metres.
    pub width_m: f32,
    /// Tagged lane count, when the source carries one.
    pub lanes: Option<u8>,
    /// Vertical order among crossing ways (negative below ground).
    pub level: i32,
    /// Centreline.
    pub points: Vec<LonLat>,
}

/// Non-building layers written to the vector tile archive; every slice may be empty.
#[derive(Clone, Copy, Debug, Default)]
pub struct VectorOverlays<'a> {
    /// Road and rail centrelines.
    pub roads: &'a [RoadSegment],
    /// Water polygons.
    pub waters: &'a [WaterPolygon],
    /// Modelled bridges.
    pub bridges: &'a [BridgeSpec],
    /// Tunnelled centreline portions.
    pub tunnels: &'a [TunnelWay],
    /// Tunnel mouths.
    pub portals: &'a [TunnelPortalSpec],
    /// Tree instances as `[lon, lat, elev_m, radius_m, seed]`.
    pub trees: &'a [[f64; 5]],
}

enum Shape {
    Line(Vec<[f64; 2]>),
    Polygon {
        exterior: Vec<[f64; 2]>,
        interiors: Vec<Vec<[f64; 2]>>,
    },
    Point([f64; 2]),
}

/// One overlay feature in unit Web Mercator, ready to be cut into tiles.
pub(super) struct OverlayFeature {
    pub layer: OverlayLayer,
    /// Lowest zoom the feature is written at.
    pub min_zoom: u8,
    pub bbox: MercBox,
    id: u64,
    shape: Shape,
    attributes: Vec<(String, AttributeValue)>,
}

/// Polygons smaller than this many tile units (one screen pixel) at a zoom are left out of it.
const MIN_POLYGON_UNITS: f64 = 8.0;

impl OverlayFeature {
    /// Whether the feature is written at `zoom`.
    pub(super) fn visible_at(&self, zoom: u8) -> bool {
        zoom >= self.min_zoom
            && (!matches!(self.shape, Shape::Polygon { .. })
                || self.bbox.span_units(zoom) >= MIN_POLYGON_UNITS)
    }

    /// The part of the feature inside tile `(zoom, x, y)`, if any.
    pub(super) fn encode_for_tile(&self, tile: (u8, u32, u32)) -> Option<EncodedFeature> {
        let geometry = match &self.shape {
            Shape::Line(points) => {
                let parts = clip_line_to_tile(points, tile);
                (!parts.is_empty()).then_some(FeatureGeometry::Lines(parts))
            }
            Shape::Polygon {
                exterior,
                interiors,
            } => {
                let polys = clip_polygon_to_tile(exterior, interiors, tile);
                (!polys.is_empty()).then_some(FeatureGeometry::Polygons(polys))
            }
            Shape::Point(pt) => point_in_tile(*pt, tile).map(|p| FeatureGeometry::Points(vec![p])),
        }?;
        Some(EncodedFeature {
            id: self.id,
            attributes: self.attributes.clone(),
            geometry,
        })
    }
}

/// Lowest zoom a road class is written at, so low zooms carry only the major network.
const fn road_min_zoom(class: RoadClass) -> u8 {
    match class {
        RoadClass::Motorway => 0,
        RoadClass::Arterial => 11,
        RoadClass::Rail => 12,
        RoadClass::Local => 13,
        RoadClass::Service | RoadClass::Pedestrian => 14,
    }
}

const TUNNEL_MIN_ZOOM: u8 = 12;
const PORTAL_MIN_ZOOM: u8 = 13;
// The host pins vector data to its resident DEM level. Keep both
// instance layers in the same street tile to avoid a second fetch.
const TREE_MIN_ZOOM: u8 = STREET_MIN_ZOOM;
pub(crate) const STREET_MIN_ZOOM: u8 = 13;

/// Snake-case tag of a unit enum variant, as its serde form spells it.
pub(crate) fn tag<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => s,
        _ => String::new(),
    }
}

fn s(key: &str, value: String) -> (String, AttributeValue) {
    (key.to_string(), AttributeValue::String(value))
}

fn n(key: &str, value: f32) -> (String, AttributeValue) {
    (key.to_string(), AttributeValue::Double(f64::from(value)))
}

fn i(key: &str, value: i64) -> (String, AttributeValue) {
    (key.to_string(), AttributeValue::Int(value))
}

fn b(key: &str, value: bool) -> (String, AttributeValue) {
    (key.to_string(), AttributeValue::Bool(value))
}

/// Rounds to one decimal so tile value dictionaries stay small.
fn tenth(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

struct Builder {
    max_zoom: u8,
    out: Vec<OverlayFeature>,
}

impl Builder {
    fn push(
        &mut self,
        layer: OverlayLayer,
        min_zoom: u8,
        shape: Shape,
        attributes: Vec<(String, AttributeValue)>,
    ) {
        let bbox = match &shape {
            Shape::Line(points) if points.len() >= 2 => MercBox::of(points),
            Shape::Polygon { exterior, .. } if exterior.len() >= 3 => MercBox::of(exterior),
            Shape::Point(pt) => MercBox::of(&[*pt]),
            _ => None,
        };
        let Some(bbox) = bbox else { return };
        self.out.push(OverlayFeature {
            layer,
            min_zoom: min_zoom.min(self.max_zoom),
            bbox,
            id: (self.out.len() as u64).wrapping_add(1),
            shape,
            attributes,
        });
    }

    fn line(
        &mut self,
        layer: OverlayLayer,
        min_zoom: u8,
        points: &[LonLat],
        attributes: Vec<(String, AttributeValue)>,
    ) {
        self.push(
            layer,
            min_zoom,
            Shape::Line(project_ring(points)),
            attributes,
        );
    }
}

fn road_attributes(road: &RoadSegment) -> Vec<(String, AttributeValue)> {
    let paint = road.paint();
    let mut attrs = vec![
        s("class", tag(&road.class)),
        n("width_m", tenth(road.width_m)),
        i("lanes", i64::from(paint.lanes)),
        i("lanes_backward", i64::from(paint.backward)),
        b("lanes_tagged", road.lanes.is_tagged()),
        b("oneway", road.is_oneway),
        i("level", i64::from(road.level)),
        b("bridge", road.is_bridge),
        b("on_structure", road.on_structure),
    ];
    if let Some(way) = road.osm_way_id {
        attrs.push(i("osm_way_id", way));
    }
    attrs
}

fn bridge_attributes(bridge: &BridgeSpec) -> Vec<(String, AttributeValue)> {
    let mut attrs = vec![s("id", bridge.id.clone())];
    if !bridge.name.is_empty() {
        attrs.push(s("name", bridge.name.clone()));
    }
    attrs.extend([
        s("style", tag(&bridge.style)),
        s("material", tag(&bridge.material)),
        n("width_m", tenth(bridge.deck_width_m)),
        n("clearance_m", tenth(bridge.deck_clearance_m)),
        n("tower_height_m", tenth(bridge.tower_height_m)),
        i("deck_levels", i64::from(bridge.deck_levels)),
        i("level", i64::from(bridge.deck_layer)),
    ]);
    attrs
}

fn tunnel_attributes(tunnel: &TunnelWay) -> Vec<(String, AttributeValue)> {
    let mut attrs = Vec::with_capacity(5);
    if let Some(name) = tunnel.name.as_ref().filter(|name| !name.is_empty()) {
        attrs.push(s("name", name.clone()));
    }
    attrs.push(s("class", tag(&tunnel.class)));
    attrs.push(n("width_m", tenth(tunnel.width_m)));
    if let Some(lanes) = tunnel.lanes {
        attrs.push(i("lanes", i64::from(lanes)));
    }
    attrs.push(i("level", i64::from(tunnel.level)));
    attrs
}

fn portal_attributes(portal: &TunnelPortalSpec) -> Vec<(String, AttributeValue)> {
    vec![
        s("id", portal.id.clone()),
        s("name", portal.name.clone()),
        s("style", tag(&portal.style)),
        n("heading_deg", tenth(portal.heading_deg)),
        n("width_m", tenth(portal.width_m)),
        n("height_m", tenth(portal.height_m)),
        i("bore_count", i64::from(portal.bore_count)),
        n("approach_len_m", tenth(portal.approach_len_m)),
    ]
}

/// Projects every overlay feature; `max_zoom` caps the per-class minimum zooms so a shallow
/// archive still carries every feature at its deepest level.
pub(super) fn project_overlays(
    overlays: &VectorOverlays<'_>,
    lights: &[(LonLat, RoadClass)],
    max_zoom: u8,
) -> Vec<OverlayFeature> {
    let mut builder = Builder {
        max_zoom,
        out: Vec::new(),
    };
    for water in overlays.waters {
        let shape = Shape::Polygon {
            exterior: project_ring(&water.polygon.exterior),
            interiors: water
                .polygon
                .interiors
                .iter()
                .map(|hole| project_ring(hole))
                .collect(),
        };
        let attrs = vec![
            s("class", tag(&water.class)),
            b("salt", water.is_salt),
            n("elev_m", tenth(water.elev_m)),
        ];
        builder.push(OverlayLayer::Water, 0, shape, attrs);
    }
    for road in overlays.roads {
        let min_zoom = road_min_zoom(road.class);
        builder.line(
            OverlayLayer::Roads,
            min_zoom,
            &road.points,
            road_attributes(road),
        );
    }
    for bridge in overlays.bridges {
        let attrs = bridge_attributes(bridge);
        builder.line(OverlayLayer::Bridges, 0, &bridge.centerline, attrs);
    }
    for tunnel in overlays.tunnels {
        let attrs = tunnel_attributes(tunnel);
        builder.line(
            OverlayLayer::Tunnels,
            TUNNEL_MIN_ZOOM,
            &tunnel.points,
            attrs,
        );
    }
    for portal in overlays.portals {
        let shape = Shape::Point(mercator(portal.portal_coord));
        let attrs = portal_attributes(portal);
        builder.push(OverlayLayer::TunnelPortals, PORTAL_MIN_ZOOM, shape, attrs);
    }
    for &[lon, lat, elev_m, radius_m, _] in overlays.trees {
        let shape = Shape::Point(mercator(LonLat { lon, lat }));
        let attrs = vec![
            n("radius_m", tenth(radius_m as f32)),
            n("elev_m", tenth(elev_m as f32)),
        ];
        builder.push(OverlayLayer::Trees, TREE_MIN_ZOOM, shape, attrs);
    }
    for &(point, class) in lights {
        builder.push(
            OverlayLayer::StreetLights,
            STREET_MIN_ZOOM,
            Shape::Point(mercator(point)),
            vec![s("class", tag(&class))],
        );
    }
    builder.out
}
