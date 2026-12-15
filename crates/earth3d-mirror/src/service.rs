use super::*;
use earth3d_core::ArtifactKind;
use earth3d_publish::library::{
    LocalShare,
    lan::{Conditions, MirrorLimits},
};
use std::{collections::BTreeMap, time::Duration};

const DEADLINE: Duration = Duration::from_secs(10);

fn name(kind: ArtifactKind) -> Option<&'static str> {
    match kind {
        ArtifactKind::Pmtiles => Some("buildings"),
        ArtifactKind::MeshPmtiles => Some("mesh"),
        ArtifactKind::TerrainPmtiles => Some("terrain"),
        ArtifactKind::ImageryPmtiles => Some("imagery"),
        ArtifactKind::CoverPmtiles => Some("cover"),
        ArtifactKind::IgbpPmtiles => Some("land-cover"),
        _ => None,
    }
}

pub(super) fn layers_blocking(args: &ArgMatches) -> Result<()> {
    let library = library(args)?;
    let app = text(args, "app")?;
    let mut layers = Vec::new();
    for record in library.subscriptions_blocking(app)? {
        let region = record.region;
        let options = library.share_options_blocking(app, &region)?;
        for layer in options.layers {
            if let Some(kind) = name(layer.kind) {
                layers.push(json!({"layer":format!("{region}:{kind}"),"bytes":layer.bytes,"revision":options.revision}));
            }
        }
    }
    output_blocking(json!({"eligible":layers}))
}

fn choices<'a>(args: &'a ArgMatches, key: &str, limit: usize) -> Result<Vec<&'a str>> {
    let list = args
        .get_many::<String>(key)
        .ok_or(Error::Invalid("a selection is required"))?
        .map(String::as_str)
        .collect::<Vec<_>>();
    if list.len() > limit {
        return Err(Error::Invalid(
            "at most 32 peers and 128 layers per service",
        ));
    }
    Ok(list)
}

fn grants_blocking<'a>(
    lib: &'a Library,
    args: &ArgMatches,
    cap: u64,
) -> Result<Vec<LocalShare<'a>>> {
    let app = text(args, "app")?;
    let mut selected = BTreeMap::<&str, Vec<&str>>::new();
    for item in choices(args, "layer", 128)? {
        let (region, kind) = item
            .split_once(':')
            .ok_or(Error::Invalid("use REGION:LAYER from the layers command"))?;
        selected.entry(region).or_default().push(kind);
    }
    let mut shares = Vec::new();
    for (region, layers) in selected {
        let options = lib.share_options_blocking(app, region)?;
        let mut kinds = Vec::new();
        for kind in layers {
            let layer = options
                .layers
                .iter()
                .find(|l| name(l.kind) == Some(kind))
                .ok_or(Error::Invalid("selected layer is not eligible for sharing"))?;
            kinds.push(layer.kind);
        }
        shares.extend(lib.allow_local_layers_blocking(
            app,
            region,
            &options.release_id,
            &kinds,
            cap,
        )?);
    }
    Ok(shares)
}

pub(super) fn serve_blocking(args: &ArgMatches, registry: &Registry) -> Result<()> {
    if !args.get_flag("allow-lan") {
        return Err(Error::Invalid("LAN authorization required"));
    }
    let provider = provider();
    let station = registry.station_blocking(&provider)?;
    let names = choices(args, "peer", 32)?;
    let peers = names
        .iter()
        .map(|name| registry.peer_blocking(name))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let lib = library(args)?;
    let bytes = *arg::<u64>(args, "max-bytes")?;
    let grants = grants_blocking(&lib, args, bytes)?;
    let limits = MirrorLimits {
        bind: *arg(args, "listen")?,
        lifetime: Duration::from_secs(*arg::<u64>(args, "hours")? * 3600),
        block_timeout: DEADLINE,
        rate: *arg::<u64>(args, "rate-mib")? << 20,
        bytes,
        conditions: Conditions {
            external_power: args.get_flag("external-power"),
            unmetered: args.get_flag("unmetered"),
            idle: true,
        },
    };
    let mut announced = false;
    let mut output = Ok(());
    let (server, _stop) = Device::new(provider);
    let stats = server.serve_mirror_blocking(&station, peers.clone(), grants, limits, |stats| {
        if names
            .iter()
            .zip(&peers)
            .any(|(name, cert)| registry.peer_blocking(name).as_ref().ok() != Some(cert))
        {
            return false;
        }
        if !announced {
            output = output_blocking(
                json!({"listening":stats.address,"clients":peers.len(),"max_bytes":bytes}),
            );
            announced = true;
        }
        output.is_ok()
    })?;
    output?;
    output_blocking(json!({"stopped":stats}))
}

pub(super) fn refresh_blocking(args: &ArgMatches, registry: &Registry) -> Result<()> {
    let provider = provider();
    let station = registry.station_blocking(&provider)?;
    let cert = registry.peer_blocking(text(args, "peer")?)?;
    let pair = station.pair(&cert, provider)?;
    let mut mirror = pair.mirror(*arg(args, "connect")?, DEADLINE)?;
    let library = library(args)?;
    let update = library.refresh_with_mirror_blocking(
        text(args, "app")?,
        text(args, "region")?,
        text(args, "publisher")?,
        *arg(args, "max-bytes")?,
        &mut mirror,
    )?;
    output_blocking(json!({"refresh":update}))
}
