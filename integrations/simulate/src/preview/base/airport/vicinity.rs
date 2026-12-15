//! Match signed regional footprints locally using the same geometry as a flight.
use super::*;
use earth3d_publish::library::route::Waypoint;

pub(super) fn installed_blocking(
    field: &AirportRecord,
    library: Option<&Library>,
) -> Result<Vec<OpenMap>, PreviewError> {
    let Some(library) = library else {
        return Ok(Vec::new());
    };
    let point = |lon_deg, lat_deg| Waypoint {
        lon_deg,
        lat_deg,
        altitude_m: None,
    };
    let mut points = vec![point(field.lon_deg, field.lat_deg)];
    for end in field.runways.iter().flat_map(|r| &r.ends) {
        points.push(point(end.lon_deg, end.lat_deg));
    }
    if points
        .iter()
        .all(|p| p.lon_deg == field.lon_deg && p.lat_deg == field.lat_deg)
    {
        return Ok(Vec::new());
    }
    let options = Options {
        corridor_m: 3000.,
        departure_m: 3000.,
        arrival_m: 3000.,
        ..Options::default()
    };
    let (_, maps) = library.open_route_blocking(crate::resources::APP, &points, options)?;
    Ok(maps)
}
