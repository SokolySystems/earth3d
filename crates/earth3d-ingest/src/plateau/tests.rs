use std::io::Write;
use std::path::Path;

use earth3d_core::MeshSurfaceKind;
use sha2::{Digest, Sha256};

use super::catalog::mesh_bounds;
use super::*;

const CATALOG: &str = "https://example.test/citygml";
const GROUND_Z: f64 = 3.783;
const RIDGE_Z: f64 = 11.5;

fn polygon(id: &str, pos: &str) -> String {
    format!(
        r#"<gml:surfaceMember><gml:Polygon gml:id="{id}"><gml:exterior><gml:LinearRing><gml:posList>{pos}</gml:posList></gml:LinearRing></gml:exterior></gml:Polygon></gml:surfaceMember>"#
    )
}

fn surface(kind: &str, id: &str, pos: &str) -> String {
    format!(
        "<bldg:boundedBy><bldg:{kind}><bldg:lod2MultiSurface><gml:MultiSurface>{}</gml:MultiSurface></bldg:lod2MultiSurface></bldg:{kind}></bldg:boundedBy>",
        polygon(id, pos)
    )
}

/// Rectangle `(lat0, lon0)..(lat1, lon1)` as a closed `lat lon z` ring.
fn rect(lat0: f64, lon0: f64, lat1: f64, lon1: f64, z: f64) -> String {
    format!(
        "{lat0} {lon0} {z} {lat0} {lon1} {z} {lat1} {lon1} {z} {lat1} {lon0} {z} {lat0} {lon0} {z}"
    )
}

fn lod0(lat0: f64, lon0: f64, lat1: f64, lon1: f64) -> String {
    format!(
        "<bldg:lod0RoofEdge><gml:MultiSurface>{}</gml:MultiSurface></bldg:lod0RoofEdge>",
        polygon("l0", &rect(lat0, lon0, lat1, lon1, 0.0))
    )
}

/// LoD1 box from `base` to `top`: floor, four walls, lid.
fn lod1(lat0: f64, lon0: f64, lat1: f64, lon1: f64, base: f64, top: f64) -> String {
    let wall = |a: (f64, f64), b: (f64, f64)| {
        format!(
            "{} {} {base} {} {} {base} {} {} {top} {} {} {top} {} {} {base}",
            a.0, a.1, b.0, b.1, b.0, b.1, a.0, a.1, a.0, a.1
        )
    };
    let corners = [(lat0, lon0), (lat0, lon1), (lat1, lon1), (lat1, lon0)];
    let mut faces = polygon("f", &rect(lat0, lon0, lat1, lon1, base));
    for i in 0..4 {
        faces.push_str(&polygon("w", &wall(corners[i], corners[(i + 1) % 4])));
    }
    faces.push_str(&polygon("t", &rect(lat0, lon0, lat1, lon1, top)));
    format!(
        "<bldg:lod1Solid><gml:Solid><gml:exterior><gml:CompositeSurface>{faces}</gml:CompositeSurface></gml:exterior></gml:Solid></bldg:lod1Solid>"
    )
}

/// Gabled LoD2 shell over `35.6798..35.6799 × 139.7882..139.7883`: one ground polygon, two
/// roof planes meeting at a ridge, two side walls and two pentagonal gable walls.
fn gabled_lod2() -> String {
    let (s, n, mid, w, e) = (35.6798, 35.6799, 35.67985, 139.7882, 139.7883);
    let (g, eave, ridge) = (GROUND_Z, 9.0, RIDGE_Z);
    let side = |lat: f64| {
        format!("{lat} {w} {g} {lat} {e} {g} {lat} {e} {eave} {lat} {w} {eave} {lat} {w} {g}")
    };
    let gable = |lon: f64| {
        format!(
            "{s} {lon} {g} {n} {lon} {g} {n} {lon} {eave} {mid} {lon} {ridge} {s} {lon} {eave} {s} {lon} {g}"
        )
    };
    let south_roof =
        format!("{s} {w} {eave} {s} {e} {eave} {mid} {e} {ridge} {mid} {w} {ridge} {s} {w} {eave}");
    let north_roof =
        format!("{n} {w} {eave} {mid} {w} {ridge} {mid} {e} {ridge} {n} {e} {eave} {n} {w} {eave}");
    [
        r##"<bldg:lod2Solid><gml:Solid><gml:exterior><gml:CompositeSurface><gml:surfaceMember xlink:href="#g"/><gml:surfaceMember xlink:href="#r1"/></gml:CompositeSurface></gml:exterior></gml:Solid></bldg:lod2Solid>"##.to_string(),
        surface("GroundSurface", "g", &rect(s, w, n, e, g)),
        surface("RoofSurface", "r1", &south_roof),
        surface("RoofSurface", "r2", &north_roof),
        surface("WallSurface", "w1", &side(s)),
        surface("WallSurface", "w2", &side(n)),
        surface("WallSurface", "w3", &gable(w)),
        surface("WallSurface", "w4", &gable(e)),
    ]
    .concat()
}

