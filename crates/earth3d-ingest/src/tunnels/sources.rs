//! Adapters from OSM ways and Overture flagged portions to source-neutral [`TunnelWay`]s.

use earth3d_core::RoadClass;

use super::chains::{Carriage, TunnelWay};
use crate::osm_infra::OsmWay;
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
            let lanes = w.tag("lanes").and_then(|l| l.parse::<f32>().ok());
            let width_m = w.tag("width").and_then(|v| v.parse::<f32>().ok());
            Some(TunnelWay {
                points: w.geom.clone(),
                carriage,
                lanes,
                width_m,
            })
        })
        .collect()
}

/// Vehicular tunnel portions of Overture segments (rail and pedestrian classes are dropped).
pub fn tunnel_ways_from_overture<'a>(
    portions: impl Iterator<Item = &'a FlaggedPortion>,
) -> Vec<TunnelWay> {
    portions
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
                lanes: None,
                width_m: Some(p.width_m),
            })
        })
        .collect()
}
