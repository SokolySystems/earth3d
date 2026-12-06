//! Deterministic Kubo IPFS CIDv1 calculation, pinning, and HTTP `206` Range gateway verification.

use std::path::Path;
use std::process::Command;

use crate::error::PublishError;

/// Computes deterministic IPFS CIDv1 (`--cid-version=1 --raw-leaves --chunker=size-1048576`) or pins `file_path`.
///
/// Returns `Ok(None)` if `ipfs` CLI is unavailable during `dry_run` (`pin == false`).
///
/// # Errors
///
/// Returns [`PublishError::Ipfs`] if `ipfs` is missing when `pin == true` or returns an error.
pub fn compute_or_pin_cid(
    file_path: &Path,
    pin: bool,
    api_multiaddr: Option<&str>,
) -> Result<Option<String>, PublishError> {
    let mut cmd = Command::new("ipfs");
    if let Some(api) = api_multiaddr {
        cmd.arg("--api").arg(api);
    }
    cmd.args([
        "add",
        "--cid-version=1",
        "--raw-leaves",
        "--chunker=size-1048576",
        "-Q",
    ]);
    if !pin {
        cmd.arg("--only-hash");
    }
    cmd.arg(file_path);

    let output = match cmd.output() {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && !pin => return Ok(None),
        Err(err) => {
            return Err(PublishError::Ipfs(format!(
                "failed running `ipfs add` on {}: {err}",
                file_path.display()
            )));
        }
    };
    if !output.status.success() {
        if !pin {
            return Ok(None);
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PublishError::Ipfs(format!(
            "`ipfs add` failed: {}",
            stderr.trim()
        )));
    }
    let cid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if cid.is_empty() {
        return Err(PublishError::Ipfs(
            "empty CID returned by `ipfs add`".to_string(),
        ));
    }
    Ok(Some(cid))
}

/// Verifies an IPFS HTTP gateway serves `cid` with HTTP `200` and `206 Partial Content` on Range requests.
///
/// # Errors
///
/// Returns [`PublishError::Ipfs`] if the gateway check fails.
pub fn verify_gateway_range(gateway_base: &str, cid: &str) -> Result<(), PublishError> {
    let base = gateway_base.trim_end_matches('/');
    let url = format!("{base}/{cid}");
    let head = ureq::head(&url)
        .call()
        .map_err(|err| PublishError::Ipfs(format!("HEAD {url} failed: {err}")))?;
    if head.status() != 200 {
        return Err(PublishError::Ipfs(format!(
            "HEAD {url} returned HTTP {}",
            head.status()
        )));
    }
    let range_resp = ureq::get(&url)
        .set("Range", "bytes=0-126")
        .call()
        .map_err(|err| PublishError::Ipfs(format!("Range GET {url} failed: {err}")))?;
    if range_resp.status() != 206 {
        return Err(PublishError::Ipfs(format!(
            "Range GET {url} returned HTTP {} (expected 206)",
            range_resp.status()
        )));
    }
    Ok(())
}
