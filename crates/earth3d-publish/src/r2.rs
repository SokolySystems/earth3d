//! Cloudflare R2 / S3-compatible upload planner and pure-Rust AWS SigV4 uploader.

use std::path::{Path, PathBuf};

use earth3d_core::{ArtifactKind, RegionManifest};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::macros::format_description;

use crate::error::PublishError;

type HmacSha256 = Hmac<Sha256>;

#[cfg(test)]
mod tests;

/// Target Cloudflare R2 / S3 bucket configuration.
#[derive(Clone, Debug)]
pub struct R2Config {
    /// S3-compatible endpoint URL (e.g. `https://<account_id>.r2.cloudflarestorage.com`).
    pub endpoint: String,
    /// Target bucket name.
    pub bucket: String,
    /// Key prefix (e.g. `earth3d/nyc-corridor`).
    pub prefix: String,
    /// Signing region (`"auto"` for Cloudflare R2).
    pub region: String,
}

/// Planned R2 object upload entry with deterministic headers.
#[derive(Clone, Debug)]
pub struct R2UploadItem {
    /// Object key inside the bucket.
    pub key: String,
    /// Local file path.
    pub local_path: PathBuf,
    /// HTTP `Content-Type`.
    pub content_type: String,
    /// HTTP `Cache-Control`.
    pub cache_control: String,
    /// File byte size.
    pub size_bytes: u64,
    /// Lowercase SHA-256 hex digest.
    pub sha256_hex: String,
}

/// Plans R2 uploads for all artifacts, `3dtiles/tiles/*.glb`, `viewer.html`, and `manifest.json` in `dist_dir`.
#[must_use]
pub fn plan_r2_uploads(
    dist_dir: &Path,
    manifest: &RegionManifest,
    cfg: &R2Config,
) -> Vec<R2UploadItem> {
    let prefix = cfg.prefix.trim_matches('/');
    let join_key = |rel: &str| {
        if prefix.is_empty() {
            rel.to_string()
        } else {
            format!("{prefix}/{rel}")
        }
    };
    let mut items = Vec::new();
    for art in &manifest.artifacts {
        let content_type = match art.kind {
            ArtifactKind::Pmtiles => "application/vnd.pmtiles",
            ArtifactKind::Tileset3tz => "application/zip",
            ArtifactKind::TilesetJson => "application/json",
            ArtifactKind::MlGroundTruth => "application/x-ndjson",
        };
        items.push(R2UploadItem {
            key: join_key(&art.path),
            local_path: dist_dir.join(&art.path),
            content_type: content_type.to_string(),
            cache_control: "public, max-age=31536000, immutable".to_string(),
            size_bytes: art.size_bytes,
            sha256_hex: art.sha256_hex.clone(),
        });
    }
    append_tiles3d_glbs(dist_dir, &join_key, &mut items);
    append_file_if_present(
        dist_dir,
        "trees.json",
        "application/json",
        "public, max-age=300",
        &join_key,
        &mut items,
    );
    append_file_if_present(
        dist_dir,
        "viewer.html",
        "text/html; charset=utf-8",
        "public, max-age=300",
        &join_key,
        &mut items,
    );
    append_file_if_present(
        dist_dir,
        "manifest.json",
        "application/json",
        "public, max-age=60",
        &join_key,
        &mut items,
    );
    append_file_if_present(
        dist_dir,
        "data/catalog.json",
        "application/json",
        "public, max-age=60",
        &join_key,
        &mut items,
    );
    append_file_if_present(
        dist_dir,
        "data/coverage_regions.geojson",
        "application/geo+json",
        "public, max-age=60",
        &join_key,
        &mut items,
    );
    items
}

fn append_tiles3d_glbs(
    dist_dir: &Path,
    join_key: &dyn Fn(&str) -> String,
    items: &mut Vec<R2UploadItem>,
) {
    let tiles_dir = dist_dir.join("3dtiles").join("tiles");
    let Ok(entries) = std::fs::read_dir(&tiles_dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.ends_with(".glb").then_some(name)
        })
        .collect();
    names.sort();
    for name in names {
        let rel = format!("3dtiles/tiles/{name}");
        append_file_if_present(
            dist_dir,
            &rel,
            "model/gltf-binary",
            "public, max-age=31536000, immutable",
            join_key,
            items,
        );
    }
}

fn append_file_if_present(
    dist_dir: &Path,
    rel: &str,
    content_type: &str,
    cache_control: &str,
    join_key: &dyn Fn(&str) -> String,
    items: &mut Vec<R2UploadItem>,
) {
    let full = dist_dir.join(rel);
    if let Ok((size_bytes, sha256_hex)) = crate::manifest::hash_file_sha256(&full) {
        items.push(R2UploadItem {
            key: join_key(rel),
            local_path: full,
            content_type: content_type.to_string(),
            cache_control: cache_control.to_string(),
            size_bytes,
            sha256_hex,
        });
    }
}

