use super::*;
use earth3d_publish::library::lan::{Enrollment, LinkEvent};
use std::{
    io::{BufRead, Read},
    net::SocketAddr,
    time::{Duration, Instant},
};

fn prompt_blocking(event: LinkEvent) -> Result<()> {
    match event {
        LinkEvent::Listening(addr) => output_blocking(json!({"listening":addr})),
        LinkEvent::Compare(code) => {
            let start = Instant::now();
            output_blocking(
                json!({"compare":code.fingerprint(),"prompt":"Check every group on both devices. Type TRUST to remember this device for future sessions. Any other response declines."}),
            )?;
            let mut line = String::new();
            io::stdin()
                .lock()
                .take(32)
                .read_line(&mut line)
                .map_err(Error::Console)?;
            if matches!(line.as_str(), "TRUST\n" | "TRUST\r\n")
                && start.elapsed() < Duration::from_secs(90)
            {
                code.approve();
            }
            Ok(())
        }
        _ => Err(Error::Invalid("unexpected enrollment event")),
    }
}

pub(super) fn pair_blocking(registry: &Registry, args: &ArgMatches) -> Result<()> {
    let peer = text(args, "peer")?;
    let role = match args.get_one::<SocketAddr>("listen") {
        Some(addr) => Enrollment::Listen(*addr),
        None => Enrollment::Connect(*arg(args, "connect")?),
    };
    let mut prompt = Ok(());
    let result = registry.enroll_blocking(peer, provider(), role, |event| {
        prompt = prompt_blocking(event);
        prompt.is_ok()
    });
    prompt?;
    result?;
    output_blocking(json!({"enrolled":peer}))
}

pub(super) fn select_blocking(registry: &Registry, args: &ArgMatches, prefer: bool) -> Result<()> {
    let app = text(args, "app")?;
    if prefer {
        registry.prefer_blocking(app, text(args, "peer")?, *arg(args, "connect")?)?;
    } else {
        registry.clear_preference_blocking(app)?;
    }
    output_blocking(json!({"app":app,"preferred_mirror":prefer}))
}
