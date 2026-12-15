use super::*;

fn parse(args: &[&str]) -> Result<ArgMatches, clap::Error> {
    build_cli().try_get_matches_from(std::iter::once("earth3d").chain(args.iter().copied()))
}

#[test]
fn command_definitions_are_consistent() {
    build_cli().debug_assert();
}

#[test]
fn export_catalog_takes_exactly_one_origin() {
    assert!(parse(&["export-catalog", "--out-dir", "o"]).is_err());
    assert!(parse(&["export-catalog", "--out-dir", "o", "--dist", "d"]).is_ok());
    assert!(parse(&["export-catalog", "--out-dir", "o", "--from-catalog", "u"]).is_ok());
    assert!(
        parse(&[
            "export-catalog",
            "--out-dir",
            "o",
            "--dist",
            "d",
            "--remote-base",
            "u"
        ])
        .is_err()
    );
}

#[test]
fn a_region_list_build_refuses_flags_the_list_records() {
    let list = concat!(env!("CARGO_MANIFEST_DIR"), "/../../regions.json");
    for extra in [
        ["--sources", "overture"],
        ["--bbox", "1,2,3,4"],
        ["--clip-polygon", "manhattan-corridor"],
    ] {
        let mut args = vec!["build-region", "--from", list, "--slug", "rotterdam-centre"];
        args.extend(["--out-dir", "unused"]);
        args.extend(extra);
        let matches = parse(&args).expect("parse");
        let err = dispatch(&matches).expect_err("flag must be refused before any build");
        assert!(
            err.to_string().contains("cannot be combined with --from"),
            "{err}"
        );
    }
    let no_slug = parse(&["build-region", "--from", list, "--out-dir", "unused"]).expect("parse");
    assert!(
        dispatch(&no_slug)
            .expect_err("slug")
            .to_string()
            .contains("--slug")
    );
}

#[test]
fn every_region_of_the_repository_list_has_a_plan_row() {
    let list = concat!(env!("CARGO_MANIFEST_DIR"), "/../../regions.json");
    for format in ["github-matrix", "json", "slugs", "tsv"] {
        let matches = parse(&["regions-plan", "--file", list, "--format", format]).expect("parse");
        dispatch(&matches).expect("plan");
    }
}

#[test]
fn library_subscription_chooses_one_transport_and_read_chooses_one_archive() {
    let request = [
        "library",
        "subscribe",
        "--app",
        "viewer",
        "--region",
        "example",
    ];
    assert!(parse(&request).is_err());
    assert!(parse(&[&request[..], &["--from-app", "simulator"]].concat()).is_ok());
    assert!(
        parse(
            &[
                &request[..],
                &["--from-app", "simulator", "--publisher", "dist"]
            ]
            .concat()
        )
        .is_err()
    );
    let range = [
        "library", "read", "--app", "viewer", "--region", "example", "--offset", "0", "--length",
        "127",
    ];
    assert!(parse(&[&range[..], &["--path", "/data/example/buildings.pmtiles"]].concat()).is_ok());
    assert!(
        parse(
            &[
                &range[..],
                &[
                    "--format",
                    "mvt",
                    "--path",
                    "/data/example/buildings.pmtiles"
                ]
            ]
            .concat()
        )
        .is_err()
    );
}

#[test]
fn bare_earth_only_runs_with_the_offline_ground_builder() {
    let mut args = vec!["build-region", "--out-dir", "unused"];
    let opts = parse(&args).unwrap();
    assert!(
        !opts
            .subcommand_matches("build-region")
            .unwrap()
            .get_flag("usgs-3dep")
    );
    args.push("--usgs-3dep");
    assert_eq!(
        parse(&args).unwrap_err().kind(),
        clap::error::ErrorKind::MissingRequiredArgument
    );
    args.push("--usgs-ground");
    assert!(parse(&args).is_ok());
}

#[test]
fn library_budget_is_only_for_publisher_transfers() {
    let subscribe = [
        "library",
        "subscribe",
        "--app",
        "viewer",
        "--region",
        "example",
        "--transfer-bytes",
        "123",
    ];
    assert!(parse(&[&subscribe[..], &["--from-app", "simulator"]].concat()).is_err());
    assert!(parse(&[&subscribe[..], &["--publisher", "dist"]].concat()).is_ok());
    let refresh = [
        "library",
        "refresh",
        "--app",
        "viewer",
        "--publisher",
        "dist",
        "--transfer-bytes",
    ];
    assert!(parse(&[&refresh[..], &["0"]].concat()).is_ok());
    assert!(parse(&[&refresh[..], &["invalid"]].concat()).is_err());
}

