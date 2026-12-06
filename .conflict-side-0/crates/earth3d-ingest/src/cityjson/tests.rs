use std::path::PathBuf;

use super::*;

fn write_temp(name: &str, body: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("earth3d_cityjson_{name}"));
    std::fs::write(&path, body).expect("write temp file");
    path
}

fn read_and_clean(name: &str, body: &str) -> Result<Vec<BuildingRecord>, IngestError> {
    let path = write_temp(name, body);
    let result = read_cityjson_file(&path);
    std::fs::remove_file(&path).ok();
    result
}

const BOX_SEMANTICS: &str = r#""semantics": { "surfaces": [{ "type": "GroundSurface" }, { "type": "RoofSurface" }, { "type": "WallSurface" }], "values": [[0, 1, 2, 2, 2, 2]] }"#;

const BOX_FACES: &str =
    "[[[0,3,2,1]], [[4,5,6,7]], [[0,1,5,4]], [[1,2,6,5]], [[2,3,7,6]], [[3,0,4,7]]]";

#[test]
fn parses_cityjson_sample() {
    let sample = r#"{
      "type": "CityJSON", "version": "1.1",
      "transform": { "scale": [1.0, 1.0, 1.0], "translate": [0.0, 0.0, 0.0] },
      "vertices": [
        [-73.985, 40.748, 10.0], [-73.984, 40.748, 10.0],
        [-73.984, 40.749, 10.0], [-73.985, 40.749, 10.0],
        [-73.985, 40.748, 30.0], [-73.984, 40.748, 30.0],
        [-73.984, 40.749, 30.0], [-73.985, 40.749, 30.0]
      ],
      "CityObjects": {
        "bldg_1": {
          "type": "Building",
          "attributes": { "measuredHeight": 30.0 },
          "geometry": [{
            "type": "Solid", "lod": "2.2",
            "boundaries": [[ [[0, 1, 2, 3]], [[4, 5, 6, 7]], [[0, 1, 5, 4]] ]],
            "semantics": {
              "surfaces": [
                { "type": "GroundSurface" }, { "type": "RoofSurface" }, { "type": "WallSurface" }
              ],
              "values": [[0, 1, 2]]
            }
          }]
        }
      }
    }"#;
    let recs = read_and_clean("degrees.json", sample).expect("parse cityjson");
    assert_eq!(recs.len(), 1);
    assert!(recs[0].explicit_lod2.is_some());
    assert!((recs[0].height_m - 20.0).abs() < 0.1);
}

fn rd_document(reference_system: &str) -> String {
    format!(
        r#"{{
  "type": "CityJSON", "version": "2.0",
  "metadata": {{ "referenceSystem": "{reference_system}" }},
  "transform": {{ "scale": [0.001, 0.001, 0.001], "translate": [155000.0, 463000.0, 0.0] }},
  "vertices": [
    [0,0,950], [10000,0,950], [10000,10000,950], [0,10000,950],
    [0,0,24234], [10000,0,24234], [10000,10000,24234], [0,10000,24234]
  ],
  "CityObjects": {{
    "NL.IMBAG.Pand.1": {{
      "type": "Building",
      "attributes": {{ "b3_h_maaiveld": 0.95, "b3_h_dak_max": 24.234, "b3_bouwlagen": 5 }},
      "children": ["NL.IMBAG.Pand.1-0"],
      "geometry": [{{ "type": "MultiSurface", "lod": "0", "boundaries": [[[0,1,2,3]]] }}]
    }},
    "NL.IMBAG.Pand.1-0": {{
      "type": "BuildingPart",
      "parents": ["NL.IMBAG.Pand.1"],
      "geometry": [{{
        "type": "Solid", "lod": "2.2",
        "boundaries": [{BOX_FACES}],
        {BOX_SEMANTICS}
      }}]
    }}
  }}
}}"#
    )
}

