//! The registry check: its decisions on inline facts, and the whole check of a layer served
//! from an offline cache with the publisher's headers and the terrain supplied by the test.

use earth3d_core::{CityModelDelivery, CityModelRole, CityModelSource, GeoBbox, HeightReference};
use serde_json::{Value, json};

use super::fixtures::{Offline, b3dm, cmpt, ecef, glb, legacy_glb, region, vctr};
use super::{BASE, layer, source};
use crate::city_model::check::format::{Container, tile_format};
use crate::city_model::check::rules::{
    TerrainOffset, cors_allows, judge_coverage, judge_height, terrain_offset, viewer_reads,
};
use crate::city_model::check::{CHECK_ORIGIN, CheckStatus, LayerCheck, Probes, check_layer};
use crate::city_model::plan::plan_descent;
use crate::error::IngestError;

#[test]
fn only_the_wildcard_or_the_asking_origin_opens_a_server_to_any_site() {
    let origin = "https://example.org";
    assert!(cors_allows(Some("*"), origin));
    assert!(cors_allows(Some(" * "), origin));
    assert!(cors_allows(Some("https://example.org"), origin));
    assert!(cors_allows(Some("HTTPS://EXAMPLE.ORG"), origin));
    assert!(!cors_allows(None, origin));
    assert!(!cors_allows(Some(""), origin));
    assert!(!cors_allows(Some("null"), origin));
    assert!(!cors_allows(Some("https://maps.example.net"), origin));
    assert!(!cors_allows(Some("https://example.org.evil.test"), origin));
    assert!(!cors_allows(Some("*, https://example.org"), origin));
}

fn bbox(w: f64, s: f64, e: f64, n: f64) -> GeoBbox {
    GeoBbox::new(w, s, e, n).expect("bbox")
}

#[test]
fn coverage_must_lie_mostly_on_the_root_and_hold_its_centre_where_it_leaves_it() {
    let root = bbox(4.0, 51.0, 5.0, 52.0);
    let status = |coverage: &[GeoBbox]| judge_coverage(coverage, &root).0;

    assert_eq!(status(&[root]), CheckStatus::Pass);
    // Rounded outward, as the registry writes boxes.
    assert_eq!(
        status(&[bbox(3.999, 50.999, 5.001, 52.001)]),
        CheckStatus::Pass
    );
    // A sparse layer of a model whose coverage another layer fills: over a third without it.
    assert_eq!(status(&[bbox(3.4, 51.0, 5.0, 52.0)]), CheckStatus::Pass);
    // More than twice the layer.
    assert_eq!(status(&[bbox(2.5, 51.0, 5.0, 52.0)]), CheckStatus::Fail);
    // A smaller coverage than the tileset loses nothing.
    assert_eq!(status(&[bbox(4.4, 51.4, 4.6, 51.6)]), CheckStatus::Pass);
    // The right size in the wrong place, with latitude and longitude swapped, and empty.
    assert_eq!(status(&[bbox(4.6, 51.0, 5.6, 52.0)]), CheckStatus::Fail);
    assert_eq!(status(&[bbox(51.0, 4.0, 52.0, 5.0)]), CheckStatus::Fail);
    assert_eq!(status(&[]), CheckStatus::Fail);
    // A stray tile stretches the root far past the place served: coverage wholly inside it
    // stands although the root's centre is elsewhere.
    let stretched = bbox(-8.0, 40.0, 6.0, 53.0);
    let (served, detail) = judge_coverage(&[bbox(4.0, 51.0, 5.0, 52.0)], &stretched);
    assert_eq!(served, CheckStatus::Pass);
    assert!(detail.contains("far beyond the coverage"), "{detail}");
    // Boxes are judged together: the far one is two thirds of the coverage.
    let near = bbox(4.25, 51.25, 4.75, 51.75);
    assert_eq!(
        status(&[near, bbox(8.0, 51.0, 8.5, 51.25)]),
        CheckStatus::Pass
    );
    assert_eq!(
        status(&[near, bbox(8.0, 51.0, 9.0, 51.5)]),
        CheckStatus::Fail
    );

    let (_, detail) = judge_coverage(&[bbox(2.5, 51.0, 5.0, 52.0)], &root);
    assert!(detail.contains("60% of the coverage"), "{detail}");
}

