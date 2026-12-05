//! Data-driven tunnel portals: every vehicular tunnel chain in OSM or Overture segments gets a
//! portal at each end, oriented by the road azimuth and sized from its class and lanes.
//!
//! No tunnel is named in code; portals exist only where ingested tunnel-flagged roads end.

use earth3d_core::{GeoBbox, LonLat, RoadSegment, SourceProvenance, TunnelPortalSpec};

use crate::http_cache::HttpCache;
use crate::osm_infra::{fetch_osm_infra, short};
use crate::overture::DEFAULT_OVERTURE_STAC_URL;
use crate::overture_roads::{PortionKind, RoadIngestOptions, fetch_overture_segments};
use crate::raster::TerrariumDemSampler;

mod approach;
mod chains;
mod ground;
mod sources;

#[cfg(test)]
mod tests;

pub use approach::trim_approaches;
pub use chains::TunnelWay;
pub use sources::{tunnel_ways_from_osm, tunnel_ways_from_overture};

/// Derives portals from tunnel `ways`, keeping those inside `bbox` and sampling `dem` for grade.
#[must_use]
pub fn portals_from_ways(
    ways: &[TunnelWay],
    bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
) -> Vec<TunnelPortalSpec> {
    let mut portals = chains::portals(ways, bbox);
    if let Some(dem) = dem {
        for p in &mut portals {
            let sample = |c: LonLat| dem.sample_elevation_m(c.lon, c.lat);
            if let Some(h) = ground::robust_ground_m(&sample, p.portal_coord) {
                p.ground_elev_m = h.max(1.2);
            }
        }
    }
    portals
}

/// Fetches tunnel portals intersecting `bbox` from OSM and Overture segments.
///
/// A failed source is named in the provenance `source` instead of silently yielding no portals.
#[must_use]
pub fn fetch_tunnels_in_bbox(
    cache: &HttpCache,
    bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
) -> (Vec<TunnelPortalSpec>, SourceProvenance) {
    let mut ways = Vec::new();
    let mut ground_roads: Vec<RoadSegment> = Vec::new();
    let mut source = String::new();
    match fetch_osm_infra(cache, bbox) {
        Ok(osm) => {
            ways.extend(tunnel_ways_from_osm(&osm));
            source.push_str("osm-overpass");
        }
        Err(err) => source.push_str(&format!("osm-overpass(FAILED: {})", short(&err))),
    }
    match fetch_overture_segments(
        cache,
        DEFAULT_OVERTURE_STAC_URL,
        bbox,
        None,
        RoadIngestOptions::default(),
    ) {
        Ok((segments, _)) => {
            let tunnels = segments
                .flagged
                .iter()
                .filter(|f| f.kind == PortionKind::Tunnel);
            ways.extend(tunnel_ways_from_overture(tunnels));
            ground_roads = segments.roads;
            source.push_str("+overture-segments");
        }
        Err(err) => source.push_str(&format!("+overture-segments(FAILED: {})", short(&err))),
    }
    let mut portals = portals_from_ways(&ways, bbox, dem);
    trim_approaches(&mut portals, &ground_roads);
    if let Some(dem) = dem {
        for p in &mut portals {
            let sample = |c: LonLat| dem.sample_elevation_m(c.lon, c.lat);
            p.ground_rise_m = ground::cutting_rise_m(
                &sample,
                p.portal_coord,
                p.heading_deg,
                p.width_m,
                p.approach_len_m,
            );
        }
    }
    let prov = SourceProvenance {
        source,
        license: "ODbL-1.0".to_string(),
        reference: "https://www.openstreetmap.org/copyright".to_string(),
        feature_count: portals.len(),
    };
    (portals, prov)
}