#[test]
fn rd_new_reference_system_7415_yields_dutch_lon_lat_and_nap_metres() {
    let doc = rd_document("https://www.opengis.net/def/crs/EPSG/0/7415");
    let recs = read_and_clean("rd.json", &doc).expect("parse 3DBAG-style document");
    assert_eq!(
        recs.len(),
        1,
        "LoD0 parent outline must not become a building"
    );
    let rec = &recs[0];
    assert_eq!(rec.id, "NL.IMBAG.Pand.1-0");
    assert_eq!(rec.parent_id.as_deref(), Some("NL.IMBAG.Pand.1"));
    assert!(rec.is_part);
    let center = rec.footprint.centroid().expect("centroid");
    assert!((center.lon - 5.3872).abs() < 1e-3, "lon {}", center.lon);
    assert!((center.lat - 52.1552).abs() < 1e-3, "lat {}", center.lat);
    assert!(
        (rec.height_m - 23.284).abs() < 1e-3,
        "height {}",
        rec.height_m
    );
    assert!((rec.ground_elev_m - 0.95).abs() < 1e-3);
    assert_eq!(rec.num_floors, Some(5));
    let lod2 = rec.explicit_lod2.as_ref().expect("mesh");
    assert!(lod2.vertices.iter().all(|v| v[1] > 52.0 && v[1] < 52.3));
}

#[test]
fn sequence_header_supplies_crs_to_features() {
    let header = r#"{"type":"CityJSON","version":"2.0","metadata":{"referenceSystem":"urn:ogc:def:crs:EPSG::25832"},"transform":{"scale":[0.001,0.001,0.001],"translate":[565804.0,5933966.0,0.0]},"CityObjects":{},"vertices":[]}"#;
    let feature = format!(
        r#"{{"type":"CityJSONFeature","id":"b","CityObjects":{{"b":{{"type":"Building","geometry":[{{"type":"Solid","lod":"2","boundaries":[{BOX_FACES}],{BOX_SEMANTICS}}}]}}}},"vertices":[[0,0,0],[8000,0,0],[8000,8000,0],[0,8000,0],[0,0,9000],[8000,0,9000],[8000,8000,9000],[0,8000,9000]]}}"#
    );
    let recs = read_and_clean("seq.jsonl", &format!("{header}\n{feature}\n")).expect("sequence");
    assert_eq!(recs.len(), 1);
    let center = recs[0].footprint.centroid().expect("centroid");
    assert!((center.lon - 9.9933).abs() < 1e-3 && (center.lat - 53.5505).abs() < 1e-3);
    assert!((recs[0].height_m - 9.0).abs() < 1e-3);
}

#[test]
fn projected_coordinates_without_crs_are_rejected() {
    let doc = rd_document("x").replace(r#""metadata": { "referenceSystem": "x" },"#, "");
    let err = read_and_clean("nocrs.json", &doc).expect_err("must not guess a CRS");
    assert!(err.to_string().contains("referenceSystem"), "{err}");
}

#[test]
fn unsupported_reference_system_is_reported() {
    let doc = rd_document("urn:ogc:def:crs:EPSG::2056");
    let err = read_and_clean("badcrs.json", &doc).expect_err("unsupported CRS");
    assert!(err.to_string().contains("EPSG:2056"), "{err}");
}

#[test]
fn concave_roof_is_triangulated_without_covering_the_notch() {
    let doc = r#"{"type":"CityJSON","version":"2.0",
      "vertices":[[5.0,52.0,10.0],[5.0002,52.0,10.0],[5.0002,52.0001,10.0],[5.0001,52.0001,10.0],[5.0001,52.0002,10.0],[5.0,52.0002,10.0]],
      "CityObjects":{"b":{"type":"Building","geometry":[{"type":"MultiSurface","lod":"2.2","boundaries":[[[0,1,2,3,4,5]]],
        "semantics":{"surfaces":[{"type":"RoofSurface"}],"values":[0]}}]}}}"#;
    let recs = read_and_clean("concave.json", doc).expect("parse");
    let mesh = recs[0].explicit_lod2.as_ref().expect("mesh");
    assert_eq!(mesh.triangles.len(), 4);
    let area: f64 = mesh
        .triangles
        .iter()
        .map(|t| {
            let p = |i: u32| mesh.vertices[i as usize];
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() * 0.5
        })
        .sum();
    assert!((area - 3.0 * 1e-4 * 1e-4).abs() < 1e-12, "area {area}");
}
