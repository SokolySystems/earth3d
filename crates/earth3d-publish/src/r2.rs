//! Cloudflare R2 / S3-compatible upload planner and pure-Rust AWS SigV4 uploader.

use std::path::{Path, PathBuf};

use earth3d_core::{ArtifactKind, RegionManifest};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::macros::format_description;

use crate::error::PublishError;

type HmacSha256 = Hmac<Sha256>;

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
    let endpoint = cfg.endpoint.trim_end_matches('/');
    let host = endpoint
        .strip_prefix("https://")
        .or_else(|| endpoint.strip_prefix("http://"))
        .unwrap_or(endpoint)
        .split('/')
        .next()
        .unwrap_or(endpoint);
    let mut uploaded = 0_usize;

    for item in items {
        let body = std::fs::read(&item.local_path).map_err(|source| PublishError::Io {
            path: item.local_path.clone(),
            source,
        })?;
        let url = format!("{endpoint}/{}/{}", cfg.bucket, item.key);
        let uri_path = format!("/{}/{}", cfg.bucket, item.key);
        let auth = sign_sigv4_put(
            host,
            &uri_path,
            &cfg.region,
            access_key,
            secret_key,
            &item.sha256_hex,
        )?;
        let resp = ureq::put(&url)
            .set("Host", host)
            .set("x-amz-date", &auth.amz_date)
            .set("x-amz-content-sha256", &item.sha256_hex)
            .set("Content-Type", &item.content_type)
            .set("Cache-Control", &item.cache_control)
            .set("Authorization", &auth.authorization)
            .send_bytes(&body)
            .map_err(|err| PublishError::R2 {
                url: url.clone(),
                reason: err.to_string(),
            })?;
        if resp.status() >= 300 {
            return Err(PublishError::R2 {
                url,
                reason: format!("HTTP {}", resp.status()),
            });
        }
        uploaded = uploaded.wrapping_add(1);
    }
    Ok(uploaded)
}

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

    let canonical_headers =
        format!("host:{host}\nx-amz-content-sha256:{payload_sha256}\nx-amz-date:{amz_date}\n");
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_req =
        format!("PUT\n{canonical_uri}\n\n{canonical_headers}\n{signed_headers}\n{payload_sha256}");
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
    let signature = to_hex(&sig_bytes);

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );
    Ok(SigV4Headers {
        amz_date,
        authorization,
    })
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
