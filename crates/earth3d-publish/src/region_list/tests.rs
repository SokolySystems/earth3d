use super::*;

const REPOSITORY_LIST: &str = include_str!("../../../../regions.json");

fn list_of(entry: &str) -> Result<RegionList, String> {
    RegionList::parse(&format!(r#"{{"schema_version": 1, "regions": [{entry}]}}"#))
}

#[test]
fn the_repository_region_list_is_valid_and_keeps_the_showcase_builds() {
    let list = RegionList::parse(REPOSITORY_LIST).expect("regions.json");
    let manhattan = list.find("nyc-manhattan").expect("nyc-manhattan");
    assert_eq!(manhattan.region.as_deref(), Some("nyc-manhattan"));
    assert_eq!(
        manhattan.clip_polygon.as_deref(),
        Some("manhattan-corridor")
    );
    assert_eq!(
        manhattan.sources_csv(),
        "overture,nyc-opendata,nyc-citygml,water,trees,bridges,tunnels,roads,dem,imagery"
    );
    let rotterdam = list.find("rotterdam-centre").expect("rotterdam-centre");
    assert_eq!(
        rotterdam.bbox_csv().as_deref(),
        Some("4.465,51.903,4.5,51.925")
    );
    assert_eq!(
        rotterdam.sources_csv(),
        "overture,3dbag,city-model,water,trees,bridges,tunnels,roads,dem,imagery"
    );
    let harbor = list.find("nyc-harbor").expect("nyc-harbor");
    assert_eq!(harbor.serve, ServeScope::Vector);
    assert_eq!(
        harbor.sources_csv(),
        "overture,nyc-opendata,water,bridges,roads,dem,imagery"
    );
}

#[test]
fn matrix_lists_one_job_per_selected_region() {
    let list = RegionList::parse(REPOSITORY_LIST).expect("regions.json");
    let all = list.select(&[]).expect("all");
    assert_eq!(all.len(), list.regions.len());
    let one = list.select(&["rotterdam-centre"]).expect("one");
    assert_eq!(
        github_matrix(&one).to_string(),
        r#"{"include":[{"slug":"rotterdam-centre"}]}"#
    );
    assert!(
        list.select(&["atlantis"])
            .expect_err("unknown")
            .contains("atlantis")
    );
}

#[test]
fn entries_need_exactly_one_area_and_a_publishable_slug() {
    let ok = r#"{"slug": "a-town", "bbox": [1.0, 2.0, 1.1, 2.1], "sources": ["overture"]}"#;
    assert!(list_of(ok).is_ok());
    for (entry, why) in [
        (r#"{"slug": "a", "sources": ["overture"]}"#, "exactly one"),
        (
            r#"{"slug": "nyc-harbor", "region": "nyc-harbor", "bbox": [1, 2, 3, 4], "sources": ["overture"]}"#,
            "exactly one",
        ),
        (
            r#"{"slug": "a", "bbox": [3, 2, 1, 4], "sources": ["overture"]}"#,
            "bbox",
        ),
        (
            r#"{"slug": "a", "bbox": [1, 2, 3, 94], "sources": ["overture"]}"#,
            "bbox",
        ),
        (
            r#"{"slug": "data", "bbox": [1, 2, 3, 4], "sources": ["overture"]}"#,
            "reserved",
        ),
        (
            r#"{"slug": "Up/../x", "bbox": [1, 2, 3, 4], "sources": ["overture"]}"#,
            "slug",
        ),
        (
            r#"{"slug": "a", "region": "nyc-harbor", "sources": ["overture"]}"#,
            "preset id",
        ),
        (
            r#"{"slug": "nowhere", "region": "nowhere", "sources": ["overture"]}"#,
            "unknown region",
        ),
        (
            r#"{"slug": "a", "bbox": [1, 2, 3, 4], "sources": []}"#,
            "sources",
        ),
        (
            r#"{"slug": "a", "bbox": [1, 2, 3, 4], "sources": ["a,b"]}"#,
            "sources",
        ),
        (
            r#"{"slug": "a", "bbox": [1, 2, 3, 4], "sources": ["overture"], "clip_polygon": "x"}"#,
            "clip_polygon",
        ),
        (
            r#"{"slug": "a", "bbox": [1, 2, 3, 4], "sources": ["overture"], "min_zoom": 9, "max_zoom": 3}"#,
            "min_zoom",
        ),
        (
            r#"{"slug": "a", "bbox": [1, 2, 3, 4], "sources": ["overture"], "sorces": 1}"#,
            "unknown field",
        ),
    ] {
        let err = list_of(entry).expect_err(entry);
        assert!(err.contains(why), "{entry}: {err}");
    }
    let twice = format!("{ok}, {ok}");
    assert!(list_of(&twice).expect_err("duplicate").contains("twice"));
}

#[test]
fn vector_scope_serves_only_the_archive_and_the_manifest() {
    assert!(ServeScope::Vector.serves("buildings.pmtiles"));
    assert!(ServeScope::Vector.serves("manifest.json"));
    assert!(!ServeScope::Vector.serves("3dtiles/tileset.json"));
    assert!(!ServeScope::Vector.serves("trees.json"));
    assert!(ServeScope::Full.serves("3dtiles/tiles/0.glb"));
    assert!(ServeScope::Full.serves("buildings.3tz"));
    assert!(ServeScope::Streaming.serves("3dtiles/tiles/0.glb"));
    assert!(ServeScope::Streaming.serves("trees.json"));
    assert!(!ServeScope::Streaming.serves("buildings.3tz"));
    assert!(!ServeScope::Streaming.serves("ml_ground_truth.jsonl"));
    assert_eq!(
        ServeScope::parse(ServeScope::Vector.as_str()),
        Some(ServeScope::Vector)
    );
}

#[test]
fn building_meshes_are_written_only_for_an_entry_that_asks() {
    let plain =
        list_of(r#"{"slug": "a", "bbox": [4.47, 51.91, 4.49, 51.92], "sources": ["overture"]}"#)
            .expect("list");
    assert!(!plain.regions[0].building_meshes);
    let json = serde_json::to_string(&plain.regions[0]).expect("json");
    assert!(!json.contains("building_meshes"), "{json}");

    let asked = list_of(
        r#"{"slug": "a", "bbox": [4.47, 51.91, 4.49, 51.92], "sources": ["overture"], "building_meshes": true}"#,
    )
    .expect("list");
    assert!(asked.regions[0].building_meshes);
}
