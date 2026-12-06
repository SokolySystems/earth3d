use super::*;

fn utm32_gml(srs_name: &str) -> String {
    let ring = |z: f64| {
        format!(
            "565804 5933966 {z} 565814 5933966 {z} 565814 5933976 {z} 565804 5933976 {z} 565804 5933966 {z}"
        )
    };
    let polygon = |kind: &str, z: f64| {
        format!(
            "<bldg:boundedBy><bldg:{kind}><bldg:lod2MultiSurface><gml:MultiSurface><gml:surfaceMember><gml:Polygon><gml:exterior><gml:LinearRing><gml:posList>{}</gml:posList></gml:LinearRing></gml:exterior></gml:Polygon></gml:surfaceMember></gml:MultiSurface></bldg:lod2MultiSurface></bldg:{kind}></bldg:boundedBy>",
            ring(z)
        )
    };
    format!(
        r#"<core:CityModel xmlns:core="http://www.opengis.net/citygml/1.0" xmlns:bldg="http://www.opengis.net/citygml/building/1.0" xmlns:gml="http://www.opengis.net/gml">
<gml:boundedBy><gml:Envelope srsName="{srs_name}"><gml:lowerCorner>565804 5933966 40</gml:lowerCorner><gml:upperCorner>565814 5933976 52</gml:upperCorner></gml:Envelope></gml:boundedBy>
<core:cityObjectMember><bldg:Building gml:id="b1"><bldg:measuredHeight>12.0</bldg:measuredHeight>{}{}</bldg:Building></core:cityObjectMember>
</core:CityModel>"#,
        polygon("GroundSurface", 40.0),
        polygon("RoofSurface", 52.0)
    )
}

fn read(name: &str, body: &str, assumed: CityGmlCrs) -> Result<Vec<BuildingRecord>, IngestError> {
    let path = std::env::temp_dir().join(format!("earth3d_citygml_{name}"));
    std::fs::write(&path, body).expect("write temp file");
    let result = read_citygml_file(&path, assumed);
    std::fs::remove_file(&path).ok();
    result
}

#[test]
fn envelope_srs_name_overrides_the_assumed_new_york_crs() {
    for srs in ["urn:adv:crs:ETRS89_UTM32*DE_DHHN2016_NH", "EPSG:25832"] {
        let recs = read("utm.gml", &utm32_gml(srs), CityGmlCrs::Epsg2263Feet).expect("parse");
        assert_eq!(recs.len(), 1, "{srs}");
        let c = recs[0].footprint.centroid().expect("centroid");
        assert!(
            (c.lon - 9.9933).abs() < 1e-3 && (c.lat - 53.5505).abs() < 1e-3,
            "{srs}: {c:?}"
        );
        assert!((recs[0].height_m - 12.0).abs() < 1e-3);
    }
}

#[test]
fn declared_unsupported_envelope_crs_is_an_error() {
    let err = read("bad.gml", &utm32_gml("EPSG:2056"), CityGmlCrs::Epsg2263Feet)
        .expect_err("unsupported CRS must not fall back to NYC");
    assert!(err.to_string().contains("2056"), "{err}");
}
