use super::*;

fn ids(min_lon: f64, min_lat: f64, max_lon: f64, max_lat: f64) -> Vec<&'static str> {
    let bbox = GeoBbox::new(min_lon, min_lat, max_lon, max_lat).expect("bbox");
    city_models_for_bbox(&bbox)
        .into_iter()
        .map(|s| s.id)
        .collect()
}

#[test]
fn central_rotterdam_resolves_to_the_municipal_model() {
    assert_eq!(ids(4.465, 51.903, 4.500, 51.925), ["rotterdam-3d"]);
}

#[test]
fn places_without_a_published_model_resolve_to_none() {
    assert!(ids(4.88, 52.36, 4.91, 52.38).is_empty(), "Amsterdam");
    assert!(ids(-74.02, 40.70, -73.97, 40.75).is_empty(), "Manhattan");
    assert!(ids(139.765, 35.676, 139.792, 35.694).is_empty(), "Tokyo");
}

#[test]
fn every_source_names_its_terms_and_serves_https_tilesets_once_per_role() {
    for source in CITY_MODEL_SOURCES {
        assert!(!source.license.is_empty(), "{}", source.id);
        assert!(!source.attribution.is_empty(), "{}", source.id);
        assert!(source.reference.starts_with("https://"), "{}", source.id);
        assert!(!source.coverage.is_empty(), "{}", source.id);
        for (i, layer) in source.layers.iter().enumerate() {
            assert!(layer.tileset_url.starts_with("https://"), "{}", source.id);
            let address = match layer.format {
                CityModelFormat::Tiles3d => ".json",
                CityModelFormat::I3s => "/SceneServer/layers/0",
            };
            assert!(layer.tileset_url.ends_with(address), "{}", source.id);
            let same_role = source
                .layers
                .iter()
                .skip(i + 1)
                .any(|l| l.role == layer.role);
            assert!(!same_role, "{}: two {:?} layers", source.id, layer.role);
        }
    }
}

#[test]
fn a_source_hands_out_its_layer_by_role() {
    let url = ROTTERDAM_3D
        .layer(CityModelRole::Bridges)
        .map(|l| l.tileset_url);
    assert!(url.is_some_and(|u| u.contains("69926a30")));
    assert_eq!(CityModelRole::Bridges.as_tag(), "bridges");
}

#[test]
fn lyon_resolves_to_the_metropolitan_photomesh_rehosted_in_the_store() {
    assert_eq!(
        ids(4.818, 45.748, 4.846, 45.772),
        ["grandlyon-photomesh-2023"]
    );
    let mesh = GRAND_LYON_PHOTOMESH_2023.layer(CityModelRole::Mesh);
    assert_eq!(mesh.map(|l| l.delivery), Some(CityModelDelivery::Rehost));
}

#[test]
fn helsinki_resolves_to_the_city_mesh_rehosted_at_sea_level_heights() {
    assert_eq!(
        ids(24.925, 60.158, 24.965, 60.180),
        ["helsinki-3d-mesh-2024"]
    );
    let mesh = HELSINKI_3D_MESH_2024.layer(CityModelRole::Mesh);
    assert_eq!(mesh.map(|l| l.delivery), Some(CityModelDelivery::Rehost));
    assert_eq!(
        HELSINKI_3D_MESH_2024.height_reference,
        HeightReference::SeaLevelOnEllipsoid
    );
    assert!(HELSINKI_3D_MESH_2024.attribution.contains("CC BY 4.0"));
    assert!(ids(24.60, 60.15, 24.70, 60.20).is_empty(), "Espoo");
}

#[test]
fn hamburg_resolves_to_the_state_survey_mesh_under_its_attribution_licence() {
    assert_eq!(ids(9.975, 53.538, 10.005, 53.556), ["hamburg-3d-mesh-2022"]);
    let mesh = HAMBURG_3D_MESH_2022.layer(CityModelRole::Mesh);
    assert_eq!(mesh.map(|l| l.delivery), Some(CityModelDelivery::Rehost));
    assert!(
        HAMBURG_3D_MESH_2022
            .attribution
            .contains("Freie und Hansestadt Hamburg")
    );
    assert!(ids(10.60, 53.85, 10.70, 53.90).is_empty(), "Lübeck");
}

#[test]
fn hong_kong_resolves_to_the_lands_department_mesh_with_its_ownership_notice() {
    assert_eq!(
        ids(114.150, 22.275, 114.180, 22.300),
        ["hongkong-3d-visualisation-map"]
    );
    let mesh = HONG_KONG_3D_MESH.layer(CityModelRole::Mesh);
    assert_eq!(mesh.map(|l| l.delivery), Some(CityModelDelivery::Rehost));
    // The terms require the source, DATA.GOV.HK and the Government's ownership to be named.
    for required in [
        "Lands Department",
        "DATA.GOV.HK",
        "owns the intellectual property",
    ] {
        assert!(
            HONG_KONG_3D_MESH.attribution.contains(required),
            "{required}"
        );
    }
    assert!(ids(113.52, 22.18, 113.58, 22.22).is_empty(), "Macau");
}