fn model(extra: Value) -> Vec<u8> {
    let mut doc = json!({ "asset": { "version": "2.0" } });
    if let (Some(doc), Some(extra)) = (doc.as_object_mut(), extra.as_object()) {
        doc.extend(extra.clone());
    }
    glb(&doc, &[])
}

fn batched(glb: &[u8]) -> Vec<u8> {
    b3dm(&json!({ "BATCH_LENGTH": 0 }), &Value::Null, glb)
}

#[test]
fn a_tile_is_classified_by_container_gltf_version_and_extensions() {
    let url = "https://tiles.example.test/t";
    let legacy = tile_format(&batched(&legacy_glb([0.0; 3])), url).expect("legacy");
    assert_eq!(legacy.container, Container::B3dm);
    assert_eq!(legacy.models.len(), 1);
    assert_eq!(legacy.models.first().map(|m| m.version), Some(1));
    assert_eq!(viewer_reads(&legacy), Ok(()));

    let draco = model(json!({
        "extensionsUsed": ["KHR_draco_mesh_compression", "KHR_texture_basisu", "VENDOR_note"],
        "extensionsRequired": ["KHR_draco_mesh_compression", "KHR_texture_basisu"]
    }));
    let bare = tile_format(&draco, url).expect("glb");
    assert_eq!(bare.container, Container::Glb);
    assert_eq!(
        viewer_reads(&bare),
        Ok(()),
        "an unrequired vendor extension is ignored"
    );
    let described = bare.describe();
    assert!(
        described.starts_with("glb, glTF 2.0, Draco geometry, KTX2 textures;"),
        "{described}"
    );
    assert!(described.contains("VENDOR_note"), "{described}");

    let meshopt = model(json!({ "extensionsRequired": ["EXT_meshopt_compression"] }));
    assert_eq!(
        viewer_reads(&tile_format(&batched(&meshopt), url).expect("b3dm")),
        Ok(())
    );

    let unknown = model(json!({ "extensionsRequired": ["VENDOR_packed_geometry"] }));
    let refused = viewer_reads(&tile_format(&batched(&unknown), url).expect("b3dm"));
    assert!(refused.is_err_and(|why| why.contains("VENDOR_packed_geometry")));

    let composite = tile_format(&cmpt(&[batched(&meshopt), vctr()]), url).expect("cmpt");
    assert_eq!(composite.container, Container::Cmpt);
    assert_eq!((composite.models.len(), composite.other_payloads), (1, 1));
    assert!(viewer_reads(&composite).is_err_and(|why| why.contains("`cmpt`")));

    let vector = tile_format(&vctr(), url).expect("vctr");
    assert_eq!(vector.container, Container::Other("vctr".to_string()));
    assert!(viewer_reads(&vector).is_err());

    let mut future = model(json!({}));
    future.splice(4..8, 3_u32.to_le_bytes());
    let refused = viewer_reads(&tile_format(&future, url).expect("glb"));
    assert!(refused.is_err_and(|why| why.contains("version 3")));

    assert!(
        tile_format(&b"b3dm\x01\0\0\0"[..], url).is_err(),
        "a truncated tile is malformed"
    );
}

