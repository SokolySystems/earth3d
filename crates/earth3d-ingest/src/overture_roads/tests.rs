use super::rules::{Piece, SegmentRules};
use super::*;

fn line() -> Vec<LonLat> {
    vec![
        LonLat { lon: 0.0, lat: 0.0 },
        LonLat {
            lon: 0.002,
            lat: 0.0,
        },
    ]
}

#[test]
fn tunnel_ranges_are_cut_and_bridges_tagged() {
    let rules = SegmentRules {
        tunnel: vec![(0.0, 0.2)],
        bridge: vec![(0.5, 0.8)],
        levels: vec![((0.5, 0.8), 1)],
        ..SegmentRules::default()
    };
    let pieces = rules.pieces(false);
    assert_eq!(
        pieces,
        vec![
            Piece {
                t0: 0.2,
                t1: 0.5,
                is_bridge: false
            },
            Piece {
                t0: 0.5,
                t1: 0.8,
                is_bridge: true
            },
            Piece {
                t0: 0.8,
                t1: 1.0,
                is_bridge: false
            },
        ]
    );
    let without_bridges = rules.pieces(true);
    assert_eq!(without_bridges.len(), 2);
    assert!(without_bridges.iter().all(|p| !p.is_bridge));
}

#[test]
fn unflagged_segment_is_one_whole_piece() {
    let pieces = SegmentRules::default().pieces(true);
    assert_eq!(
        pieces,
        vec![Piece {
            t0: 0.0,
            t1: 1.0,
            is_bridge: false
        }]
    );
    let whole_tunnel = SegmentRules {
        drop: vec![(0.0, 1.0)],
        ..SegmentRules::default()
    };
    assert!(whole_tunnel.pieces(false).is_empty());
}

#[test]
fn explicit_width_applies_to_covering_range() {
    let rules = SegmentRules {
        widths: vec![((0.0, 0.5), 9.14)],
        ..SegmentRules::default()
    };
    let first = Piece {
        t0: 0.0,
        t1: 0.4,
        is_bridge: false,
    };
    let second = Piece {
        t0: 0.6,
        t1: 1.0,
        is_bridge: false,
    };
    assert_eq!(rules.width_at(first), Some(9.14));
    assert_eq!(rules.width_at(second), None);
}

#[test]
fn pieces_keep_texture_distance_from_feature_start() {
    let piece = Piece {
        t0: 0.5,
        t1: 1.0,
        is_bridge: true,
    };
    let attrs = PieceAttrs {
        class: RoadClass::Local,
        width_m: 7.0,
        is_oneway: true,
    };
    let seg = make_piece(&line(), piece, &attrs, "s1", 3).expect("piece");
    assert!(seg.is_oneway);
    assert!((seg.v_start_m - 111.32).abs() < 0.05, "{}", seg.v_start_m);
    assert!(seg.is_bridge);
    assert_eq!(seg.id, "s1#3");
    for w in seg.points.windows(2) {
        assert!(polyline_length_m(w) <= DRAPE_STEP_M + 1e-6);
    }
}

#[test]
fn flagged_pieces_expose_tunnel_and_bridge_extents() {
    let rules = SegmentRules {
        drop: vec![(0.0, 1.0)],
        tunnel: vec![(0.0, 0.2), (0.1, 0.3)],
        bridge: vec![(0.5, 0.8)],
        levels: vec![((0.5, 0.8), 1), ((0.0, 0.3), -1)],
        ..SegmentRules::default()
    };
    let flagged = rules.flagged_pieces();
    assert_eq!(flagged.len(), 2);
    let (tunnel, is_tunnel) = flagged[0];
    assert!(is_tunnel && tunnel.t0 == 0.0 && (tunnel.t1 - 0.3).abs() < 1e-9);
    assert_eq!(rules.level_at(tunnel), -1);
    let (bridge, is_tunnel) = flagged[1];
    assert!(!is_tunnel && bridge.is_bridge && (bridge.t0 - 0.5).abs() < 1e-9);
    assert_eq!(rules.level_at(bridge), 1);
    assert!(
        rules.pieces(false).is_empty(),
        "drop hides the ground ribbon"
    );
}

