//! Data-driven tunnel portals: every vehicular tunnel chain in OSM or Overture segments gets a
//! portal at each end, oriented by the road azimuth and sized from its class and lanes.
//!
//! No tunnel is named in code; portals exist only where ingested tunnel-flagged roads end.

use std::collections::HashSet;

use earth3d_core::{GeoBbox, LonLat, RoadSegment, SourceProvenance, TunnelPortalSpec};

use crate::http_cache::HttpCache;
use crate::osm_infra::{fetch_osm_infra, short};
use crate::osm_lanes::fetch_osm_lane_tags;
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
    let mut osm_ids: HashSet<i64> = HashSet::new();
    match fetch_osm_infra(cache, bbox) {
        Ok(osm) => {
            osm_ids.extend(
                osm.iter()
                    .filter(|w| w.tag("tunnel") == Some("yes"))
                    .map(|w| w.id),
            );
            ways.extend(tunnel_ways_from_osm(&osm));
            source.push_str("osm-overpass");
        }
        Err(err) => source.push_str(&format!("osm-overpass(FAILED: {})", short(&err))),
    }
    // Ground ribbons decide where an approach must stop, so they need their tagged widths.
    let lane_tags = fetch_osm_lane_tags(cache, bbox).ok();
    let opts = RoadIngestOptions {
        skip_bridges: false,
        lane_tags: lane_tags.as_ref(),
    };
    match fetch_overture_segments(cache, DEFAULT_OVERTURE_STAC_URL, bbox, None, opts) {
        Ok((segments, _)) => {
            let tunnels = segments
                .flagged
                .iter()
                .filter(|f| f.kind == PortionKind::Tunnel);
            ways.extend(tunnel_ways_from_overture(tunnels, &osm_ids));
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
                approach_outer_end(p),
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

/// Where the approach cutting of `p` meets the street.
fn approach_outer_end(p: &TunnelPortalSpec) -> LonLat {
    p.approach_path.last().copied().unwrap_or_else(|| {
        let (s, c) = f64::from(p.heading_deg).to_radians().sin_cos();
        let len = f64::from(p.approach_len_m);
        crate::local_frame::LocalFrame::new(p.portal_coord).to_lonlat(-s * len, -c * len)
    })
}