#[test]
fn a_height_convention_is_judged_only_where_the_terrain_can_tell() {
    use HeightReference::{Ellipsoidal, SeaLevelOnEllipsoid};
    let status = |declared, offset| judge_height(declared, 100.0, offset).0;
    let at = TerrainOffset::Measured;

    assert_eq!(status(SeaLevelOnEllipsoid, at(1.5)), CheckStatus::Pass);
    assert_eq!(status(SeaLevelOnEllipsoid, at(-12.0)), CheckStatus::Pass);
    assert_eq!(status(SeaLevelOnEllipsoid, at(18.0)), CheckStatus::Fail);
    assert_eq!(status(Ellipsoidal, at(42.0)), CheckStatus::Pass);
    assert_eq!(status(Ellipsoidal, at(-30.0)), CheckStatus::Pass);
    assert_eq!(status(Ellipsoidal, at(2.0)), CheckStatus::NotJudged);
    assert_eq!(status(Ellipsoidal, at(400.0)), CheckStatus::Fail);
    assert_eq!(status(SeaLevelOnEllipsoid, at(-400.0)), CheckStatus::Fail);
    for unknown in [TerrainOffset::Unavailable, TerrainOffset::BeyondReference] {
        for declared in [SeaLevelOnEllipsoid, Ellipsoidal] {
            let (status, detail) = judge_height(declared, 100.0, unknown);
            assert_eq!(status, CheckStatus::NotJudged);
            assert!(detail.contains("not judged"), "{detail}");
        }
    }
    let beyond = judge_height(Ellipsoidal, 100.0, TerrainOffset::BeyondReference).1;
    let unavailable = judge_height(Ellipsoidal, 100.0, TerrainOffset::Unavailable).1;
    assert!(beyond.contains("60 degrees"), "{beyond}");
    assert!(!unavailable.contains("degrees"), "{unavailable}");
}

#[test]
fn the_terrain_offset_is_that_of_the_ground_not_of_roofs_or_a_slope() {
    // A slope rising 1 m per vertex, the mesh 50 m above it, one vertex in five a roof.
    let sloped: Vec<(f64, f64, f64)> = (0..1000)
        .map(|i| {
            let lon = 4.0 + f64::from(i) * 1e-5;
            let roof = if i % 5 == 0 { 20.0 } else { 0.0 };
            (lon, 45.0, f64::from(i) + 50.0 + roof)
        })
        .collect();
    let slope = |lon: f64, _lat: f64| Some(((lon - 4.0) * 1e5).round());
    let TerrainOffset::Measured(offset) = terrain_offset(&sloped, &slope) else {
        panic!("terrain under every vertex");
    };
    assert!((offset - 50.0).abs() < 1e-6, "{offset}");

    assert_eq!(
        terrain_offset(&sloped, &|_, _| None),
        TerrainOffset::Unavailable
    );
    assert_eq!(terrain_offset(&[], &slope), TerrainOffset::Unavailable);
    let polar: Vec<(f64, f64, f64)> = sloped.iter().map(|&(lon, _, h)| (lon, 60.2, h)).collect();
    assert_eq!(
        terrain_offset(&polar, &slope),
        TerrainOffset::BeyondReference
    );
}

const HERE: (f64, f64) = (4.48, 51.91);
const COVERAGE: [GeoBbox; 1] = [GeoBbox {
    min_lon: 4.47,
    min_lat: 51.90,
    max_lon: 4.49,
    max_lat: 51.92,
}];

fn seed_json(offline: &Offline, name: &str, doc: &Value) {
    offline.seed(
        &format!("{BASE}/{name}"),
        &serde_json::to_vec(doc).expect("json"),
    );
}

/// Root document → three children: an empty branch at the root's centre, a nested document
/// beside it whose leaf holds `tile`, and a farther tile whose content is never seeded.
fn seed_tree(offline: &Offline, tile: &[u8]) {
    let volume = |w, s, e, n| json!({ "region": region(w, s, e, n, [0.0, 300.0]) });
    seed_json(
        offline,
        "tileset.json",
        &json!({
            "asset": { "version": "1.0" },
            "geometricError": 400.0,
            "root": {
                "boundingVolume": volume(4.47, 51.90, 4.49, 51.92), "geometricError": 400.0,
                "children": [
                    { "boundingVolume": volume(4.489, 51.90, 4.49, 51.92), "geometricError": 8.0,
                      "content": { "uri": "far.b3dm" } },
                    { "boundingVolume": volume(4.479, 51.909, 4.481, 51.911), "geometricError": 8.0 },
                    { "boundingVolume": volume(4.47, 51.90, 4.4785, 51.92), "geometricError": 64.0,
                      "content": { "uri": "west/tileset.json" } }
                ]
            }
        }),
    );
    seed_json(
        offline,
        "west/tileset.json",
        &json!({
            "asset": { "version": "1.0" },
            "geometricError": 64.0,
            "root": {
                "boundingVolume": volume(4.47, 51.90, 4.4785, 51.92), "geometricError": 64.0,
                "content": { "uri": "coarse.b3dm" },
                "children": [{ "boundingVolume": volume(4.474, 51.909, 4.476, 51.911),
                               "geometricError": 0.0, "content": { "uri": "leaf.b3dm" } }]
            }
        }),
    );
    offline.seed(&format!("{BASE}/west/leaf.b3dm"), tile);
}