#[test]
fn route_download_requires_explicit_install_and_local_metadata() {
    let base = [
        "library",
        "route",
        "--app",
        "simulate",
        "--geojson",
        "flight.json",
    ];
    let accepts = |extra: &[&str]| parse(&[base.as_slice(), extra].concat()).is_ok();
    assert!(accepts(&[]));
    assert!(!accepts(&["--install"]));
    assert!(!accepts(&["--fit-quota"]));
    assert!(accepts(&["--index", "snapshot"]));
    assert!(!accepts(&["--index", "snapshot", "--publisher", "files"]));
    assert!(!accepts(&[
        "--index",
        "snapshot",
        "--transfer-bytes",
        "1024"
    ]));
    assert!(accepts(&[
        "--index",
        "snapshot",
        "--install",
        "--publisher",
        "files",
        "--transfer-bytes",
        "1024",
        "--fit-quota"
    ]));
}

#[test]
fn offline_interests_never_accept_a_publisher_or_transfer_budget() {
    let refresh = ["library", "refresh", "--app", "sim"];
    assert!(parse(&refresh).is_err());
    let local = [&refresh[..], &["--offline"]].concat();
    assert!(parse(&local).is_ok());
    assert!(parse(&[&local[..], &["--publisher", "dist"]].concat()).is_err());
    assert!(parse(&[&local[..], &["--transfer-bytes", "30"]].concat()).is_err());
    let want = [
        "library", "want", "--app", "sim", "--region", "nyc", "--scope", "compact",
    ];
    assert!(parse(&want).is_ok());
    assert!(parse(&[&want[..], &["--publisher", "dist"]].concat()).is_err());
    assert!(parse(&["library", "interests", "--app", "sim"]).is_ok());
}

#[test]
fn library_status_can_scope_usage_without_changing_the_global_default() {
    assert!(parse(&["library", "status"]).is_ok());
    assert!(parse(&["library", "status", "--app", "simulate"]).is_ok());
    assert!(parse(&["library", "status", "--app"]).is_err());
}

#[test]
fn delivery_pricing_needs_both_rates_and_explicit_reporting() {
    let args = ["library", "status"];
    let parse_with = |extra: &[&str]| parse(&[&args[..], extra].concat());
    let prices = [
        "--traffic",
        "--usd-per-gb",
        "0.05",
        "--usd-per-million-gets",
        "2",
    ];
    assert!(parse_with(&["--traffic"]).is_ok());
    assert!(parse_with(&prices).is_ok());
    assert!(parse_with(&prices[1..]).is_err());
    assert!(parse_with(&prices[..3]).is_err());
    assert!(parse_with(&["--traffic", "--usd-per-million-gets", "1"]).is_err());
    assert!(parse_with(&["--traffic", "--flight-hours", "1"]).is_err());
    assert!(parse_with(&[&prices[..], &["--flight-hours", "0.4"]].concat()).is_ok());
    for n in ["-1", "NaN", "inf", "0"] {
        assert!(parse_with(&[&prices[..], &["--flight-hours", n]].concat()).is_err());
    }
    assert!(
        parse_with(&[
            "--traffic",
            "--usd-per-gb",
            "NaN",
            "--usd-per-million-gets",
            "2"
        ])
        .is_err()
    );
}

#[test]
fn mesh_refinement_is_an_explicit_archive_request() {
    use cmd_build::MeshOutput;
    let flags = |extra: &[&str]| {
        let mut args = vec!["build-region", "--out-dir", "region"];
        args.extend_from_slice(extra);
        parse(&args).unwrap().remove_subcommand().unwrap().1
    };
    let plain = flags(&[]);
    assert!(matches!(
        MeshOutput::from_flags(&plain, false),
        MeshOutput::Off
    ));
    assert!(matches!(
        MeshOutput::from_flags(&plain, true),
        MeshOutput::Fixed
    ));
    let fixed = flags(&["--building-meshes"]);
    assert!(matches!(
        MeshOutput::from_flags(&fixed, false),
        MeshOutput::Fixed
    ));
    let refined = flags(&["--refine-mesh-tiles"]);
    assert!(matches!(
        MeshOutput::from_flags(&refined, false),
        MeshOutput::Refined
    ));
    assert!(matches!(
        MeshOutput::from_flags(&refined, true),
        MeshOutput::Refined
    ));
}

#[test]
fn skyline_selects_one_unambiguous_mesh_layout() {
    let flags = ["build-region", "--out-dir", "region", "--mesh-skyline"];
    let m = parse(&flags).unwrap().remove_subcommand().unwrap().1;
    for requested in [true, false] {
        assert!(matches!(
            cmd_build::MeshOutput::from_flags(&m, requested),
            cmd_build::MeshOutput::Skyline
        ));
    }
    let mut conflict = flags.to_vec();
    conflict.push("--refine-mesh-tiles");
    assert_eq!(
        parse(&conflict).unwrap_err().kind(),
        clap::error::ErrorKind::ArgumentConflict
    );
}
