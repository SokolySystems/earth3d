//! AWS Signature Version 4 for path-style S3 requests that sign the host, payload hash and
//! timestamp.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::macros::format_description;

use crate::error::PublishError;

type HmacSha256 = Hmac<Sha256>;

pub(super) const SIGNED_HEADERS: &str = "host;x-amz-content-sha256;x-amz-date";

/// SHA-256 of an empty body, the payload hash of every request without one.
pub(super) const EMPTY_PAYLOAD_SHA256: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// What a request signs, apart from the time and the secret.
#[derive(Clone, Copy, Debug)]
pub(super) struct RequestToSign<'a> {
    /// HTTP method in upper case.
    pub method: &'a str,
    /// `Host` header value.
    pub host: &'a str,
    /// Absolute path, already percent-encoded per segment.
    pub canonical_uri: &'a str,
    /// Output of [`canonical_query`]; empty without a query.
    pub canonical_query: &'a str,
    /// Signing region (`"auto"` for Cloudflare R2).
    pub region: &'a str,
    /// Lowercase SHA-256 hex of the body.
    pub payload_sha256: &'a str,
}

/// Header values that authorize one request.
pub(super) struct SigV4Headers {
    pub amz_date: String,
    pub authorization: String,
}

/// Percent-encodes everything but the unreserved characters, as SigV4 canonical form requires.
pub(super) fn uri_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Percent-encodes each segment of an object path and keeps the separating slashes.
pub(super) fn encode_path(path: &str) -> String {
    path.split('/')
        .map(uri_encode)
        .collect::<Vec<_>>()
        .join("/")
}

/// Query string in canonical form: encoded pairs sorted by name. The request is sent with
/// exactly this string so the signed and the requested query cannot differ.
pub(super) fn canonical_query(pairs: &[(&str, &str)]) -> String {
    let mut encoded: Vec<(String, String)> = pairs
        .iter()
        .map(|(name, value)| (uri_encode(name), uri_encode(value)))
        .collect();
    encoded.sort();
    encoded
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// Signs `request` for the current time.
pub(super) fn sign_now(
    request: &RequestToSign<'_>,
    access_key: &str,
    secret_key: &str,
) -> Result<SigV4Headers, PublishError> {
    let now = OffsetDateTime::now_utc();
    let date_fmt = format_description!("[year][month][day]");
    let amz_fmt = format_description!("[year][month][day]T[hour][minute][second]Z");
    let clock_error = |err: time::error::Format| PublishError::R2 {
        url: request.host.to_string(),
        reason: err.to_string(),
    };
    let date_stamp = now.format(&date_fmt).map_err(clock_error)?;
    let amz_date = now.format(&amz_fmt).map_err(clock_error)?;
    let signature = sigv4_signature(request, secret_key, &date_stamp, &amz_date)?;
    let scope = format!("{date_stamp}/{}/s3/aws4_request", request.region);
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={SIGNED_HEADERS}, Signature={signature}"
    );
    Ok(SigV4Headers {
        amz_date,
        authorization,
    })
}

/// The request in SigV4 canonical form.
pub(super) fn canonical_request(request: &RequestToSign<'_>, amz_date: &str) -> String {
    let RequestToSign {
        method,
        host,
        canonical_uri,
        canonical_query,
        payload_sha256,
        ..
    } = request;
    format!(
        "{method}\n{canonical_uri}\n{canonical_query}\nhost:{host}\n\
         x-amz-content-sha256:{payload_sha256}\nx-amz-date:{amz_date}\n\n\
         {SIGNED_HEADERS}\n{payload_sha256}"
    )
}

/// SigV4 signature of `request` at the given date (`YYYYMMDD`) and timestamp.
pub(super) fn sigv4_signature(
    request: &RequestToSign<'_>,
    secret_key: &str,
    date_stamp: &str,
    amz_date: &str,
) -> Result<String, PublishError> {
    let req_hash = hex_sha256(canonical_request(request, amz_date).as_bytes());
    let region = request.region;
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{req_hash}");

    let k_date = hmac_sha256(
        format!("AWS4{secret_key}").as_bytes(),
        date_stamp.as_bytes(),
    )?;
    let k_region = hmac_sha256(&k_date, region.as_bytes())?;
    let k_service = hmac_sha256(&k_region, b"s3")?;
    let k_signing = hmac_sha256(&k_service, b"aws4_request")?;
    let sig_bytes = hmac_sha256(&k_signing, string_to_sign.as_bytes())?;
    Ok(to_hex(&sig_bytes))
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<Vec<u8>, PublishError> {
    let mut mac = HmacSha256::new_from_slice(key).map_err(|err| PublishError::R2 {
        url: "sigv4".to_string(),
        reason: err.to_string(),
    })?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

pub(super) fn hex_sha256(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}
