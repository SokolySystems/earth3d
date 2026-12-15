//! A library shares one HTTP connection pool across release checks, range
//! repairs and route installs. A redirect must never select a different host.

use super::super::{Envelope, installation};
use super::{PublishError, io, reject};
use std::{fs, io::Read, ops::Range, path::Path, time::Duration};

pub(super) fn client() -> ureq::AgentBuilder {
    ureq::AgentBuilder::new()
        .redirects(0)
        .max_idle_connections(8)
        .max_idle_connections_per_host(2)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .timeout_write(Duration::from_secs(10))
}

#[cfg(all(test, feature = "lan"))]
impl super::Library {
    pub(in crate::download::release) fn trust_test_publisher(
        &mut self,
        config: rustls::ClientConfig,
    ) {
        self.publisher = client().tls_config(config.into()).build();
    }
}

fn remote(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

// Signed manifests name files, not transport endpoints. In particular an
// offline publisher directory cannot grant an automatic network connection.
pub(super) fn archive_url(root: &str, name: &str) -> Result<String, PublishError> {
    if name.contains([':', '\\', '?', '#', '%'])
        || name.chars().any(char::is_control)
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(reject(
            "expected a relative archive path under the publisher",
        ));
    }
    super::super::super::download_url(root, name)
}

fn get_blocking(request: ureq::Request) -> Result<ureq::Response, PublishError> {
    let target = request
        .request_url()
        .map_err(|_| reject("malformed publisher URL"))?;
    let url = target.as_url();
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(reject(
            "expected a publisher URL without credentials, query or fragment",
        ));
    }
    request.call().map_err(|err| PublishError::R2 {
        url: url.to_string(),
        reason: err.to_string(),
    })
}

pub(super) fn release_blocking(client: &ureq::Agent, url: &str) -> Result<Envelope, PublishError> {
    if !remote(url) {
        return installation::fetch_release_blocking(url);
    }
    let response = get_blocking(client.get(url).timeout(Duration::from_secs(30)))?;
    if response.status() != 200 || response.has("Content-Range") {
        return Err(reject(
            "expected a complete release from the selected publisher",
        ));
    }
    installation::read_release_blocking(response.into_reader(), url)
}

pub(super) fn open_blocking(
    client: &ureq::Agent,
    url: &str,
    span: Range<u64>,
    total: u64,
) -> Result<Box<dyn Read>, PublishError> {
    if span.is_empty() || span.end > total {
        return Err(reject("archive range is outside the signed object"));
    }
    if !remote(url) {
        let path = Path::new(url.strip_prefix("file://").unwrap_or(url));
        if fs::metadata(path).map_err(|e| io(path, e))?.len() != total {
            return Err(reject(format!("wrong publisher size for {url}")));
        }
        return super::ranges::local_blocking(path, span.start);
    }
    let full = span == (0..total);
    let range = format!("{}-{}", span.start, span.end - 1);
    let mut request = client.get(url).set("Accept-Encoding", "identity");
    if !full {
        request = request.set("Range", &format!("bytes={range}"));
    }
    let resp = get_blocking(request)?;
    let status = if full {
        resp.status() == 200 && !resp.has("Content-Range")
    } else {
        resp.status() == 206
            && resp.all("Content-Range").len() == 1
            && resp.header("Content-Range") == Some(format!("bytes {range}/{total}").as_str())
    };
    if !status
        || resp.all("Content-Length").len() > 1
        || resp.all("Content-Encoding").len() > 1
        || resp
            .header("Content-Encoding")
            .is_some_and(|s| !s.eq_ignore_ascii_case("identity"))
        || resp
            .header("Content-Length")
            .is_some_and(|s| s.parse::<u64>().ok() != Some(span.end - span.start))
    {
        return Err(reject(format!(
            "invalid archive response for {url} at {range}"
        )));
    }
    Ok(resp.into_reader())
}