#[test]
fn strasbourg_resolves_to_the_metropolitan_photomesh_with_its_mandatory_credit() {
    assert_eq!(
        ids(7.735, 48.572, 7.765, 48.590),
        ["strasbourg-photomesh-2022"]
    );
    let mesh = STRASBOURG_PHOTOMESH_2022.layer(CityModelRole::Mesh);
    assert_eq!(mesh.map(|l| l.delivery), Some(CityModelDelivery::Rehost));
    assert_eq!(
        STRASBOURG_PHOTOMESH_2022.height_reference,
        HeightReference::Ellipsoidal
    );
    // The dataset page makes this sentence mandatory wherever the data is shown.
    assert!(STRASBOURG_PHOTOMESH_2022.attribution.contains(
        "Ville et Eurométropole de Strasbourg - Données produites avec le soutien du FEDER et de DataGrandEst"
    ));
    assert!(ids(7.30, 48.05, 7.40, 48.10).is_empty(), "Colmar");
}

#[test]
fn craig_towns_each_resolve_to_their_own_photomesh_under_the_regional_credit() {
    let towns = [
        (
            [4.380, 45.432, 4.400, 45.446],
            &craig::CRAIG_SAINT_ETIENNE_PHOTOMESH_2021,
            HeightReference::Ellipsoidal,
        ),
        (
            [3.417, 46.121, 3.433, 46.131],
            &craig::CRAIG_VICHY_PHOTOMESH_2021,
            HeightReference::SeaLevelOnEllipsoid,
        ),
        (
            [3.075, 45.770, 3.100, 45.785],
            &craig::CRAIG_CLERMONT_PHOTOMESH_2021,
            HeightReference::SeaLevelOnEllipsoid,
        ),
    ];
    for ([w, s, e, n], source, heights) in towns {
        assert_eq!(ids(w, s, e, n), [source.id]);
        let mesh = source.layer(CityModelRole::Mesh);
        assert_eq!(mesh.map(|l| l.delivery), Some(CityModelDelivery::Rehost));
        assert_eq!(source.height_reference, heights, "{}", source.id);
        // The metadata record makes this credit mandatory.
        assert!(
            source
                .attribution
                .contains("CRAIG - FEDER Auvergne-Rhône-Alpes - 2021")
        );
    }
    // Towns of the same record that no region of this repository covers still resolve.
    assert_eq!(
        ids(3.33, 46.55, 3.35, 46.57),
        ["craig-moulins-photomesh-2021"]
    );
    assert_eq!(
        ids(4.88, 44.92, 4.90, 44.94),
        ["craig-valence-photomesh-2021"]
    );
    let craig = CITY_MODEL_SOURCES
        .iter()
        .filter(|s| s.id.starts_with("craig-"))
        .count();
    assert_eq!(craig, 13);
    assert!(ids(3.88, 45.03, 3.90, 45.05).is_empty(), "Le Puy-en-Velay");
}

#[test]
fn potsdam_resolves_to_the_brandenburg_survey_meshes_under_their_credit() {
    assert_eq!(
        ids(13.040, 52.392, 13.075, 52.410),
        ["brandenburg-3d-meshes"]
    );
    let mesh = BRANDENBURG_3D_MESHES.layer(CityModelRole::Mesh);
    assert_eq!(mesh.map(|l| l.delivery), Some(CityModelDelivery::Rehost));
    assert!(
        BRANDENBURG_3D_MESHES
            .attribution
            .contains("GeoBasis-DE/LGB")
    );
    assert!(BRANDENBURG_3D_MESHES.attribution.contains("dl-de/by-2-0"));
    // Berlin lies inside the service's root and outside what it holds.
    assert!(ids(13.38, 52.50, 13.42, 52.53).is_empty(), "Berlin");
}

#[test]
fn every_registered_layer_fits_the_scene_without_a_vertical_correction() {
    // A layer drawn beside generated terrain must share its sea-level convention; only a
    // whole-scene mesh may carry true ellipsoidal heights.
    for source in CITY_MODEL_SOURCES {
        for layer in source.layers {
            assert!(
                source.height_reference.fits_scene(layer.role),
                "{}: {:?} layer with {:?} heights",
                source.id,
                layer.role,
                source.height_reference
            );
        }
    }
    assert!(!HeightReference::Ellipsoidal.fits_scene(CityModelRole::Buildings));
}