/// Uploads `items` to Cloudflare R2 / S3 using pure-Rust AWS Signature Version 4.
///
/// # Errors
///
/// Returns [`PublishError::R2`] or [`PublishError::Io`] on signing, network, or file read errors.
pub fn upload_to_r2(
    items: &[R2UploadItem],
    cfg: &R2Config,
    access_key: &str,
    secret_key: &str,
) -> Result<usize, PublishError> {
    let target = resolve_target(&cfg.endpoint, &cfg.bucket);
    let (access_key, secret_key) = (access_key.trim(), secret_key.trim());
    check_r2_credential_shape(&target.host, &cfg.endpoint, access_key, secret_key)?;
    let mut uploaded = 0_usize;

    for item in items {
        let body = std::fs::read(&item.local_path).map_err(|source| PublishError::Io {
            path: item.local_path.clone(),
            source,
        })?;
        let uri_path = format!("{}/{}", target.bucket_path, item.key);
        let url = format!("{}{uri_path}", target.origin);
        let auth = sign_sigv4_put(
            &target.host,
            &uri_path,
            &cfg.region,
            access_key,
            secret_key,
            &item.sha256_hex,
        )?;
        let sent = ureq::put(&url)
            .set("Host", &target.host)
            .set("x-amz-date", &auth.amz_date)
            .set("x-amz-content-sha256", &item.sha256_hex)
            .set("Content-Type", &item.content_type)
            .set("Cache-Control", &item.cache_control)
            .set("Authorization", &auth.authorization)
            .send_bytes(&body);
        match sent {
            Ok(_) => uploaded = uploaded.wrapping_add(1),
            Err(ureq::Error::Status(code, resp)) => {
                let detail = s3_error_code(&resp.into_string().unwrap_or_default());
                return Err(PublishError::R2 {
                    url,
                    reason: format!("HTTP {code} {detail}"),
                });
            }
            Err(err) => {
                return Err(PublishError::R2 {
                    url,
                    reason: err.to_string(),
                });
            }
        }
    }
    Ok(uploaded)
}

/// Cloudflare issues a 32-hex access key id and a 64-hex secret; the API token value pasted in
/// their place is accepted by nothing and only surfaces as a signature mismatch on the first PUT.
fn check_r2_credential_shape(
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

/// Where path-style requests for one bucket go.
#[derive(Debug, PartialEq, Eq)]
struct UploadTarget {
    /// Scheme and authority, without a trailing slash.
    origin: String,
    /// `Host` header value.
    host: String,
    /// Absolute path of the bucket; object keys are appended to it.
    bucket_path: String,
}

/// Dashboards hand out the endpoint both with and without the bucket appended, and the signed
/// path must be exactly the path requested, so a trailing bucket segment is folded in once.
fn resolve_target(endpoint: &str, bucket: &str) -> UploadTarget {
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

/// The `<Code>` of an S3 error body; the rest of the body can echo request details.
fn s3_error_code(body: &str) -> String {
    body.split_once("<Code>")
        .and_then(|(_, tail)| tail.split_once("</Code>"))
        .map_or_else(String::new, |(code, _)| format!("({code})"))
}

const SIGNED_HEADERS: &str = "host;x-amz-content-sha256;x-amz-date";

struct SigV4Headers {
    amz_date: String,
    authorization: String,
}

fn sign_sigv4_put(
    host: &str,
    canonical_uri: &str,
    region: &str,
    access_key: &str,
    secret_key: &str,
    payload_sha256: &str,
) -> Result<SigV4Headers, PublishError> {
    let now = OffsetDateTime::now_utc();
    let date_fmt = format_description!("[year][month][day]");
    let amz_fmt = format_description!("[year][month][day]T[hour][minute][second]Z");
    let date_stamp = now.format(&date_fmt).map_err(|err| PublishError::R2 {
        url: host.to_string(),
        reason: err.to_string(),
    })?;
    let amz_date = now.format(&amz_fmt).map_err(|err| PublishError::R2 {
        url: host.to_string(),
        reason: err.to_string(),
    })?;

    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let signature = sigv4_put_signature(
        host,
        canonical_uri,
        region,
        secret_key,
        payload_sha256,
        &date_stamp,
        &amz_date,
    )?;
    let signed_headers = SIGNED_HEADERS;

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );
    Ok(SigV4Headers {
        amz_date,
        authorization,
    })
}

/// SigV4 signature of a path-style `PUT` that signs the host, payload hash and timestamp.
fn sigv4_put_signature(
    host: &str,
    canonical_uri: &str,
    region: &str,
    secret_key: &str,
    payload_sha256: &str,
    date_stamp: &str,
    amz_date: &str,
) -> Result<String, PublishError> {
    let canonical_headers =
        format!("host:{host}\nx-amz-content-sha256:{payload_sha256}\nx-amz-date:{amz_date}\n");
    let canonical_req =
        format!("PUT\n{canonical_uri}\n\n{canonical_headers}\n{SIGNED_HEADERS}\n{payload_sha256}");
    let req_hash = hex_sha256(canonical_req.as_bytes());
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

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    to_hex(&digest)
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}
