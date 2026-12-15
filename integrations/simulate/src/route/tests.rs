use super::*;
use sim_maplibre::{FixId, RouteFix};

#[test]
fn map_origin_is_latitude_first_and_height_belongs_to_the_fix() {
    let plan = FlightPlan {
        origin: Some([40.75, -73.99]),
        fixes: vec![RouteFix {
            id: FixId(17),
            ident: "private".into(),
            lat_deg: 40.78,
            lon_deg: -73.87,
            altitude_m: Some(850.),
        }],
    };
    let points = waypoints(&plan);
    assert_eq!(points.len(), 2);
    assert_eq!(points[0].lon_deg, -73.99);
    assert_eq!(points[0].lat_deg, 40.75);
    assert_eq!(points[0].altitude_m, None);
    assert_eq!(points[1].altitude_m, Some(850.));
    assert_eq!(points[1].lon_deg, -73.87);
}
