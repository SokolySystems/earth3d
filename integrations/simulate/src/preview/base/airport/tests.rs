use super::*;

fn count(text: &str, id: &str) -> usize {
    let value: Value = serde_json::from_str(text).unwrap();
    value["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| kind(f) == Some(id))
        .count()
}

#[test]
fn airport_bounds_preserve_whole_runways_before_extra_detail() {
    let (_, field) = sim_scenery::builtin_airport_database()
        .by_code("KEWR")
        .unwrap();
    let full = surface_blocking(field, 512 << 10).unwrap().unwrap();
    let small = surface_blocking(field, 32 << 10).unwrap().unwrap();
    assert!(full.len() > small.len());
    assert!(count(&full, "taxiway_pavement") > 0);
    assert!(count(&full, "paint") > 0);
    assert_eq!(count(&small, "taxiway_pavement"), 0);
    assert_eq!(count(&small, "paint"), 0);
    for id in ["runway_pavement", "runway_centerline", "threshold_bar"] {
        assert!(count(&full, id) > 0);
        assert_eq!(count(&full, id), count(&small, id));
    }
    let bytes = small.len() as u64;
    assert!(surface_blocking(field, bytes - 1).unwrap().is_none());
    assert_eq!(surface_blocking(field, bytes).unwrap().unwrap(), small);
    assert!(surface_blocking(field, 0).unwrap().is_none());
}

#[test]
fn airport_without_a_local_diagram_uses_flightbag_geometry() {
    let db = sim_scenery::decode_builtin_airport_database().unwrap();
    let (_, field) = db.by_code("KJFK").unwrap();
    assert!(field.osm_aerodrome().is_none());
    let data = surface_blocking(field, 128 << 10).unwrap().unwrap();
    assert!(count(&data, "runway_pavement") > 0);
    assert!(count(&data, "paint") > 0);
    assert_eq!(count(&data, "taxiway_pavement"), 0);
    let mut style = offline_style(&SceneryEndpoints::catalog(6, 6)).unwrap();
    add_surface(&mut style, &data).unwrap();
    assert!(
        style
            .layers
            .iter()
            .any(|layer| layer.id == "airport-runway_pavement")
    );
}
