//! Signed path-style requests against one bucket of an S3-compatible store.

use std::io::Read;

use super::listing::{ListPage, StoredObject, parse_list_page};
use super::sigv4::{
    EMPTY_PAYLOAD_SHA256, RequestToSign, canonical_query, encode_path, hex_sha256, sign_now,
};
use super::{R2Config, R2UploadItem};
use crate::error::PublishError;

/// Access key pair of an S3-compatible store. `Debug` is not derived so the secret cannot
/// reach a log line.
#[derive(Clone)]
pub struct StoreCredentials {
    access_key: String,
    secret_key: String,
}

impl StoreCredentials {
    /// Wraps an access key id and its secret, trimming the whitespace a pasted value carries.
    #[must_use]
    pub fn new(access_key: &str, secret_key: &str) -> Self {
        Self {
            access_key: access_key.trim().to_string(),
            secret_key: secret_key.trim().to_string(),
        }
    }
}

/// Where path-style requests for one bucket go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UploadTarget {
    /// Scheme and authority, without a trailing slash.
    pub origin: String,
    /// `Host` header value.
    pub host: String,
    /// Absolute path of the bucket; object keys are appended to it.
    pub bucket_path: String,
}

/// Dashboards hand out the endpoint both with and without the bucket appended, and the signed
/// path must be exactly the path requested, so a trailing bucket segment is folded in once.
pub(super) fn resolve_target(endpoint: &str, bucket: &str) -> UploadTarget {
    let endpoint = endpoint.trim().trim_end_matches('/');
    let bucket = bucket.trim().trim_matches('/');
    let (scheme, rest) = endpoint
        .split_once("://")
        .map_or(("https", endpoint), |(s, r)| (s, r));
    let (host, base) = rest.split_once('/').unwrap_or((rest, ""));
    let base = base.trim_matches('/');
    let base = base
        .strip_suffix(bucket)
        .filter(|head| head.is_empty() || head.ends_with('/'))
        .unwrap_or(base)
        .trim_matches('/');
    let bucket_path = if base.is_empty() {
        format!("/{bucket}")
    } else {
        format!("/{base}/{bucket}")
    };
    UploadTarget {
        origin: format!("{scheme}://{host}"),
        host: host.to_string(),
        bucket_path,
    }
}

/// Cloudflare issues a 32-hex access key id and a 64-hex secret; the API token value pasted in
/// their place is accepted by nothing and only surfaces as a signature mismatch on the first
/// request.
pub(super) fn check_r2_credential_shape(
    host: &str,
    endpoint: &str,
    access_key: &str,
    secret_key: &str,
) -> Result<(), PublishError> {
    if !host.ends_with(".r2.cloudflarestorage.com") {
        return Ok(());
    }
    let is_hex = |v: &str, len: usize| v.len() == len && v.bytes().all(|b| b.is_ascii_hexdigit());
    let problem = if !is_hex(access_key, 32) {
        "R2_ACCESS_KEY_ID is not a 32-character hex Access Key ID"
    } else if !is_hex(secret_key, 64) {
        "R2_SECRET_ACCESS_KEY is not a 64-character hex Secret Access Key \
         (the API token value is a different string)"
    } else {
        return Ok(());
    };
    Err(PublishError::R2 {
        url: endpoint.trim().to_string(),
        reason: problem.to_string(),
    })
}

/// The `<Code>` of an S3 error body; the rest of the body can echo request details.
pub(super) fn s3_error_code(body: &str) -> String {
    body.split_once("<Code>")
        .and_then(|(_, tail)| tail.split_once("</Code>"))
        .map_or_else(String::new, |(code, _)| format!("({code})"))
}

/// Signed client for one bucket.
pub struct StoreClient {
    target: UploadTarget,
    region: String,
    credentials: StoreCredentials,
}

impl StoreClient {
    /// Client for the bucket of `cfg`.
    ///
    /// # Errors
    ///
    /// Returns [`PublishError::R2`] when the credentials cannot be Cloudflare R2 keys although
    /// the endpoint is an R2 endpoint.
    pub fn new(cfg: &R2Config, credentials: StoreCredentials) -> Result<Self, PublishError> {
        let target = resolve_target(&cfg.endpoint, &cfg.bucket);
        check_r2_credential_shape(
            &target.host,
            &cfg.endpoint,
            &credentials.access_key,
            &credentials.secret_key,
        )?;
        Ok(Self {
            target,
            region: cfg.region.clone(),
            credentials,
        })
    }

