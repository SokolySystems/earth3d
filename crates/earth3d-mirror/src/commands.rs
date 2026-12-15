use clap::{Arg, ArgAction, ArgGroup, Command, value_parser};
use std::{net::SocketAddr, path::PathBuf};

fn required(name: &'static str) -> Arg {
    Arg::new(name).long(name).required(true)
}

fn endpoint(name: &'static str) -> Arg {
    required(name).value_parser(value_parser!(SocketAddr))
}

fn flag(name: &'static str) -> Arg {
    required(name).action(ArgAction::SetTrue)
}

fn peer() -> Arg {
    required("peer").help("A local device nickname, without paths")
}

fn map(name: &'static str) -> Command {
    Command::new(name)
        .arg(
            required("root")
                .value_parser(value_parser!(PathBuf))
                .help("Shared earth3d offline library"),
        )
        .arg(
            Arg::new("trust-dir")
                .long("trust-dir")
                .value_parser(value_parser!(PathBuf))
                .help("Trusted regional keys, defaults to ROOT/keys"),
        )
        .arg(required("app").help("Application owning the saved selection"))
}

fn serving() -> Command {
    map("serve")
        .about("Serve approved layers to enrolled devices until stopped, revoked or out of budget")
        .arg(endpoint("listen").help("Private IP:port, use port zero to allocate a free port"))
        .arg(peer().action(ArgAction::Append).help("Enrolled client. Repeat to grant the same layers to several clients"))
        .arg(required("layer").action(ArgAction::Append).help("Repeat REGION:LAYER from the layers command. Grants only the active release at launch"))
        .arg(required("max-bytes").value_parser(value_parser!(u64).range(1..)).help("Total map payload for this run across all peers, including aborted sends"))
        .arg(required("rate-mib").value_parser(value_parser!(u64).range(1..=1024)).help("Combined map data rate in MiB per second"))
        .arg(required("hours").value_parser(value_parser!(u64).range(1..=8760)).help("Maximum run duration. Restarting starts a new allowance"))
        .arg(flag("external-power").help("Confirm a dedicated mains-powered host"))
        .arg(flag("unmetered").help("Confirm this interface is unmetered"))
        .arg(flag("allow-lan").help("Authorize this foreground listener and uploads to the listed peers"))
        .after_help("Use only on an idle dedicated host. Stop the process immediately if power or network conditions change. No public seeding or discovery. Removing an enrolled peer ends this run at a request boundary.")
}

pub(super) fn build() -> Command {
    Command::new("earth3d-mirror")
        .about("Local signed scenery for an operator-managed NAS. No network service starts on installation.")
        .after_help("Enroll each client with pair --listen on the NAS and pair --connect on the client. Use the address printed by the listener and compare both codes in person.\n\nOn the NAS, use layers to inspect installed subscriptions, then serve to select the peers, layers and limits for one run. On a client, use refresh with the new serve address and a saved region. The publisher still supplies signed metadata and any missing data. Use forget on the NAS to revoke a client.")
        .subcommand_required(true)
        .arg(Arg::new("state").long("state").global(true).value_parser(value_parser!(PathBuf)).help("Private per-device directory outside shared storage (default ~/.earth3d-mirror)"))
        .arg(Arg::new("offline").long("offline").global(true).action(ArgAction::SetTrue).help("Only inspect layers, disable a preferred mirror or revoke a device"))
        .subcommand(Command::new("pair")
            .about("Enroll one named device over a direct local connection. Compare all groups before trusting it for future sessions.")
            .arg(peer())
            .arg(endpoint("listen").required(false))
            .arg(endpoint("connect").required(false))
            .group(ArgGroup::new("role").args(["listen","connect"]).required(true)))
        .subcommand(Command::new("forget").about("Revoke an enrolled peer on this device").arg(peer()))
        .subcommand(Command::new("prefer")
            .about("Allow this app to request eligible blocks from the enrolled NAS during automatic updates")
            .after_help("The NAS can see your IP and requested content hashes. The signed publisher supplies release metadata and missing blocks. This does not authorize uploads. Use direct to revoke this choice.")
            .arg(required("app")).arg(peer()).arg(endpoint("connect"))
            .arg(flag("allow-lan").help("Remember permission for this application to contact the NAS")))
        .subcommand(Command::new("direct")
            .about("Return this app to publisher-only updates without forgetting the device")
            .arg(required("app")))
        .subcommand(map("layers").about("List eligible local layers without opening any socket"))
        .subcommand(serving())
        .subcommand(map("refresh")
            .about("Update a saved region from an enrolled NAS with signed publisher metadata and fallback")
            .arg(peer()).arg(endpoint("connect")).arg(required("region"))
            .arg(required("max-bytes").value_parser(value_parser!(u64).range(1..)))
            .arg(required("publisher").help("Trusted HTTPS origin or local publisher directory")))
}
