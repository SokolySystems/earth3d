//! Signed subranges for resumable library transfers. The full archive digest
//! remains authoritative even when every individual range matches.

use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

use super::{
    ArtifactRecord, MAX_METADATA_BYTES, PublishError, Sha256, digest, installation::io, reject,
};
use sha2::Digest;

pub(super) const BYTES: u64 = 1 << 20;
pub(super) type Index = BTreeMap<String, Vec<String>>;

pub(super) fn validate(art: &ArtifactRecord, hashes: &[String]) -> Result<(), PublishError> {
    if art.size_bytes <= BYTES
        || hashes.len() as u64 != art.size_bytes.div_ceil(BYTES)
        || hashes.iter().any(|hash| {
            hash.len() != 64
                || !hash
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
    {
        return Err(reject(format!("invalid chunk index for {}", art.path)));
    }
    Ok(())
}

pub(super) fn index_blocking(
    path: &Path,
    art: &ArtifactRecord,
    index: &mut Index,
) -> Result<(), PublishError> {
    let count = art.size_bytes.div_ceil(BYTES);
    let used: usize = index.values().map(Vec::len).sum();
    if count.saturating_add(used as u64) > MAX_METADATA_BYTES / 64 {
        return Err(reject("chunk index exceeds release metadata budget"));
    }
    let mut file = File::open(path).map_err(|e| io(path, e))?;
    let mut hashes = Vec::new();
    let mut all = Sha256::new();
    let mut buf = vec![0; BYTES as usize];
    if file.metadata().map_err(|e| io(path, e))?.len() != art.size_bytes {
        return Err(reject(format!("unexpected length of {}", art.path)));
    }
    for offset in (0..art.size_bytes).step_by(BYTES as usize) {
        buf.truncate((art.size_bytes - offset).min(BYTES) as usize);
        file.read_exact(&mut buf).map_err(|e| io(path, e))?;
        all.update(&buf);
        hashes.push(digest(&buf));
    }
    if format!("{:x}", all.finalize()) != art.sha256_hex {
        return Err(reject(format!("unverified archive {}", art.path)));
    }
    index.insert(art.sha256_hex.clone(), hashes);
    Ok(())
}