    /// Sends one signed request and returns the response, mapping every failure to the URL
    /// and the store's error code.
    fn send(
        &self,
        method: &str,
        key: &str,
        query: &str,
        upload: Option<(&R2UploadItem, &[u8])>,
    ) -> Result<ureq::Response, PublishError> {
        let uri_path = if key.is_empty() {
            self.target.bucket_path.clone()
        } else {
            format!("{}/{}", self.target.bucket_path, encode_path(key))
        };
        let payload_sha256 = upload.map_or(EMPTY_PAYLOAD_SHA256, |(item, _)| &item.sha256_hex);
        let auth = sign_now(
            &RequestToSign {
                method,
                host: &self.target.host,
                canonical_uri: &uri_path,
                canonical_query: query,
                region: &self.region,
                payload_sha256,
            },
            &self.credentials.access_key,
            &self.credentials.secret_key,
        )?;
        let url = if query.is_empty() {
            format!("{}{uri_path}", self.target.origin)
        } else {
            format!("{}{uri_path}?{query}", self.target.origin)
        };
        let request = ureq::request(method, &url)
            .set("Host", &self.target.host)
            .set("x-amz-date", &auth.amz_date)
            .set("x-amz-content-sha256", payload_sha256)
            .set("Authorization", &auth.authorization);
        let sent = match upload {
            Some((item, body)) => request
                .set("Content-Type", &item.content_type)
                .set("Cache-Control", &item.cache_control)
                .send_bytes(body),
            None => request.call(),
        };
        sent.map_err(|err| {
            let reason = match err {
                ureq::Error::Status(code, resp) => {
                    let detail = s3_error_code(&resp.into_string().unwrap_or_default());
                    format!("{method} failed: HTTP {code} {detail}")
                }
                other => format!("{method} failed: {other}"),
            };
            PublishError::R2 { url, reason }
        })
    }

    /// Uploads the file of `item` under its key with its content type and cache policy.
    ///
    /// # Errors
    ///
    /// Returns [`PublishError::Io`] if the file cannot be read, [`PublishError::Integrity`] if
    /// it changed since it was planned, or [`PublishError::R2`] if the store refuses it.
    pub fn put_object(&self, item: &R2UploadItem) -> Result<(), PublishError> {
        let body = std::fs::read(&item.local_path).map_err(|source| PublishError::Io {
            path: item.local_path.clone(),
            source,
        })?;
        // The signature covers the planned digest; a file rewritten since planning would be
        // rejected by the store with a signature error that names nothing.
        if hex_sha256(&body) != item.sha256_hex {
            return Err(PublishError::Integrity {
                path: item.key.clone(),
                reason: "file changed after the upload was planned".to_string(),
            });
        }
        self.send("PUT", &item.key, "", Some((item, &body)))
            .map(|_| ())
    }

    /// Downloads the object at `key`.
    ///
    /// # Errors
    ///
    /// Returns [`PublishError::R2`] if the store refuses the request or the body cannot be read.
    pub fn get_object(&self, key: &str) -> Result<Vec<u8>, PublishError> {
        let response = self.send("GET", key, "", None)?;
        let mut body = Vec::new();
        response
            .into_reader()
            .read_to_end(&mut body)
            .map_err(|err| PublishError::R2 {
                url: format!("{}/{key}", self.target.bucket_path),
                reason: format!("reading the object failed: {err}"),
            })?;
        Ok(body)
    }

    /// Deletes the object at `key`.
    ///
    /// # Errors
    ///
    /// Returns [`PublishError::R2`] if the store refuses the request.
    pub fn delete_object(&self, key: &str) -> Result<(), PublishError> {
        self.send("DELETE", key, "", None).map(|_| ())
    }

    fn list_pages(&self, prefix: &str, delimiter: Option<&str>) -> Result<ListPage, PublishError> {
        let mut all = ListPage::default();
        let mut token: Option<String> = None;
        loop {
            let mut pairs = vec![("list-type", "2"), ("prefix", prefix)];
            if let Some(delimiter) = delimiter {
                pairs.push(("delimiter", delimiter));
            }
            if let Some(token) = token.as_deref() {
                pairs.push(("continuation-token", token));
            }
            let response = self.send("GET", "", &canonical_query(&pairs), None)?;
            let list_error = |reason: String| PublishError::R2 {
                url: format!("{}?prefix={prefix}", self.target.bucket_path),
                reason,
            };
            let xml = response
                .into_string()
                .map_err(|err| list_error(format!("reading the listing failed: {err}")))?;
            let page = parse_list_page(&xml).map_err(list_error)?;
            all.objects.extend(page.objects);
            all.common_prefixes.extend(page.common_prefixes);
            match page.next_token {
                Some(next) => token = Some(next),
                None => return Ok(all),
            }
        }
    }

    /// Every object whose key starts with `prefix`, across all pages.
    ///
    /// # Errors
    ///
    /// Returns [`PublishError::R2`] if a page cannot be fetched or parsed.
    pub fn list_objects(&self, prefix: &str) -> Result<Vec<StoredObject>, PublishError> {
        Ok(self.list_pages(prefix, None)?.objects)
    }

    /// Names of the "directories" directly under `prefix` (which ends with `/`), without the
    /// prefix and the trailing slash.
    ///
    /// # Errors
    ///
    /// Returns [`PublishError::R2`] if a page cannot be fetched or parsed.
    pub fn list_directories(&self, prefix: &str) -> Result<Vec<String>, PublishError> {
        let page = self.list_pages(prefix, Some("/"))?;
        Ok(page
            .common_prefixes
            .iter()
            .filter_map(|full| full.strip_prefix(prefix))
            .map(|name| name.trim_end_matches('/').to_string())
            .filter(|name| !name.is_empty())
            .collect())
    }
}
