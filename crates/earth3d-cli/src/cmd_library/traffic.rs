//! Opt-in machine-readable session totals. Keep stdout available for archive
//! ranges and preserve the normal command results for existing callers.
use super::*;
use earth3d_publish::library::DeliveryTraffic;

fn nonnegative(s: &str) -> Result<f64, String> {
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.)
        .ok_or_else(|| "expected a finite nonnegative amount".into())
}

fn hours(s: &str) -> Result<f64, String> {
    let value = nonnegative(s)?;
    if value > 0. {
        Ok(value)
    } else {
        Err("flight hours must be positive".into())
    }
}

pub(super) fn args() -> [Arg; 4] {
    let global = |name: &'static str| Arg::new(name).long(name).global(true);
    [
        global("traffic").action(clap::ArgAction::SetTrue).help(
            "Report HTTP and local mirror traffic as JSON on stderr, including failed attempts",
        ),
        global("usd-per-million-gets")
            .value_parser(nonnegative)
            .requires_all(["traffic", "usd-per-gb"])
            .help("Estimate read charges per million client GETs"),
        global("usd-per-gb")
            .value_parser(nonnegative)
            .requires_all(["traffic", "usd-per-million-gets"])
            .help("Estimate egress charges per decimal GB of response bodies"),
        global("flight-hours")
            .value_parser(hours)
            .requires_all(["traffic", "usd-per-million-gets", "usd-per-gb"])
            .help("Normalize estimated charges by actual flight hours"),
    ]
}

pub(super) fn report_blocking(m: &ArgMatches, t: DeliveryTraffic) -> Result<(), CliError> {
    let rate = |key: &str| m.get_one::<f64>(key).copied();
    let cost = match (rate("usd-per-million-gets"), rate("usd-per-gb")) {
        (Some(gets), Some(gb)) => Some(
            t.estimate(gets, gb, rate("flight-hours"))
                .ok_or_else(|| CliError::Arg("delivery charge overflow".into()))?,
        ),
        _ => None,
    };
    let report = json!({"delivery":t,"estimated_cost":cost});
    writeln!(std::io::stderr().lock(), "{report}").map_err(|source| CliError::Io {
        path: "stderr".into(),
        source,
    })
}
