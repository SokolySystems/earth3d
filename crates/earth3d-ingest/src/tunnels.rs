//! Data-driven 3D tunnel portals: OSM-verified urban/river portals + reusable OSM GeoJSON parser.

use earth3d_core::{GeoBbox, LonLat, SourceProvenance, TunnelPortalSpec, TunnelStyle};

use crate::raster::TerrariumDemSampler;

/// Fetches 3D tunnel portals intersecting `bbox`, sampling DEM ground elevations when available.
#[must_use]
pub fn fetch_tunnels_in_bbox(
    bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
) -> (Vec<TunnelPortalSpec>, SourceProvenance) {
    let mut tunnels: Vec<TunnelPortalSpec> = curated_tunnel_portals()
        .into_iter()
        .filter(|t| bbox.contains_point(t.portal_coord.lon, t.portal_coord.lat))
        .map(|mut t| {
            if let Some(d) = dem
                && let Some(h) = d.sample_elevation_m(t.portal_coord.lon, t.portal_coord.lat)
            {
                t.ground_elev_m = h.max(1.2);
            }
            t
        })
        .collect();

    let count = tunnels.len();
    tunnels.shrink_to_fit();
    let prov = SourceProvenance {
        source: "osm-tunnel-portals".to_string(),
        license: "ODbL-1.0".to_string(),
        reference: "https://www.openstreetmap.org/copyright".to_string(),
        feature_count: count,
    };
    (tunnels, prov)
}

