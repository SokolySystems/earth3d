use super::*;

#[test]
fn empty_parent_fallback_requires_both_mesh_levels() {
    for (min, max) in [(15, 16), (15, 15), (16, 16), (14, 16), (15, 17)] {
        let mut style = offline_style(&SceneryEndpoints::catalog(14, 14)).unwrap();
        assert!(!skyline::accepts(&style));
        let spec = json!({
            "type":"vector", "tiles":[crate::preview::cities::TEMPLATE], "minzoom":min, "maxzoom":max
        });
        style
            .add_source("earth3d", serde_json::from_value(spec).unwrap())
            .unwrap();
        assert_eq!(skyline::accepts(&style), (min, max) == (15, 16));
    }
}

#[test]
fn only_known_mesh_encoding_and_bounded_payloads_are_admitted() {
    let profile = ArchiveProfile {
        min_zoom: 12,
        max_zoom: 15,
        max_tile_bytes: Some(2048),
        mlt_layer_tag: Some(2),
    };
    assert!(compatible_mesh(&profile, 2048));
    assert!(!compatible_mesh(&profile, 2047));
    for tag in [None, Some(1), Some(3)] {
        assert!(!compatible_mesh(
            &ArchiveProfile {
                mlt_layer_tag: tag,
                ..profile
            },
            2048
        ));
    }
    for size in [None, Some(0), Some(u64::MAX)] {
        assert!(!compatible_mesh(
            &ArchiveProfile {
                max_tile_bytes: size,
                ..profile
            },
            2048
        ));
    }
    assert!(!compatible_mesh(
        &ArchiveProfile {
            min_zoom: 16,
            ..profile
        },
        2048
    ));
    assert!(!compatible_mesh(
        &ArchiveProfile {
            max_zoom: 31,
            ..profile
        },
        2048
    ));
}

#[test]
fn one_mesh_level_always_stays_inside_the_declared_archive() {
    for (min_zoom, max_zoom, want) in [
        (12, 15, 14),
        (12, 16, 14),
        (12, 17, 14),
        (15, 17, 15),
        (15, 15, 15),
        (0, 0, 0),
        (8, 10, 9),
    ] {
        let profile = ArchiveProfile {
            min_zoom,
            max_zoom,
            max_tile_bytes: Some(1),
            mlt_layer_tag: Some(2),
        };
        assert_eq!(mesh_zoom(&profile), want);
    }
}

#[test]
fn compact_footprints_keep_the_height_cutoff_and_the_pitched_skyline() {
    use CockpitDeviceTier::{Browser, Desktop, Handheld};
    assert_eq!(compact_zoom(Desktop, 13, 15), 13);
    for tier in [Browser, Handheld] {
        assert_eq!(compact_zoom(tier, 13, 15), 14);
        assert_eq!(compact_zoom(tier, 12, 14), 13);
        for (base, max) in [(12, 15), (14, 16), (14, 15), (15, 15), (0, 0)] {
            assert_eq!(compact_zoom(tier, base, max), base);
        }
    }
}

impl NativeScenery {
    pub(in crate::preview) fn draw_world(&self) -> &maplibre::tcs::world::World {
        &self.map.context().world
    }
}
