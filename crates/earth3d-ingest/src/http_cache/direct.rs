//! Bodies read straight from the network into memory, for payloads that are passed on at once
//! and are too many to keep: nothing of them touches the cache directory.

use std::io::Read;

use super::HttpCache;
use crate::error::IngestError;

impl HttpCache {
    /// Asks for `url` once and returns its body, neither reading nor writing the cache. A
    /// body longer than `max_bytes`, or shorter than the length the server announced, is an
    /// error; the caller decides whether and when to ask again.
    ///
    /// # Errors
    ///
    /// Returns [`IngestError::Http`] on transport or status failure, a truncated body, or a
    /// body over `max_bytes`.
    pub fn fetch_uncached_blocking(
        &self,
        url: &str,
        max_bytes: u64,
    ) -> Result<Vec<u8>, IngestError> {
        let http = |reason: String| IngestError::Http {
            url: url.to_string(),
            reason,
        };
        let response = self
            .agent
            .get(url)
            .call()
            .map_err(|err| http(err.to_string()))?;
        // Absent when the transport decoded a compressed body, whose length it describes.
        let announced = response
            .header("Content-Length")
            .and_then(|value| value.trim().parse::<u64>().ok());
        let mut body = Vec::new();
        response
            .into_reader()
            .take(max_bytes.saturating_add(1))
            .read_to_end(&mut body)
            .map_err(|err| http(err.to_string()))?;
        let read = body.len() as u64;
        if read > max_bytes {
            return Err(http(format!("body is larger than {max_bytes} bytes")));
        }
        if let Some(expected) = announced.filter(|expected| *expected != read) {
            return Err(http(format!(
                "body ended after {read} of {expected} announced bytes"
            )));
        }
        Ok(body)
    }
}