/// Parses OSM GeoJSON `FeatureCollection` tunnel ways (`tunnel=yes`) into [`TunnelPortalSpec`]s.
#[must_use]
pub fn parse_osm_tunnel_geojson(raw_json: &str, bbox: GeoBbox) -> Vec<TunnelPortalSpec> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_json) else {
        return Vec::new();
    };
    let Some(features) = val.get("features").and_then(|f| f.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (idx, feat) in features.iter().enumerate() {
        let Some(coords) = feat
            .get("geometry")
            .and_then(|g| g.get("coordinates"))
            .and_then(|c| c.as_array())
        else {
            continue;
        };
        if coords.len() < 2 {
            continue;
        }
        let (Some(lon0), Some(lat0), Some(lon1), Some(lat1)) = (
            coords.first().and_then(|p| p.get(0)?.as_f64()),
            coords.first().and_then(|p| p.get(1)?.as_f64()),
            coords.get(1).and_then(|p| p.get(0)?.as_f64()),
            coords.get(1).and_then(|p| p.get(1)?.as_f64()),
        ) else {
            continue;
        };
        if !bbox.contains_point(lon0, lat0) {
            continue;
        }
        let name = feat
            .get("properties")
            .and_then(|p| p.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("Tunnel Portal")
            .to_string();
        let heading = azimuth_deg(lon0, lat0, lon1, lat1);
        out.push(TunnelPortalSpec {
            id: format!("osm-tunnel-{idx}"),
            name,
            style: TunnelStyle::UrbanUnderpass,
            portal_coord: LonLat {
                lon: lon0,
                lat: lat0,
            },
            heading_deg: heading,
            width_m: 16.0,
            height_m: 7.5,
            bore_count: 1,
            approach_len_m: 55.0,
            ground_elev_m: 4.0,
            vent_tower_coord: None,
            vent_tower_height_m: 0.0,
        });
    }
    out
}

fn azimuth_deg(lon0: f64, lat0: f64, lon1: f64, lat1: f64) -> f32 {
    let mid_lat = (lat0 + lat1) * 0.5;
    let dx = (lon1 - lon0) * 111_320.0 * mid_lat.to_radians().cos().abs().max(0.1);
    let dy = (lat1 - lat0) * 110_574.0;
    dx.atan2(dy).to_degrees() as f32
}

#[allow(clippy::too_many_arguments)]
fn make_portal(
    id: &str,
    name: &str,
    style: TunnelStyle,
    coord: (f64, f64),
    heading_deg: f32,
    width_m: f32,
    height_m: f32,
    bore_count: u8,
    approach_len_m: f32,
    ground_elev_m: f32,
    vent: Option<((f64, f64), f32)>,
) -> TunnelPortalSpec {
    TunnelPortalSpec {
        id: id.to_string(),
        name: name.to_string(),
        style,
        portal_coord: LonLat {
            lon: coord.0,
            lat: coord.1,
        },
        heading_deg,
        width_m,
        height_m,
        bore_count,
        approach_len_m,
        ground_elev_m,
        vent_tower_coord: vent.map(|((lon, lat), _)| LonLat { lon, lat }),
        vent_tower_height_m: vent.map_or(0.0, |(_, h)| h),
    }
}

fn curated_tunnel_portals() -> Vec<TunnelPortalSpec> {
    let mut out = river_crossing_tunnels();
    out.extend(urban_underpass_tunnels());
    out
}

fn river_crossing_tunnels() -> Vec<TunnelPortalSpec> {
    vec![
        make_portal(
            "nyc-carey-manhattan",
            "Hugh L. Carey Tunnel (Manhattan)",
            TunnelStyle::RiverTunnelPortal,
            (-74.01516, 40.70527),
            162.0,
            26.0,
            9.5,
            2,
            95.0,
            3.2,
            Some(((-74.01280, 40.69290), 38.0)),
        ),
        make_portal(
            "nyc-carey-brooklyn",
            "Hugh L. Carey Tunnel (Brooklyn)",
            TunnelStyle::RiverTunnelPortal,
            (-74.00564, 40.68183),
            342.0,
            26.0,
            9.5,
            2,
            90.0,
            5.0,
            None,
        ),
        make_portal(
            "nyc-holland-manhattan",
            "Holland Tunnel (Manhattan)",
            TunnelStyle::RiverTunnelPortal,
            (-74.01020, 40.72590),
            278.0,
            24.0,
            9.0,
            2,
            85.0,
            4.5,
            Some(((-74.01590, 40.72670), 34.0)),
        ),
        make_portal(
            "nyc-lincoln-manhattan",
            "Lincoln Tunnel (Manhattan)",
            TunnelStyle::RiverTunnelPortal,
            (-73.99970, 40.75820),
            292.0,
            32.0,
            9.5,
            2,
            95.0,
            6.5,
            Some(((-74.00290, 40.75950), 36.0)),
        ),
        make_portal(
            "nyc-queens-midtown-manhattan",
            "Queens-Midtown Tunnel (Manhattan)",
            TunnelStyle::RiverTunnelPortal,
            (-73.97180, 40.74530),
            110.0,
            26.0,
            9.2,
            2,
            85.0,
            4.5,
            Some(((-73.97010, 40.74450), 34.0)),
        ),
    ]
}

fn urban_underpass_tunnels() -> Vec<TunnelPortalSpec> {
    vec![
        make_portal(
            "nyc-battery-underpass-w",
            "Battery Park Underpass (West)",
            TunnelStyle::UrbanUnderpass,
            (-74.01663, 40.70508),
            135.0,
            18.0,
            7.2,
            2,
            65.0,
            2.6,
            None,
        ),
        make_portal(
            "nyc-battery-underpass-e",
            "Battery Park Underpass (East)",
            TunnelStyle::UrbanUnderpass,
            (-74.01195, 40.70147),
            315.0,
            18.0,
            7.2,
            2,
            65.0,
            2.6,
            None,
        ),
        make_portal(
            "nyc-park-ave-tunnel",
            "Park Avenue Tunnel (33rd St)",
            TunnelStyle::UrbanUnderpass,
            (-73.98060, 40.74660),
            29.0,
            14.0,
            6.8,
            1,
            55.0,
            12.0,
            None,
        ),
    ]
}