/// A trimmed PLATEAU building file: byte-order mark, EPSG:6697 envelope, one building with
/// LoD0, LoD1 and LoD2 side by side, one with LoD1 only, one far outside the test area, and
/// one whose geometry is held by two building parts.
fn plateau_gml() -> String {
    let attrs = |storeys: u32| {
        format!(
            r#"<gen:stringAttribute name="地区計画"><gen:value>人形町</gen:value></gen:stringAttribute><bldg:measuredHeight uom="m">4.6</bldg:measuredHeight><bldg:storeysAboveGround>{storeys}</bldg:storeysAboveGround><uro:lod1HeightType>2</uro:lod1HeightType>"#
        )
    };
    let building = |id: &str, body: String| {
        format!(
            r#"<core:cityObjectMember><bldg:Building gml:id="{id}">{body}</bldg:Building></core:cityObjectMember>"#
        )
    };
    let roofed = [
        attrs(9999),
        lod0(35.6798, 139.7882, 35.6799, 139.7883),
        lod1(35.6798, 139.7882, 35.6799, 139.7883, 3.8, 14.0),
        gabled_lod2(),
    ]
    .concat();
    let block = [
        attrs(3),
        lod0(35.6798, 139.7884, 35.6799, 139.7885),
        lod1(35.6798, 139.7884, 35.6799, 139.7885, 3.5, 12.5),
    ]
    .concat();
    let far = [
        attrs(2),
        lod0(35.7000, 139.7884, 35.7001, 139.7885),
        lod1(35.7000, 139.7884, 35.7001, 139.7885, 3.5, 12.5),
    ]
    .concat();
    let part = |id: &str, lon0: f64, lon1: f64| {
        format!(
            r#"<bldg:consistsOfBuildingPart><bldg:BuildingPart gml:id="{id}">{}{}{}</bldg:BuildingPart></bldg:consistsOfBuildingPart>"#,
            attrs(4),
            lod0(35.6798, lon0, 35.6799, lon1),
            lod1(35.6798, lon0, 35.6799, lon1, 3.5, 12.5)
        )
    };
    let parted = [
        attrs(4),
        part("part_a", 139.7886, 139.7887),
        part("part_b", 139.7887, 139.7888),
    ]
    .concat();
    format!(
        "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<core:CityModel xmlns:bldg=\"http://www.opengis.net/citygml/building/2.0\" xmlns:core=\"http://www.opengis.net/citygml/2.0\" xmlns:gen=\"http://www.opengis.net/citygml/generics/2.0\" xmlns:gml=\"http://www.opengis.net/gml\" xmlns:uro=\"https://www.geospatial.jp/iur/uro/3.2\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"><gml:boundedBy><gml:Envelope srsName=\"http://www.opengis.net/def/crs/EPSG/0/6697\" srsDimension=\"3\"><gml:lowerCorner>35.6746 139.7872 -0.948</gml:lowerCorner><gml:upperCorner>35.7037 139.8001 100.6</gml:upperCorner></gml:Envelope></gml:boundedBy>{}{}{}{}</core:CityModel>",
        building("bldg_roofed", roofed),
        building("bldg_block", block),
        building("bldg_far", far),
        building("bldg_parted", parted)
    )
}

/// Two wards list the grid square under test; one also lists a square west of the test area.
const LISTING: &str = r#"{"cities":[
  {"cityCode":"13108","cityName":"江東区","year":2025,"files":{"dem":[{"code":"533946","url":"https://example.test/dem.gml"}],
    "bldg":[{"code":"53394613","maxLod":2,"url":"https://example.test/13108/53394613_bldg_6697_op.gml"}]}},
  {"cityCode":"13102","cityName":"中央区","year":2025,"files":{
    "bldg":[{"code":"53394611","maxLod":2,"url":"https://example.test/13102/53394611_bldg_6697_op.gml"},
            {"code":"53394613","maxLod":2,"url":"https://example.test/13102/53394613_bldg_6697_op.gml"}]}},
  {"cityCode":"13103","cityName":"港区","year":2025,"files":{"dem":[]}}],
 "featureTypes":{"bldg":{"name":"建築物モデル"}}}"#;

fn test_area() -> GeoBbox {
    GeoBbox::new(139.7875, 35.679, 139.789, 35.681).expect("bbox")
}

