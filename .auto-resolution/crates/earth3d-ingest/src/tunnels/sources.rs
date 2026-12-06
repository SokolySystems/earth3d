//! Adapters from OSM ways and Overture flagged portions to source-neutral [`TunnelWay`]s.

use std::collections::HashSet;

use earth3d_core::RoadClass;

use super::chains::{Carriage, TunnelWay};
use crate::osm_infra::OsmWay;
use crate::osm_lanes::WayLanes;
use crate::overture_roads::FlaggedPortion;

/// Vehicular tunnel ways: `highway=*` with `tunnel=yes`, excluding walkways, steps, and service lanes.
#[must_use]
pub fn tunnel_ways_from_osm(ways: &[OsmWay]) -> Vec<TunnelWay> {
    ways.iter()
        .filter(|w| w.tag("tunnel") == Some("yes"))
        .filter_map(|w| {
            let carriage = match w.tag("highway")? {
                "motorway" | "trunk" | "motorway_link" | "trunk_link" => Carriage::Motorway,
                "primary" | "secondary" | "primary_link" | "secondary_link" => Carriage::Arterial,
                "tertiary" | "residential" | "unclassified" | "tertiary_link" | "living_street" => {
                    Carriage::Local
                }
                _ => return None,
            };
            let tags = WayLanes::from_tags(|k| w.tag(k));
            Some(TunnelWay {
                points: w.geom.clone(),
                carriage,
                lanes: tags.tagged_total().map(f32::from),
                width_m: tags.width_m,
                oneway: tags.oneway == Some(true),
            })
        })
        .collect()
}

/// Vehicular tunnel portions of Overture segments (rail and pedestrian classes are dropped).
///
/// Portions deriving from a way in `known_osm_ways` are skipped: the same tube arriving from
/// both sources would share every vertex with itself and so read as having no free end.
pub fn tunnel_ways_from_overture<'a>(
    portions: impl Iterator<Item = &'a FlaggedPortion>,
    known_osm_ways: &HashSet<i64>,
) -> Vec<TunnelWay> {
    portions
        .filter(|p| !p.osm_way_ids.iter().any(|id| known_osm_ways.contains(id)))
        .filter_map(|p| {
            let carriage = match p.class {
                RoadClass::Motorway => Carriage::Motorway,
                RoadClass::Arterial => Carriage::Arterial,
                RoadClass::Local => Carriage::Local,
                RoadClass::Service | RoadClass::Pedestrian | RoadClass::Rail => return None,
            };
            Some(TunnelWay {
                points: p.points.clone(),
                carriage,
                lanes: p.lanes.map(f32::from),
                width_m: p.lanes.is_none().then_some(p.width_m),
                oneway: false,
            })
        })
        .collect()
}
