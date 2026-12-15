use super::*;
use crate::ResourceAccess;
use crate::panel::PanelJob;
use earth3d_publish::library::{Library, route::Options};

#[test]
fn date_line_has_no_transpacific_segment_and_a_short_gap_splits_the_chord() {
    let a = [179.99, 50.];
    let b = [-179.99, 50.];
    let p = Projection::fit([a, b].into_iter()).unwrap();
    assert!(p.xy(a)[0] < p.xy(b)[0]);
    assert!(!p.crosses_seam(p.xy(a), p.xy(b)));
    let route = [
        Sample {
            position: a,
            distance_m: 0.,
        },
        Sample {
            position: b,
            distance_m: 1600.,
        },
    ];
    let parts = spans(
        &route,
        &[Gap {
            start_m: 702.,
            end_m: 704.,
        }],
    )
    .unwrap();
    assert_eq!(parts.len(), 3);
    assert!(parts[1].missing && !parts[0].missing && !parts[2].missing);
    assert!(parts[1].b[0].abs() > 179.9);
    assert_eq!(parts[0].b, parts[1].a);
    assert_eq!(parts[1].b, parts[2].a);
}

#[test]
fn flight_hub_uses_efb_coordinates_and_never_saves_the_flight_to_an_empty_library() {
    use sim_maplibre::{FixId, FlightPlan, RouteFix};
    let temp = tempfile::tempdir().unwrap();
    let lib = Library::new(temp.path(), temp.path());
    let mut panel = ResourcePanel::default();
    let flight = FlightPlan {
        origin: Some([40.75, -73.99]),
        fixes: vec![RouteFix {
            id: FixId(12),
            ident: "PRIVATE-NAME".into(),
            lat_deg: 42.36,
            lon_deg: -71.01,
            altitude_m: Some(50.),
        }],
    };
    let job: PanelJob = panel.load_flight(&flight, Options::default()).unwrap();
    assert!(panel.load_flight(&flight, Options::default()).is_none());
    let snapshot = job
        .run_blocking(&lib, None, ResourceAccess::Offline)
        .unwrap();
    assert!(panel.finish(Ok(snapshot)).is_none());
    let c = panel.coverage.as_ref().unwrap();
    assert_eq!(c.samples[0].position, [-73.99, 40.75]);
    let report = c.installed.as_ref().unwrap();
    assert_eq!(report.ground_gaps[0].end_m, report.length_m);
    assert_eq!(report.vector_gaps[0].end_m, report.length_m);
    let raw = serde_json::to_string(report).unwrap();
    assert!(!raw.contains("PRIVATE-NAME") && !raw.contains("-73.99"));
    panel.draw([1120, 680], None, true).unwrap();
    assert!(
        !panel
            .hits
            .iter()
            .any(|h| matches!(h.control, Control::InstallRoute | Control::CheckGround))
    );
    assert!(std::fs::read_dir(temp.path()).unwrap().next().is_none());
}

#[test]
fn clipping_and_concavity_exclude_clicks_within_a_regions_bounding_box() {
    let target = Hit {
        control: Control::Row(0),
        bounds: [10., 10., 90., 90.],
        polygon: vec![
            [0., 0.],
            [100., 0.],
            [100., 40.],
            [40., 40.],
            [40., 100.],
            [0., 100.],
            [0., 0.],
        ],
    };
    assert!(target.contains([20., 90.]) && target.contains([90., 20.]));
    assert!(!target.contains([80., 80.]));
    assert!(!target.contains([5., 30.]));
}

#[test]
fn display_budget_preserves_both_edges_of_a_short_gap_on_a_long_route() {
    let route: Vec<Sample> = (0..50_001)
        .map(|n| Sample {
            position: [f64::from(n) * 0.001, 45.],
            distance_m: f64::from(n) * 80.,
        })
        .collect();
    let parts = spans(
        &route,
        &[Gap {
            start_m: 789432.,
            end_m: 789433.,
        }],
    )
    .unwrap();
    assert!(parts.len() < 650);
    let gap = parts.iter().find(|s| s.missing).unwrap();
    assert!((gap.a[0] - 789432. / 80000.).abs() < 1e-10);
    assert!((gap.b[0] - 789433. / 80000.).abs() < 1e-10);
}

#[test]
fn gap_labels_never_show_negative_zero_or_round_small_gaps_away() {
    assert_eq!(gap_label(&[]), "NO GAPS");
    assert_eq!(
        gap_label(&[Gap {
            start_m: 10.,
            end_m: 10.4
        }]),
        "1 GAP   1 M MISSING"
    );
    assert_eq!(
        gap_label(&[Gap {
            start_m: 10.,
            end_m: 2510.
        }]),
        "1 GAP   2.5 KM MISSING"
    );
}