fn mesh_at(height: f64) -> Vec<u8> {
    batched(&legacy_glb(ecef(4.475, 51.91, height)))
}

fn run(
    offline: &Offline,
    source: &CityModelSource,
    delivery: CityModelDelivery,
    allow: &dyn Fn(&str) -> Option<String>,
) -> LayerCheck {
    let role = match delivery {
        CityModelDelivery::Upstream | CityModelDelivery::Rehost => CityModelRole::Mesh,
        CityModelDelivery::Mirror => CityModelRole::Buildings,
    };
    check_layer(
        &Probes {
            cache: &offline.cache,
            allow_origin: &|url| Ok(allow(url)),
            terrain_m: &|_, _| Some(150.0),
        },
        source,
        &layer(role, delivery),
    )
}

fn statuses(check: &LayerCheck) -> Vec<(&'static str, CheckStatus)> {
    check
        .lines
        .iter()
        .map(|line| (line.name, line.status))
        .collect()
}

#[test]
fn a_descent_follows_the_nearest_branch_that_has_a_model_through_nested_documents() {
    let offline = Offline::new("descent");
    seed_tree(&offline, &mesh_at(200.0));
    let plan = plan_descent(&offline.cache, &format!("{BASE}/tileset.json"), HERE, false)
        .expect("descent");
    let mut path = Vec::new();
    let mut tile = Some(&plan.root);
    while let Some(at) = tile {
        assert!(at.children.len() <= 1, "one path");
        path.push(at.content_url.clone());
        tile = at.children.first();
    }
    assert_eq!(
        path,
        [
            None,
            None,
            Some(format!("{BASE}/west/coarse.b3dm")),
            Some(format!("{BASE}/west/leaf.b3dm"))
        ],
        "the empty branch at the centre is passed over and the farther tile never asked for"
    );
}

#[test]
fn an_upstream_mesh_passes_when_served_openly_and_placed_as_declared() {
    let offline = Offline::new("check_pass");
    seed_tree(&offline, &mesh_at(200.0));
    let declared = CityModelSource {
        coverage: &COVERAGE,
        ..source(HeightReference::Ellipsoidal)
    };
    let open = |_: &str| Some("*".to_string());
    let check = run(&offline, &declared, CityModelDelivery::Upstream, &open);
    assert_eq!(check.failures(), 0, "{check:#?}");
    assert_eq!(
        statuses(&check),
        [
            ("tileset", CheckStatus::Pass),
            ("cors", CheckStatus::Pass),
            ("cors", CheckStatus::Pass),
            ("coverage", CheckStatus::Pass),
            ("content", CheckStatus::Pass),
            ("height", CheckStatus::Pass),
        ]
    );
    let content = check
        .lines
        .iter()
        .find(|l| l.name == "content")
        .expect("content");
    assert!(
        content.detail.contains("b3dm, glTF 1.0"),
        "{}",
        content.detail
    );
}

#[test]
fn a_rehosted_mesh_is_told_of_missing_cross_origin_access_without_failing() {
    let offline = Offline::new("check_rehost");
    seed_tree(&offline, &mesh_at(200.0));
    let declared = CityModelSource {
        coverage: &COVERAGE,
        ..source(HeightReference::Ellipsoidal)
    };
    // Browsers read the store's copy once it is whole and the publisher's server until then,
    // so a publisher that admits no other origin is reported and does not fail the entry.
    let closed = |_: &str| None;
    let check = run(&offline, &declared, CityModelDelivery::Rehost, &closed);
    assert_eq!(check.failures(), 0, "{check:#?}");
    let cors = check.lines.iter().filter(|line| line.name == "cors");
    let cors: Vec<_> = cors.map(|line| line.status).collect();
    assert_eq!(cors, [CheckStatus::NotJudged, CheckStatus::NotJudged]);
}