fn hex_of(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn seed(root: &Path, dir: &str, url: &str, ext: &str, bytes: &[u8]) {
    let dir = root.join(dir);
    std::fs::create_dir_all(&dir).expect("cache dir");
    std::fs::write(dir.join(format!("{}.{ext}", hex_of(url))), bytes).expect("seed cache");
}

fn offline_cache(name: &str, listing: &str) -> HttpCache {
    let root = std::env::temp_dir().join(format!("earth3d_plateau_{name}"));
    std::fs::remove_dir_all(&root).ok();
    let cache = HttpCache::new(&root).expect("cache");
    let listing_url = listing_url(CATALOG, test_area());
    seed(&root, "http", &listing_url, "bin", listing.as_bytes());
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(plateau_gml().as_bytes()).expect("gzip");
    let gz = gz.finish().expect("gzip");
    for ward in ["13102", "13108"] {
        let url = format!("https://example.test/{ward}/53394613_bldg_6697_op.gml");
        seed(&root, "http_gz", &url, "gz", &gz);
    }
    cache
}

fn kind_count(rec: &BuildingRecord, kind: MeshSurfaceKind) -> usize {
    let mesh = rec.explicit_lod2.as_ref().expect("mesh");
    mesh.surface_kinds.iter().filter(|&&k| k == kind).count()
}

fn z_extent(rec: &BuildingRecord) -> (f64, f64) {
    let mesh = rec.explicit_lod2.as_ref().expect("mesh");
    mesh.vertices
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v[2]), hi.max(v[2]))
        })
}

#[test]
fn fetch_keeps_lod2_roofs_falls_back_to_lod1_and_reports_provenance() {
    let cache = offline_cache("fetch", LISTING);
    let (recs, prov) =
        fetch_plateau_buildings_from_catalog(&cache, CATALOG, test_area(), None).expect("fetch");
    // Both wards serve the same file; each building is returned once, the far one not at all.
    let ids: Vec<&str> = recs.iter().map(|r| r.id.as_str()).collect();
    // A building made of parts yields one record per part, each with its own footprint.
    assert_eq!(ids, ["bldg_roofed", "bldg_block", "part_a", "part_b"]);
    let part_lon = |i: usize| recs[i].footprint.centroid().expect("centroid").lon;
    assert!((part_lon(2) - 139.78865).abs() < 1e-6 && (part_lon(3) - 139.78875).abs() < 1e-6);
    assert_eq!(z_extent(&recs[3]), (3.5, 12.5));

    let roofed = &recs[0];
    assert!(has_lod2_roof(roofed));
    assert!(roofed.is_part && roofed.parent_id.is_none());
    let c = roofed.footprint.centroid().expect("centroid");
    assert!(
        (c.lon - 139.78825).abs() < 1e-5 && (c.lat - 35.67985).abs() < 1e-5,
        "latitude-first EPSG:6697 must become lon/lat: {c:?}"
    );
    // Only the boundary surfaces are meshed: the LoD0 outline (z = 0) and the LoD1 box
    // (3.8..14.0) of the same building leave no trace in the mesh or its extent.
    let (lo, hi) = z_extent(roofed);
    assert!(
        (lo - GROUND_Z).abs() < 1e-9 && (hi - RIDGE_Z).abs() < 1e-9,
        "{lo}..{hi}"
    );
    assert!((f64::from(roofed.ground_elev_m) - GROUND_Z).abs() < 1e-3);
    assert!((f64::from(roofed.height_m) - (RIDGE_Z - GROUND_Z)).abs() < 1e-3);
    assert_eq!(
        roofed.explicit_lod2.as_ref().expect("mesh").triangles.len(),
        16
    );
    assert_eq!(kind_count(roofed, MeshSurfaceKind::Roof), 4);
    assert_eq!(kind_count(roofed, MeshSurfaceKind::Ground), 2);
    assert_eq!(kind_count(roofed, MeshSurfaceKind::Wall), 10);
    assert_eq!(roofed.num_floors, None, "9999 storeys means unknown");

    let block = &recs[1];
    assert!(!has_lod2_roof(block));
    assert_eq!(block.source, "plateau-lod1");
    assert_eq!(z_extent(block), (3.5, 12.5));
    assert!((block.height_m - 9.0).abs() < 1e-3);
    assert_eq!(kind_count(block, MeshSurfaceKind::Roof), 2);
    assert_eq!(kind_count(block, MeshSurfaceKind::Ground), 2);
    assert_eq!(kind_count(block, MeshSurfaceKind::Wall), 8);
    assert_eq!(block.num_floors, Some(3));

    assert_eq!(prov.source, "plateau");
    assert_eq!(prov.license, "PDL 1.0 (CC BY 4.0 compatible)");
    assert_eq!(prov.feature_count, 4);
    for part in [
        "2025",
        "13102 中央区",
        "13108 江東区",
        "grid squares 53394613;",
        "1 buildings with LoD2 roofs, 3 LoD1 blocks",
    ] {
        assert!(prov.reference.contains(part), "{part}: {}", prov.reference);
    }
    std::fs::remove_dir_all(cache.root()).ok();
}

