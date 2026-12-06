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
        lanes: LaneLayout::default(),
        level: 0,
        osm_way_id: None,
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

/// Little-endian WKB `LineString` running east from `(lon0, lat)` in `n` equal steps.
fn wkb_line(lon0: f64, lat: f64, n: u32) -> Vec<u8> {
    let mut out = vec![1_u8];
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&(n + 1).to_le_bytes());
    for i in 0..=n {
        out.extend_from_slice(&(lon0 + f64::from(i) * 1e-3).to_le_bytes());
        out.extend_from_slice(&lat.to_le_bytes());
    }
    out
}

/// One `transportation/segment` row whose geometry derives from `ways` (`record_id`,
/// `between`), plus a `/routes` attribution that must not be read as a geometry source.
fn segment_batch(class: &str, ways: &[(&str, (f64, f64))]) -> arrow_array::RecordBatch {
    use arrow_array::types::Float64Type;
    use arrow_array::{ArrayRef, BinaryArray, ListArray, RecordBatch, StringArray, StructArray};
    use arrow_schema::{DataType, Field};
    use std::sync::Arc;

    let mut property = vec![Some("/routes")];
    let mut record = vec![Some("r1676445@206")];
    let mut between = vec![None];
    for (id, (a, b)) in ways {
        property.push(Some(""));
        record.push(Some(*id));
        between.push(Some(vec![Some(*a), Some(*b)]));
    }
    let n = record.len() as i32;
    let between = ListArray::from_iter_primitive::<Float64Type, _, _>(between);
    let sources = StructArray::from(vec![
        (
            Arc::new(Field::new("property", DataType::Utf8, true)),
            Arc::new(StringArray::from(property)) as ArrayRef,
        ),
        (
            Arc::new(Field::new("record_id", DataType::Utf8, true)),
            Arc::new(StringArray::from(record)) as ArrayRef,
        ),
        (
            Arc::new(Field::new("between", between.data_type().clone(), true)),
            Arc::new(between) as ArrayRef,
        ),
    ]);
    let field = Arc::new(Field::new_list_field(sources.data_type().clone(), true));
    let sources = ListArray::try_new(
        field,
        arrow_buffer::OffsetBuffer::new(vec![0_i32, n].into()),
        Arc::new(sources),
        None,
    )
    .expect("sources list");
    let wkb = wkb_line(4.47, 51.91, 10);
    RecordBatch::try_from_iter(vec![
        ("id", Arc::new(StringArray::from(vec!["seg"])) as ArrayRef),
        (
            "subtype",
            Arc::new(StringArray::from(vec!["road"])) as ArrayRef,
        ),
        (
            "class",
            Arc::new(StringArray::from(vec![class])) as ArrayRef,
        ),
        (
            "geometry",
            Arc::new(BinaryArray::from(vec![wkb.as_slice()])) as ArrayRef,
        ),
        ("sources", Arc::new(sources) as ArrayRef),
    ])
    .expect("batch")
}

fn decode(batch: &arrow_array::RecordBatch, tags: Option<&LaneTagIndex>) -> Vec<RoadSegment> {
    let bbox = GeoBbox {
        min_lon: 4.4,
        min_lat: 51.9,
        max_lon: 4.5,
        max_lat: 51.95,
    };
    let opts = RoadIngestOptions {
        skip_bridges: false,
        lane_tags: tags,
    };
    let mut out = OvertureSegments::default();
    decode_segment_batch(batch, bbox, opts, &mut out);
    out.roads
}

