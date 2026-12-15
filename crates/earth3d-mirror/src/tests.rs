use super::*;

#[test]
fn explicit_network_permissions_and_one_pairing_role_are_required() {
    commands::build().debug_assert();
    let args = [
        "earth3d-mirror",
        "serve",
        "--listen",
        "127.0.0.1:0",
        "--max-bytes",
        "1048576",
        "--hours",
        "12",
        "--rate-mib",
        "1",
        "--root",
        "maps",
        "--app",
        "earth",
        "--layer",
        "city:mesh",
        "--peer",
        "desk",
        "--allow-lan",
        "--unmetered",
        "--external-power",
    ];
    assert!(commands::build().try_get_matches_from(args).is_ok());
    for flag in ["--allow-lan", "--external-power", "--unmetered"] {
        assert!(
            commands::build()
                .try_get_matches_from(args.into_iter().filter(|s| *s != flag))
                .is_err()
        );
    }
    let pair = ["earth3d-mirror", "pair", "--peer", "desk"];
    assert!(commands::build().try_get_matches_from(pair).is_err());
    assert!(
        commands::build()
            .try_get_matches_from(pair.into_iter().chain([
                "--listen",
                "127.0.0.1:0",
                "--connect",
                "127.0.0.1:0"
            ]))
            .is_err()
    );
}

#[test]
fn peer_names_cannot_select_private_or_unrelated_files() {
    let tmp = tempfile::tempdir().unwrap();
    let registry = Registry::open_blocking(&tmp.path().join("private"), true).unwrap();
    for invalid in ["", "../keys", "x/y", "a.b", "/other"] {
        assert!(matches!(
            registry.peer_blocking(invalid),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            registry.forget_blocking(invalid),
            Err(Error::Invalid(_))
        ));
    }
}