#[test]
fn area_without_building_files_is_a_typed_error() {
    let cache = offline_cache("empty", r#"{"cities":[{"cityCode":"13103","files":{}}]}"#);
    let err = fetch_plateau_buildings_from_catalog(&cache, CATALOG, test_area(), None)
        .expect_err("no files");
    assert!(matches!(err, PlateauError::NoCoverage { .. }), "{err}");

    let cache = offline_cache("garbled", "<html>busy</html>");
    let err = fetch_plateau_buildings_from_catalog(&cache, CATALOG, test_area(), None)
        .expect_err("not a listing");
    assert!(matches!(err, PlateauError::Catalog { .. }), "{err}");
    std::fs::remove_dir_all(cache.root()).ok();
}

#[test]
fn listing_keeps_every_municipality_of_a_square_and_drops_squares_outside() {
    let files = building_files(LISTING, "listing", test_area()).expect("listing");
    let got: Vec<(&str, &str)> = files
        .iter()
        .map(|f| (f.mesh_code.as_str(), f.city_code.as_str()))
        .collect();
    assert_eq!(got, [("53394613", "13102"), ("53394613", "13108")]);
    assert_eq!(files[0].year, Some(2025));
    assert_eq!(
        listing_url("https://example.test/citygml/", test_area()),
        "https://example.test/citygml/r:139.7875,35.679,139.789,35.681"
    );
}

#[test]
fn grid_square_codes_resolve_to_their_area() {
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let third = mesh_bounds("53394611").expect("third-level square");
    assert!(close(third.min_lon, 139.7625) && close(third.max_lon, 139.775));
    assert!(close(third.min_lat, 35.675) && close(third.max_lat, 35.675 + 1.0 / 120.0));
    let second = mesh_bounds("533946").expect("second-level square");
    assert!(close(second.min_lon, 139.75) && close(second.max_lon, 139.875));
    assert!(close(second.min_lat, 35.0 + 2.0 / 3.0) && close(second.max_lat, 35.75));
    assert!(mesh_bounds("5339461").is_none());
    assert!(mesh_bounds("5339x611").is_none());
}

#[test]
fn seating_moves_mesh_and_ground_together_and_skips_unplaceable_buildings() {
    let cache = offline_cache("seat", LISTING);
    let (mut recs, _) =
        fetch_plateau_buildings_from_catalog(&cache, CATALOG, test_area(), None).expect("fetch");
    let surveyed_block = z_extent(&recs[1]);
    // Terrain reads 16.5 m under the roofed building and is unknown under the block.
    let seating = terrain::seat_on_terrain(&mut recs, |footprint| {
        let c = footprint.centroid()?;
        (c.lon < 139.7884).then_some(16.5)
    });
    let (moved, median) = (seating.moved, seating.median_shift_m);
    assert_eq!(moved, 1);
    assert!(
        (f64::from(median) - (16.5 - GROUND_Z)).abs() < 1e-3,
        "{median}"
    );
    let (lo, hi) = z_extent(&recs[0]);
    assert!((lo - 16.5).abs() < 1e-3, "base on the terrain: {lo}");
    assert!((hi - lo - (RIDGE_Z - GROUND_Z)).abs() < 1e-6, "rigid move");
    assert!((recs[0].ground_elev_m - 16.5).abs() < 1e-3);
    assert_eq!(z_extent(&recs[1]), surveyed_block);
    assert!((recs[1].ground_elev_m - 3.5).abs() < 1e-3);
    std::fs::remove_dir_all(cache.root()).ok();
}

#[test]
fn seating_does_not_follow_a_terrain_spike_under_one_building() {
    let cache = offline_cache("spike", LISTING);
    let (mut recs, _) =
        fetch_plateau_buildings_from_catalog(&cache, CATALOG, test_area(), None).expect("fetch");
    // The terrain model reads 16.5 m along the street but 60 m under the easternmost
    // building, as it does where it mistook a tower for ground.
    let seating = terrain::seat_on_terrain(&mut recs, |footprint| {
        let c = footprint.centroid()?;
        Some(if c.lon > 139.7887 { 60.0 } else { 16.5 })
    });
    assert_eq!(
        (seating.moved, seating.held_above, seating.held_below),
        (4, 0, 1)
    );
    for rec in &recs[..3] {
        assert!((rec.ground_elev_m - 16.5).abs() < 1e-3, "{}", rec.id);
    }
    // Its neighbours needed +13.0 m, so it gets that plus the tolerance, not +56.5 m.
    let spiked = &recs[3];
    assert!(
        (spiked.ground_elev_m - 24.5).abs() < 1e-3,
        "{}",
        spiked.ground_elev_m
    );
    assert!((z_extent(spiked).0 - 24.5).abs() < 1e-3);
    std::fs::remove_dir_all(cache.root()).ok();
}