#[test]
fn a_segment_is_cut_and_painted_by_the_ways_it_derives_from() {
    // Coolsingel in Rotterdam: a two-way stretch, a stretch with one forward lane of three,
    // and an untagged remainder; the fourth way repeats the third's layout.
    let tags = crate::osm_lanes::parse_lane_tags_json(
        br#"{"elements":[
          {"type":"way","id":7523402,"tags":{"highway":"tertiary","lanes":"2"}},
          {"type":"way","id":130303139,"tags":{"highway":"tertiary","lanes":"3","lanes:forward":"1"}},
          {"type":"way","id":666374660,"tags":{"highway":"tertiary","lanes":"3","oneway":"yes"}},
          {"type":"way","id":666374661,"tags":{"highway":"tertiary","lanes":"3","oneway":"yes"}}]}"#,
        "t",
    )
    .expect("tags");
    let batch = segment_batch(
        "tertiary",
        &[
            ("w7523402@4", (0.0, 0.3)),
            ("w130303139@9", (0.3, 0.5)),
            ("w666374660@2", (0.5, 0.7)),
            ("w666374661@1", (0.7, 0.9)),
            ("w99@1", (0.9, 1.0)),
        ],
    );
    let roads = decode(&batch, Some(&tags));
    let got: Vec<(Option<i64>, u8, u8, bool, bool)> = roads
        .iter()
        .map(|r| {
            (
                r.osm_way_id,
                r.lanes.total,
                r.lanes.backward,
                r.is_oneway,
                r.lanes.is_tagged(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (Some(7_523_402), 2, 1, false, true),
            (Some(130_303_139), 3, 2, false, true),
            // Two ways with the same layout stay one ribbon.
            (Some(666_374_660), 3, 0, true, true),
            // A way the lane fetch did not return keeps the class default, visibly untagged.
            (Some(99), 2, 1, false, false),
        ]
    );
    let widths: Vec<f32> = roads.iter().map(|r| r.width_m).collect();
    assert!((widths[0] - 6.4).abs() < 1e-4 && (widths[1] - 9.6).abs() < 1e-4);
    assert!((widths[3] - 8.0).abs() < 1e-4, "class default {widths:?}");
    // Pieces abut: texture distance runs on across the cuts.
    assert!(roads[1].v_start_m > 0.0 && roads[2].v_start_m > roads[1].v_start_m);
}

#[test]
fn without_lane_tags_a_segment_stays_one_default_ribbon() {
    let batch = segment_batch(
        "tertiary",
        &[("w7523402@4", (0.0, 0.3)), ("w130303139@9", (0.3, 1.0))],
    );
    let roads = decode(&batch, None);
    assert_eq!(roads.len(), 1);
    assert!(!roads[0].lanes.is_tagged());
    assert_eq!(roads[0].osm_way_id, Some(130_303_139));
}

/// `batch` with a `level_rules` column putting `(value, between)` on its one row.
fn with_level_rule(
    batch: &arrow_array::RecordBatch,
    value: i32,
    between: (f64, f64),
) -> arrow_array::RecordBatch {
    use arrow_array::types::Float64Type;
    use arrow_array::{ArrayRef, Int32Array, ListArray, RecordBatch, StructArray};
    use arrow_schema::{DataType, Field};
    use std::sync::Arc;

    let between = ListArray::from_iter_primitive::<Float64Type, _, _>(vec![Some(vec![
        Some(between.0),
        Some(between.1),
    ])]);
    let rule = StructArray::from(vec![
        (
            Arc::new(Field::new("value", DataType::Int32, true)),
            Arc::new(Int32Array::from(vec![value])) as ArrayRef,
        ),
        (
            Arc::new(Field::new("between", between.data_type().clone(), true)),
            Arc::new(between) as ArrayRef,
        ),
    ]);
    let field = Arc::new(Field::new_list_field(rule.data_type().clone(), true));
    let rules = ListArray::try_new(
        field,
        arrow_buffer::OffsetBuffer::new(vec![0_i32, 1].into()),
        Arc::new(rule),
        None,
    )
    .expect("level list");
    let schema = batch.schema();
    let mut columns: Vec<(String, ArrayRef)> = schema
        .fields()
        .iter()
        .zip(batch.columns())
        .map(|(f, c)| (f.name().clone(), c.clone()))
        .collect();
    columns.push(("level_rules".to_string(), Arc::new(rules) as ArrayRef));
    RecordBatch::try_from_iter(columns).expect("batch")
}

#[test]
fn a_sunken_road_is_drawn_and_only_its_roofed_ways_are_hidden() {
    // A road mapped one layer down: an open cutting, a short tunnel, an open cutting again,
    // then a stretch under a cover.
    let tags = crate::osm_lanes::parse_lane_tags_json(
        br#"{"elements":[
          {"type":"way","id":1,"tags":{"highway":"secondary","lanes":"2","layer":"-1"}},
          {"type":"way","id":2,"tags":{"highway":"secondary","lanes":"2","layer":"-1","tunnel":"yes"}},
          {"type":"way","id":3,"tags":{"highway":"secondary","lanes":"2","layer":"-1"}},
          {"type":"way","id":4,"tags":{"highway":"secondary","lanes":"2","layer":"-1","covered":"yes"}}]}"#,
        "t",
    )
    .expect("tags");
    let batch = with_level_rule(
        &segment_batch(
            "secondary",
            &[
                ("w1@1", (0.0, 0.4)),
                ("w2@1", (0.4, 0.6)),
                ("w3@1", (0.6, 0.8)),
                ("w4@1", (0.8, 1.0)),
            ],
        ),
        -1,
        (0.0, 1.0),
    );
    let bbox = GeoBbox {
        min_lon: 4.4,
        min_lat: 51.9,
        max_lon: 4.5,
        max_lat: 51.95,
    };
    let mut out = OvertureSegments::default();
    let opts = RoadIngestOptions {
        skip_bridges: false,
        lane_tags: Some(&tags),
    };
    decode_segment_batch(&batch, bbox, opts, &mut out);
    let drawn: Vec<(Option<i64>, i8)> = out.roads.iter().map(|r| (r.osm_way_id, r.level)).collect();
    assert_eq!(drawn, vec![(Some(1), -1), (Some(3), -1)]);
    let hidden: Vec<&[i64]> = out
        .flagged
        .iter()
        .map(|f| f.osm_way_ids.as_slice())
        .collect();
    assert_eq!(
        hidden,
        vec![&[2_i64][..], &[4_i64][..]],
        "the tunnel between the cuttings and the covered end"
    );

    // With no tags to tell a cutting from an unmapped tunnel, the whole range stays hidden.
    let mut blind = OvertureSegments::default();
    let opts = RoadIngestOptions {
        skip_bridges: false,
        lane_tags: None,
    };
    decode_segment_batch(&batch, bbox, opts, &mut blind);
    assert!(blind.roads.is_empty());
    assert_eq!(blind.flagged.len(), 1);
}
