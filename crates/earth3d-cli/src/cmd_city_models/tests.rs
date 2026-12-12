use earth3d_core::CityModelRole;
use earth3d_ingest::CheckLine;

use super::*;

/// A registered model with a layer region builds take and one they do not.
fn rotterdam() -> &'static CityModelSource {
    CITY_MODEL_SOURCES
        .iter()
        .find(|source| source.id == "rotterdam-3d")
        .expect("registered")
}

#[test]
fn an_unregistered_id_is_refused_before_any_request_with_the_ids_that_exist() {
    let matches = crate::build_cli()
        .try_get_matches_from(["earth3d", "city-models-check", "--id", "atlantis-3d"])
        .expect("parse");
    let err = crate::dispatch(&matches).expect_err("unknown id");
    let text = err.to_string();
    assert!(text.contains("atlantis-3d"), "{text}");
    for source in CITY_MODEL_SOURCES {
        assert!(text.contains(source.id), "{text}");
    }
}

#[test]
fn every_entry_is_checked_unless_one_is_named() {
    assert_eq!(selected(None).expect("all").len(), CITY_MODEL_SOURCES.len());
    let one = selected(Some("rotterdam-3d")).expect("one");
    assert_eq!(
        one.iter().map(|s| s.id).collect::<Vec<_>>(),
        ["rotterdam-3d"]
    );
}

#[test]
fn a_layer_block_names_the_layer_and_gives_each_check_one_line() {
    let check = LayerCheck {
        lines: vec![
            CheckLine {
                name: "tileset",
                status: CheckStatus::Pass,
                detail: "read".to_string(),
            },
            CheckLine {
                name: "content",
                status: CheckStatus::Fail,
                detail: "a `pnts` tile".to_string(),
            },
            CheckLine {
                name: "height",
                status: CheckStatus::NotJudged,
                detail: "no terrain".to_string(),
            },
        ],
    };
    let ground = rotterdam()
        .layer(CityModelRole::Ground)
        .expect("ground layer");
    let block = layer_block(rotterdam(), ground, &check);
    let lines: Vec<&str> = block.lines().collect();
    assert_eq!(
        lines,
        [
            "rotterdam-3d ground (mirror) [registered; region builds do not take this role]",
            &format!("  {}", ground.tileset_url),
            "  pass       tileset  read",
            "  FAIL       content  a `pnts` tile",
            "  not judged height   no terrain",
        ]
    );
    assert_eq!(check.failures(), 1);

    let buildings = rotterdam()
        .layer(CityModelRole::Buildings)
        .expect("buildings layer");
    let block = layer_block(rotterdam(), buildings, &LayerCheck::default());
    assert!(
        block.starts_with("rotterdam-3d buildings (mirror)\n"),
        "{block}"
    );
}

#[test]
fn a_scene_layer_estimate_needs_a_whole_box_and_reports_size_per_square_kilometre() {
    use earth3d_ingest::SceneEstimate;

    use super::estimate::{parse_box, report};

    for bad in ["10,10,11", "a,b,c,d", "1,2,3,4,5", "3,2,1,0"] {
        let err = parse_box(bad).expect_err("refused").to_string();
        assert!(err.contains(bad), "{err}");
    }
    let bbox = parse_box("144.962,-37.819,144.9715,-37.8108").expect("box");
    let estimate = SceneEstimate {
        extent: None,
        tiles: 59_107,
        sampled: 32,
        sampled_bytes: 3_360_608,
    };
    let text = report(bbox, &estimate);
    assert!(text.contains("tiles: 59107"), "{text}");
    assert!(text.contains("estimated size: 6.21 GB"), "{text}");
    assert!(text.contains("layer extent: not stated"), "{text}");

    let empty = SceneEstimate {
        tiles: 0,
        sampled: 0,
        sampled_bytes: 0,
        ..estimate
    };
    assert!(report(bbox, &empty).contains("no model over this box"));

    let parsed = crate::build_cli().try_get_matches_from(["earth3d", "scene-layer-estimate"]);
    assert!(parsed.is_err(), "the layer and the box are required");
}