/// `access_restrictions` column: row 0 = [denied backward (whole), denied backward for
/// bicycles only], row 1 = [denied backward during a time window, allowed], row 2 = [denied
/// forward on the first half].
fn access_restrictions_batch() -> arrow_array::RecordBatch {
    use arrow_array::builder::{ListBuilder, StringBuilder};
    use arrow_array::types::Float64Type;
    use arrow_array::{ArrayRef, ListArray, RecordBatch, StringArray, StructArray};
    use arrow_schema::{DataType, Field};
    use std::sync::Arc;

    let mut modes = ListBuilder::new(StringBuilder::new());
    for m in [&[][..], &["bicycle"][..], &[][..], &[][..], &[][..]] {
        for v in m {
            modes.values().append_value(v);
        }
        modes.append(true);
    }
    let when = StructArray::from(vec![
        (
            Arc::new(Field::new("heading", DataType::Utf8, true)),
            Arc::new(StringArray::from(vec![
                Some("backward"),
                Some("backward"),
                Some("backward"),
                None,
                Some("forward"),
            ])) as ArrayRef,
        ),
        (
            Arc::new(Field::new("during", DataType::Utf8, true)),
            Arc::new(StringArray::from(vec![
                None,
                None,
                Some("Mo-Fr 07:00-10:00"),
                None,
                None,
            ])) as ArrayRef,
        ),
        (
            Arc::new(Field::new(
                "mode",
                DataType::List(Arc::new(Field::new_list_field(DataType::Utf8, true))),
                true,
            )),
            Arc::new(modes.finish()) as ArrayRef,
        ),
    ]);
    let between = ListArray::from_iter_primitive::<Float64Type, _, _>(vec![
        None,
        None,
        None,
        None,
        Some(vec![Some(0.0), Some(0.5)]),
    ]);
    let rules = StructArray::from(vec![
        (
            Arc::new(Field::new("access_type", DataType::Utf8, true)),
            Arc::new(StringArray::from(vec![
                "denied", "denied", "denied", "allowed", "denied",
            ])) as ArrayRef,
        ),
        (
            Arc::new(Field::new("when", when.data_type().clone(), true)),
            Arc::new(when) as ArrayRef,
        ),
        (
            Arc::new(Field::new("between", between.data_type().clone(), true)),
            Arc::new(between) as ArrayRef,
        ),
    ]);
    let field = Arc::new(Field::new_list_field(rules.data_type().clone(), true));
    let list = ListArray::try_new(
        field,
        arrow_buffer::OffsetBuffer::new(vec![0_i32, 2, 4, 5].into()),
        Arc::new(rules),
        None,
    )
    .expect("list");
    RecordBatch::try_from_iter(vec![("access_restrictions", Arc::new(list) as ArrayRef)])
        .expect("batch")
}

#[test]
fn oneway_comes_from_unconditional_motor_heading_denials() {
    let batch = access_restrictions_batch();
    let whole = Piece {
        t0: 0.0,
        t1: 1.0,
        is_bridge: false,
    };
    let r0 = super::rules::read_segment_rules(&batch, 0);
    assert!(r0.oneway_at(whole), "plain backward denial is one-way");
    assert_eq!(r0.oneway.len(), 1, "bicycle-only denial is ignored");
    let r1 = super::rules::read_segment_rules(&batch, 1);
    assert!(!r1.oneway_at(whole), "time-windowed denial is not one-way");
    let r2 = super::rules::read_segment_rules(&batch, 2);
    let first = Piece { t1: 0.4, ..whole };
    let second = Piece { t0: 0.6, ..whole };
    assert!(r2.oneway_at(first) && !r2.oneway_at(second));
}