#[test]
fn registry_ids_are_unique_and_coverage_boxes_are_well_formed() {
    for (i, source) in CITY_MODEL_SOURCES.iter().enumerate() {
        let repeated = CITY_MODEL_SOURCES
            .iter()
            .skip(i + 1)
            .any(|s| s.id == source.id);
        assert!(!repeated, "{} is registered twice", source.id);
        assert!(!source.layers.is_empty(), "{}", source.id);
        for c in source.coverage {
            let valid = GeoBbox::new(c.min_lon, c.min_lat, c.max_lon, c.max_lat).is_some()
                && (-180.0..=180.0).contains(&c.min_lon)
                && (-180.0..=180.0).contains(&c.max_lon)
                && (-90.0..=90.0).contains(&c.min_lat)
                && (-90.0..=90.0).contains(&c.max_lat);
            assert!(valid, "{}: coverage {c:?}", source.id);
        }
    }
}

#[test]
fn object_layers_are_mirrored_and_whole_scene_meshes_are_not() {
    // Dropping the generated buildings, bridges and trees a layer covers needs the layer's
    // triangles, which only a converted layer has; an object layer delivered any other way
    // would be drawn on top of the generated one. A mesh is published as the viewer reads
    // it, and the converter places nothing on true ellipsoidal heights; only a mesh in a
    // format the viewer does not read is converted.
    for source in CITY_MODEL_SOURCES {
        for layer in source.layers {
            let whole_scene = layer.role == CityModelRole::Mesh;
            let converted = layer.delivery == CityModelDelivery::Mirror;
            let unread_by_viewers = layer.format == CityModelFormat::I3s;
            assert_eq!(
                converted,
                !whole_scene || unread_by_viewers,
                "{}: {:?} layer delivered as {:?}",
                source.id,
                layer.role,
                layer.delivery
            );
        }
    }
}

#[test]
fn delivery_tags_are_distinct() {
    let tags = [
        CityModelDelivery::Mirror.as_tag(),
        CityModelDelivery::Upstream.as_tag(),
        CityModelDelivery::Rehost.as_tag(),
    ];
    assert_eq!(tags, ["mirror", "upstream", "rehost"]);
}

#[test]
fn error_scales_only_ever_tighten_the_viewers_budget() {
    // A scale below one would draw a layer coarser than its publisher intends, and a
    // non-finite one would stop refinement altogether.
    for source in CITY_MODEL_SOURCES {
        for layer in source.layers {
            assert!(
                layer.error_scale.is_finite() && layer.error_scale >= 1.0,
                "{}: {:?} error scale {}",
                source.id,
                layer.role,
                layer.error_scale
            );
        }
    }
}

#[test]
fn a_layer_streamed_as_i3s_is_always_rewritten_for_viewers() {
    // Viewers read 3D Tiles only, so an index of, or a verbatim copy of, an I3S service
    // would show nothing.
    for source in CITY_MODEL_SOURCES {
        for layer in source.layers {
            assert!(
                layer.format != CityModelFormat::I3s || layer.delivery == CityModelDelivery::Mirror,
                "{}",
                source.id
            );
        }
    }
}

#[test]
fn central_melbourne_resolves_to_the_citys_scene_layer_under_its_credit() {
    assert_eq!(
        ids(144.960, -37.819, 144.9715, -37.810),
        [MELBOURNE_CBD_PHOTOMESH_2020.id]
    );
    let mesh = MELBOURNE_CBD_PHOTOMESH_2020
        .layer(CityModelRole::Mesh)
        .expect("mesh");
    assert_eq!(mesh.format, CityModelFormat::I3s);
    assert_eq!(mesh.delivery, CityModelDelivery::Mirror);
    // CC BY asks that the creator be named.
    assert!(
        MELBOURNE_CBD_PHOTOMESH_2020
            .attribution
            .contains("City of Melbourne")
    );
    assert!(
        ids(144.99, -37.80, 145.00, -37.79).is_empty(),
        "east of the layer"
    );
}

#[test]
fn central_riga_resolves_to_the_municipalitys_scene_layer_under_its_credit() {
    assert_eq!(
        ids(24.111, 56.9455, 24.119, 56.950),
        [RIGA_REALITY_MODEL_2022.id]
    );
    let mesh = RIGA_REALITY_MODEL_2022
        .layer(CityModelRole::Mesh)
        .expect("mesh");
    assert_eq!(mesh.format, CityModelFormat::I3s);
    assert_eq!(mesh.delivery, CityModelDelivery::Mirror);
    // CC BY asks that the creator be named.
    assert!(
        RIGA_REALITY_MODEL_2022
            .attribution
            .contains("Rīgas valstspilsētas pašvaldība")
    );
    assert!(
        ids(24.09, 56.95, 24.10, 56.96).is_empty(),
        "the old town lies west of this layer"
    );
}
