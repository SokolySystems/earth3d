//! Ed25519 over the original payload bytes. Never reserialize before verification.

use std::path::Path;

use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};

use super::{PublishError, digest, json, read_blocking, reject};

const DOMAIN: &[u8] = b"earth3d:map-release:v1\0";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Envelope {
    pub payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Trust {
    pub region_id: String,
    pub min_revision: u64,
    keys: Vec<String>,
}

fn message(payload: &str) -> Vec<u8> {
    [DOMAIN, payload.as_bytes()].concat()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode<const N: usize>(s: &str) -> Result<[u8; N], PublishError> {
    let mut bytes = [0; N];
    if s.len() != N * 2 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(reject(format!("expected {N} bytes of hex")));
    }
    for (dest, pair) in bytes.iter_mut().zip(s.as_bytes().as_chunks::<2>().0) {
        let pair = std::str::from_utf8(pair).map_err(|_| reject("invalid hex"))?;
        *dest = u8::from_str_radix(pair, 16).map_err(|_| reject("invalid hex"))?;
    }
    Ok(bytes)
}

pub(super) fn sign_blocking(
    key_path: &Path,
    payload: String,
) -> Result<(Envelope, String), PublishError> {
    // OpenSSL also writes PKCS#8 v1 without the optional public key.
    let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(&read_blocking(key_path)?)
        .map_err(|e| reject(format!("invalid Ed25519 PKCS#8 private key: {e}")))?;
    let signature = hex(pair.sign(&message(&payload)).as_ref());
    Ok((
        Envelope { payload, signature },
        hex(pair.public_key().as_ref()),
    ))
}

impl Envelope {
    pub fn id(&self) -> String {
        digest(self.payload.as_bytes())
    }

    pub(super) fn verify_blocking(
        &self,
        trust_path: &Path,
        region: &str,
    ) -> Result<Trust, PublishError> {
        let trust: Trust = json(&read_blocking(trust_path)?)?;
        if trust.region_id != region {
            return Err(reject("trust policy does not cover requested region"));
        }
        let msg = message(&self.payload);
        let sig = decode::<64>(&self.signature)?;
        for key in &trust.keys {
            let public = UnparsedPublicKey::new(&ED25519, decode::<32>(key)?);
            if public.verify(&msg, &sig).is_ok() {
                return Ok(trust);
            }
        }
        Err(reject("no trusted Ed25519 signature for release"))
    }
}
