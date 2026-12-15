//! Project the host EFB plan into a private offline scenery request.

use earth3d_publish::{
    PublishError,
    library::{
        Library,
        route::{Options, Report, Source, Waypoint},
    },
};
use sim_maplibre::FlightPlan;

/// Resolve the Simulate EFB plan for the same app subscription as [`crate::Region`].
/// Run on a blocking worker. The host controls whether downloads are permitted.
/// Fix names, aircraft state and sequencing do not enter the library.
///
/// # Errors
///
/// Returns a publisher error for invalid plans, insufficient disk quota,
/// unavailable signed resources or a failed transfer.
pub fn flight_resources_blocking(
    library: &Library,
    plan: &FlightPlan,
    options: Options,
    source: Source<'_>,
) -> Result<Report, PublishError> {
    library.route_blocking(crate::resources::APP, &waypoints(plan), options, source)
}

pub(crate) fn waypoints(plan: &FlightPlan) -> Vec<Waypoint> {
    let origin = plan.origin.map(|[lat_deg, lon_deg]| Waypoint {
        lat_deg,
        lon_deg,
        altitude_m: None,
    });
    origin
        .into_iter()
        .chain(plan.fixes.iter().map(|fix| Waypoint {
            lat_deg: fix.lat_deg,
            lon_deg: fix.lon_deg,
            altitude_m: fix.altitude_m,
        }))
        .collect()
}

#[cfg(test)]
mod tests;