#[test]
fn each_fault_of_an_entry_fails_its_own_check() {
    let offline = Offline::new("check_fail");
    seed_tree(&offline, &mesh_at(200.0));
    // Sea-level heights declared for a mesh 50 m off the terrain, a coverage box elsewhere,
    // and a server that opens its tileset but not its tiles.
    const ELSEWHERE: [GeoBbox; 1] = [GeoBbox {
        min_lon: 5.0,
        min_lat: 51.9,
        max_lon: 5.1,
        max_lat: 52.0,
    }];
    let declared = CityModelSource {
        coverage: &ELSEWHERE,
        ..source(HeightReference::SeaLevelOnEllipsoid)
    };
    let tileset_only = |url: &str| {
        url.ends_with("tileset.json")
            .then(|| CHECK_ORIGIN.to_string())
    };
    let check = run(
        &offline,
        &declared,
        CityModelDelivery::Upstream,
        &tileset_only,
    );
    assert_eq!(
        statuses(&check),
        [
            ("tileset", CheckStatus::Pass),
            ("cors", CheckStatus::Pass),
            ("cors", CheckStatus::Fail),
            ("coverage", CheckStatus::Fail),
            ("content", CheckStatus::Pass),
            ("height", CheckStatus::Fail),
        ]
    );
    assert_eq!(check.failures(), 3);

    // The mirror reads glTF 2.0 only, and says so itself; it needs no CORS.
    let mirrored = run(&offline, &declared, CityModelDelivery::Mirror, &|_| None);
    assert!(
        mirrored
            .lines
            .iter()
            .all(|line| line.name != "cors" && line.name != "height")
    );
    let content = mirrored
        .lines
        .iter()
        .find(|l| l.name == "content")
        .expect("content");
    assert_eq!(content.status, CheckStatus::Fail);
    assert!(
        content.detail.contains("binary glTF other than version 2"),
        "{}",
        content.detail
    );
    assert!(
        !offline.cache.root().join("city-model-check").exists(),
        "the converter's directory is gone again"
    );
}

#[test]
fn a_tileset_the_planner_cannot_read_fails_with_the_planners_error_and_skips_the_rest() {
    let offline = Offline::new("check_volume");
    seed_json(
        &offline,
        "tileset.json",
        &json!({
            "asset": { "version": "1.1" },
            "root": { "boundingVolume": { "extensions": {} }, "geometricError": 1.0 }
        }),
    );
    let declared = CityModelSource {
        coverage: &COVERAGE,
        ..source(HeightReference::Ellipsoidal)
    };
    let failing = |_: &str| -> Option<String> { None };
    let check = run(&offline, &declared, CityModelDelivery::Upstream, &failing);
    let tileset = check.lines.first().expect("tileset line");
    assert_eq!(
        (tileset.name, tileset.status),
        ("tileset", CheckStatus::Fail)
    );
    assert!(
        tileset.detail.contains("bounding volume other than"),
        "{}",
        tileset.detail
    );
    assert!(
        check
            .lines
            .iter()
            .skip(1)
            .all(|line| line.status == CheckStatus::Skipped),
        "{check:#?}"
    );
    assert_eq!(check.failures(), 1);
}

#[test]
fn a_probe_that_cannot_reach_the_server_fails_the_cors_check() {
    let offline = Offline::new("check_unreachable");
    seed_tree(&offline, &mesh_at(200.0));
    let declared = CityModelSource {
        coverage: &COVERAGE,
        ..source(HeightReference::Ellipsoidal)
    };
    let check = check_layer(
        &Probes {
            cache: &offline.cache,
            allow_origin: &|url| {
                Err(IngestError::Http {
                    url: url.to_string(),
                    reason: "status 403".to_string(),
                })
            },
            terrain_m: &|_, _| None,
        },
        &declared,
        &layer(CityModelRole::Mesh, CityModelDelivery::Upstream),
    );
    let by_name = |name: &str| -> Vec<CheckStatus> {
        check
            .lines
            .iter()
            .filter(|l| l.name == name)
            .map(|l| l.status)
            .collect()
    };
    assert_eq!(by_name("cors"), [CheckStatus::Fail, CheckStatus::Fail]);
    assert_eq!(by_name("height"), [CheckStatus::NotJudged]);
}
