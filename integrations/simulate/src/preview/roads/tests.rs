use super::*;
use maplibre::style::{
    filter::{FeatureContext, Filter, GeometryType, properties_from_json},
    layer::{LayerPaint, StyleLayer},
};

fn rendered(road: &Value) -> Vec<String> {
    let properties = properties_from_json(Some(road));
    let feature = FeatureContext {
        properties: &properties,
        geometry_type: GeometryType::LineString,
        id: None,
        zoom: 13.,
    };
    layers(scale((40., 41.), 1).unwrap())
        .into_iter()
        .filter(|layer| Filter::parse(&layer["filter"]).unwrap().evaluate(&feature))
        .map(|layer| layer["id"].as_str().unwrap().to_owned())
        .collect()
}

fn street() -> Value {
    json!({"class":"arterial","width_m":8,"level":0,"bridge":false,"on_structure":false,
          "lanes_tagged":true,"lanes":2,"oneway":true})
}

#[test]
fn only_carriageways_at_grade_receive_paint() {
    let road = street();
    assert_eq!(
        rendered(&road),
        ["earth3d-asphalt-6", "earth3d-lane-divider"]
    );
    for (field, value) in [
        ("bridge", json!(true)),
        ("on_structure", json!(true)),
        ("level", json!(1)),
        ("level", json!(-1)),
        ("bridge", Value::Null),
        ("class", json!("rail")),
        ("class", json!("pedestrian")),
        ("width_m", json!(2)),
        ("width_m", json!(33)),
    ] {
        let mut candidate = road.clone();
        candidate[field] = value;
        assert!(rendered(&candidate).is_empty(), "{candidate}");
    }
    for (field, value) in [
        ("lanes_tagged", json!(false)),
        ("oneway", json!(false)),
        ("lanes", json!(3)),
    ] {
        let mut candidate = road.clone();
        candidate[field] = value;
        assert_eq!(rendered(&candidate), ["earth3d-asphalt-6"]);
    }
}

#[test]
fn adjacent_widths_do_not_overlap_and_camera_scale_tracks_zoom() {
    let scale = scale((40., 41.), 1).unwrap();
    for (i, (width, band)) in [(8., 6), (8.1, 10), (13.1, 15), (19.1, 22)]
        .into_iter()
        .enumerate()
    {
        let mut road = street();
        road["width_m"] = json!(width);
        road["oneway"] = json!(false);
        assert_eq!(rendered(&road), [format!("earth3d-asphalt-{band}")]);
        let layer: StyleLayer = serde_json::from_value(layers(scale)[i].clone()).unwrap();
        assert!(matches!(layer.paint, Some(LayerPaint::Line(_))));
        if let Some(LayerPaint::Line(paint)) = layer.paint {
            let prop = paint.line_width.unwrap();
            for zoom in [13., 16.5, 18.] {
                let px = f64::from(prop.evaluate_at_zoom(zoom).unwrap());
                let metres = px / (scale * 2_f64.powf(zoom));
                assert!((metres - 0.8 * f64::from(band)).abs() < 0.001);
            }
        }
    }
}

#[test]
fn excessive_scale_drift_and_dense_routes_retain_imagery() {
    assert!(scale((40., 43.), 65536).is_some());
    assert!(scale((40., 43.), 65537).is_none());
    assert!(scale((40., 43.), 0).is_none());
    assert!(scale((-50., 50.), 1).is_none());
    assert!(scale((80., 84.), 1).is_none());
    assert!(scale((f64::NAN, 1.), 1).is_none());
}
