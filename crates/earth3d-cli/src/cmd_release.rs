//! Publisher-side signing and consumer-side verification of offline maps.

use std::io::Write;

use clap::{Arg, ArgMatches, Command};
use earth3d_publish::download::release::{
    DeliveryPlan, MapScope, VerifiedMap, install_release_blocking, sign_release_blocking,
    sign_resumable_release_blocking, stage_delivery_blocking, verify_installation_blocking,
};
use serde_json::json;

use crate::{CliError, opt_str, req_path};

fn required(name: &'static str) -> Arg {
    Arg::new(name).long(name).required(true)
}

pub(crate) fn commands() -> [Command; 4] {
    let consumer = |name: &'static str| {
        Command::new(name)
            .arg(required("region"))
            .arg(required("trust").help("Local region trust policy, distributed independently"))
            .arg(required("out-dir").help("Dedicated directory for one signed region"))
    };
    [
        Command::new("sign-release")
            .about("Sign the reviewed map release as release.json in the pack directory")
            .arg(required("dist"))
            .arg(Arg::new("delivery-dir").long("delivery-dir").value_name("NEW_REGION_DIR")
                .help("Stage a signed snapshot in a new directory for HTTPS delivery. Includes the reviewed manifest. Requires cache, redistribute and offline grants. Implies resumable."))
            .arg(Arg::new("resumable").long("resumable").action(clap::ArgAction::SetTrue)
                .help("Sign 1 MiB PMTiles ranges for compatible library clients and Range servers. Use a new revision."))
            .arg(required("policy").help("Layer grants bound to the exact manifest digest"))
            .arg(required("key").help("Ed25519 PKCS#8 DER file outside the pack")),
        Command::new("publish-release")
            .about("Verify a signed delivery directory and preview its object store keys. No uploads without --apply.")
            .arg(required("delivery-dir"))
            .arg(required("region"))
            .arg(required("trust"))
            .arg(required("r2-endpoint"))
            .arg(required("r2-bucket"))
            .arg(Arg::new("r2-prefix").long("r2-prefix").default_value("earth3d"))
            .arg(Arg::new("apply").long("apply").action(clap::ArgAction::SetTrue)
                .help("Upload to the configured HTTPS store. Use a single writer per prefix. Keeps older data objects.")),
        consumer("install-release")
            .about("Install a signed regional map without consulting an unsigned catalog")
            .arg(required("release").help("File or HTTPS URL of release.json"))
            .arg(
                Arg::new("scope")
                    .long("scope")
                    .default_value("vector")
                    .value_parser([
                        "vector",
                        "compact",
                        "silhouette",
                        "city",
                        "ground",
                        "scenery",
                        "detailed",
                    ]),
            )
            .arg(
                Arg::new("pin")
                    .long("pin")
                    .help("Require this payload SHA-256 and allow its historical expiry"),
            ),
        consumer("verify-release")
            .about("Recheck installed publisher, grants and archive hashes offline"),
    ]
}

pub(crate) fn output_blocking(value: &serde_json::Value) -> Result<(), CliError> {
    writeln!(std::io::stdout().lock(), "{value}").map_err(|source| CliError::Io {
        path: "stdout".into(),
        source,
    })
}

fn report_blocking(map: &VerifiedMap) -> Result<(), CliError> {
    output_blocking(&json!({
        "region_id": map.manifest().region_id,
        "release_id": map.id(),
        "revision": map.revision(),
        "artifacts": map.manifest().artifacts,
    }))
}

pub(crate) fn sign_blocking(m: &ArgMatches) -> Result<(), CliError> {
    let dist = req_path(m, "dist")?;
    let policy = req_path(m, "policy")?;
    let signing_key = req_path(m, "key")?;
    let (id, key) = if let Some(dir) = opt_str(m, "delivery-dir") {
        stage_delivery_blocking(&dist, &policy, &signing_key, std::path::Path::new(dir))?
    } else if m.get_flag("resumable") {
        sign_resumable_release_blocking(&dist, &policy, &signing_key)?
    } else {
        sign_release_blocking(&dist, &policy, &signing_key)?
    };
    output_blocking(&json!({"release_id": id, "public_key": key}))
}

pub(crate) fn publish_blocking(m: &ArgMatches) -> Result<(), CliError> {
    use crate::cmd_publish::{store_client_from_env, store_config};
    let prefix = opt_str(m, "r2-prefix").unwrap_or_default().to_string();
    let cfg = store_config(m, prefix)
        .ok_or_else(|| CliError::Arg("missing store configuration".into()))?;
    let plan = DeliveryPlan::open_blocking(
        &req_path(m, "delivery-dir")?,
        &req_path(m, "trust")?,
        opt_str(m, "region").unwrap_or_default(),
        &cfg,
    )?;
    if !m.get_flag("apply") {
        let items=plan.items().map(|i|json!({"key":i.key,"size_bytes":i.size_bytes,"sha256":i.sha256_hex,"cache_control":i.cache_control})).collect::<Vec<_>>();
        return output_blocking(&json!({"dry_run":true,"bucket":cfg.bucket,"objects":items}));
    }
    if !cfg.endpoint.starts_with("https://") {
        return Err(CliError::Arg(
            "publishing requires an HTTPS endpoint".into(),
        ));
    }
    let report = plan.publish_blocking(&store_client_from_env(&cfg)?)?;
    output_blocking(&json!({"uploaded":report.uploaded,"unchanged":report.unchanged}))
}

pub(crate) fn scope(m: &ArgMatches) -> Result<MapScope, CliError> {
    Ok(match opt_str(m, "scope") {
        Some("detailed") => MapScope::Detailed,
        Some("ground") => MapScope::Ground,
        Some("scenery") => MapScope::Scenery,
        Some("compact") => MapScope::Compact,
        Some("silhouette") => MapScope::Silhouette,
        Some("city") => MapScope::City,
        Some("vector") => MapScope::Vector,
        _ => return Err(CliError::Arg("unsupported map scope".into())),
    })
}

pub(crate) fn install_blocking(m: &ArgMatches) -> Result<(), CliError> {
    let scope = scope(m)?;
    let installed = install_release_blocking(
        opt_str(m, "release").unwrap_or_default(),
        &req_path(m, "trust")?,
        opt_str(m, "region").unwrap_or_default(),
        scope,
        &req_path(m, "out-dir")?,
        opt_str(m, "pin"),
    )?;
    report_blocking(&installed)
}

pub(crate) fn verify_blocking(m: &ArgMatches) -> Result<(), CliError> {
    let map = verify_installation_blocking(
        &req_path(m, "out-dir")?,
        &req_path(m, "trust")?,
        opt_str(m, "region").unwrap_or_default(),
    )?;
    report_blocking(&map)
}
