use earth3d_core::{ImageryLayer, SourceProvenance, ViewerHints};

use super::attribution_for;

fn prov(source: &str) -> SourceProvenance {
    SourceProvenance {
        source: source.to_string(),
        license: "test".to_string(),
        reference: String::new(),
        feature_count: 1,
    }
}

fn viewer(imagery_credit: Option<&str>) -> ViewerHints {
    ViewerHints {
        origin: [4.48, 51.91],
        terrain_bounds: [4.4, 51.8, 4.6, 52.0],
        imagery: imagery_credit
            .map(|c| ImageryLayer {
                id: "pdok-luchtfoto-hr".to_string(),
                url_template: "https://example.invalid/{z}/{x}/{y}.jpeg".to_string(),
                min_zoom: 0,
                max_zoom: 21,
                bounds: None,
                attribution: c.to_string(),
            })
            .into_iter()
            .collect(),
        presets: Vec::new(),
        city_model: Vec::new(),
    }
}

#[test]
fn rotterdam_build_credits_3dbag_and_never_nyc() {
    let sources = [
        prov("overture-maps-buildings"),
        prov("3dbag"),
        prov("osm-overpass+overture-infrastructure"),
        prov("overture-maps-transportation"),
        prov("aws-terrarium-dem-z13"),
        prov("aws-terrarium-dem-z12"),
        prov("pdok-luchtfoto-hr-roof-colour"),
    ];
    let line = attribution_for(
        &sources,
        &viewer(Some("Beeldmateriaal.nl / PDOK (CC-BY 4.0)")),
    );
    assert!(line.contains("3DBAG by tudelft3d and 3DGI"), "{line}");
    assert!(line.contains("Beeldmateriaal.nl / PDOK"), "{line}");
    assert!(
        !line.contains("NYC") && !line.contains("New York"),
        "{line}"
    );
    for credit in [
        "Overture Maps Foundation",
        "OpenStreetMap contributors",
        "Terrarium DEM",
    ] {
        assert_eq!(
            line.matches(credit).count(),
            1,
            "{credit} exactly once: {line}"
        );
    }
    assert!(
        line.find("Overture").unwrap_or(usize::MAX) < line.find("3DBAG").unwrap_or(0),
        "stable first-use order: {line}"
    );
}

#[test]
fn plateau_credit_names_the_ministry_links_the_project_and_notes_processing() {
    let without = attribution_for(&[prov("overture-maps-buildings")], &viewer(None));
    assert!(!without.contains("PLATEAU"), "{without}");
    let with = attribution_for(
        &[prov("overture-maps-buildings"), prov("plateau")],
        &viewer(None),
    );
    assert!(
        with.contains(
            "国土交通省 Project PLATEAU (https://www.mlit.go.jp/plateau/) を加工して作成"
        ),
        "{with}"
    );
    assert!(!with.contains("3DBAG") && !with.contains("NYC"), "{with}");
}

#[test]
fn nyc_credit_appears_only_with_nyc_sources() {
    let without = attribution_for(&[prov("overture-maps-buildings")], &viewer(None));
    assert!(!without.contains("NYC Open Data"), "{without}");
    assert!(!without.contains("3DBAG"), "{without}");
    let with = attribution_for(
        &[
            prov("overture-maps-buildings"),
            prov("nyc-citygml-3d"),
            prov("nyc-opendata-footprints"),
        ],
        &viewer(None),
    );
    assert_eq!(with.matches("NYC Open Data").count(), 1, "{with}");
}

#[test]
fn every_tree_collection_is_credited() {
    for id in ["overture-maps-land-trees", "overture-maps-landuse-trees"] {
        let line = attribution_for(&[prov(id)], &viewer(None));
        assert!(line.contains("Overture Maps Foundation"), "{id}: {line}");
        assert!(line.contains("OpenStreetMap contributors"), "{id}: {line}");
        assert!(!line.contains("ESA WorldCover"), "{id}: {line}");
    }
    let cover = attribution_for(&[prov("overture-maps-landcover-trees")], &viewer(None));
    assert!(cover.contains("ESA WorldCover"), "{cover}");
}

fn archive_stats(size_bytes: u64) -> earth3d_pack::PmtilesBuildStats {
    earth3d_pack::PmtilesBuildStats {
        tile_count: 1,
        size_bytes,
        sha256_hex: "00".to_string(),
        vector_layers: Vec::new(),
    }
}

fn manifest_with(meshes: Option<&earth3d_pack::PmtilesBuildStats>) -> earth3d_core::RegionManifest {
    let tz_stats = earth3d_pack::Tiles3dBuildStats {
        glb_count: 1,
        tz_size_bytes: 1,
        tz_sha256_hex: "00".to_string(),
        tileset_size_bytes: 1,
        tileset_sha256_hex: "00".to_string(),
    };
    super::build_region_manifest(super::ManifestInputs {
        region_id: "test",
        bbox: earth3d_core::GeoBbox::new(4.47, 51.91, 4.49, 51.92).expect("bbox"),
        footprint: &[],
        sources: vec![prov("overture-maps-buildings")],
        fused: &[],
        airport_clipped: 0,
        network: Default::default(),
        pm_stats: &archive_stats(7),
        mesh_stats: meshes,
        tz_stats: &tz_stats,
        ml_size: 0,
        ml_sha: "00".to_string(),
        viewer: viewer(None),
    })
}

#[test]
fn the_mesh_archive_is_listed_only_for_a_build_that_wrote_it() {
    let kinds = |manifest: &earth3d_core::RegionManifest| -> Vec<earth3d_core::ArtifactKind> {
        manifest.artifacts.iter().map(|a| a.kind).collect()
    };
    let without = manifest_with(None);
    assert!(!kinds(&without).contains(&earth3d_core::ArtifactKind::MeshPmtiles));

    let stats = archive_stats(1_442_012);
    let with = manifest_with(Some(&stats));
    let mesh = with
        .artifacts
        .iter()
        .find(|a| a.kind == earth3d_core::ArtifactKind::MeshPmtiles)
        .expect("mesh artifact");
    assert_eq!(mesh.path, "landmarks.pmtiles");
    assert_eq!(mesh.size_bytes, 1_442_012);
    assert_eq!(with.artifacts.len(), without.artifacts.len() + 1);
}
