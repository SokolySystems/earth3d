use super::*;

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
    for (min_zoom, max_zoom, want) in [(12, 15, 14), (15, 15, 15), (0, 0, 0), (8, 10, 9)] {
        let profile = ArchiveProfile {
            min_zoom,
            max_zoom,
            max_tile_bytes: Some(1),
            mlt_layer_tag: Some(2),
        };
        assert_eq!(mesh_zoom(&profile), want);
    }
}
