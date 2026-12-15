//! Deliberately accept only the canonical single-range messages emitted here.
//! One exchange per socket, no request body, pipelining, redirects or encoding.

use super::{LanError, NAME, Read};
use crate::download::release::chunks::BYTES;

pub(super) struct Block {
    pub index: u64,
    start: u64,
    end: u64,
    pub(super) len: u64,
}

pub(super) fn header_blocking(input: &mut impl Read) -> Result<String, LanError> {
    let mut bytes = Vec::with_capacity(256);
    let mut byte = [0];
    while bytes.len() < 512 {
        input.read_exact(&mut byte)?;
        bytes.extend_from_slice(&byte);
        if bytes.ends_with(b"\r\n\r\n") {
            return String::from_utf8(bytes).map_err(|_| LanError::Denied);
        }
    }
    Err(LanError::Denied)
}

impl Block {
    pub(super) fn new(sha: &str, index: u64, len: u64) -> Result<Self, LanError> {
        if sha.len() != 64
            || !sha
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || !(1..=BYTES).contains(&len)
        {
            return Err(LanError::Denied);
        }
        let start = index.checked_mul(BYTES).ok_or(LanError::Denied)?;
        let end = start.checked_add(len - 1).ok_or(LanError::Denied)?;
        Ok(Self {
            index,
            start,
            end,
            len,
        })
    }

    pub(super) fn request(&self, sha: &str) -> String {
        format!(
            "GET /v1/{sha} HTTP/1.1\r\nHost: {NAME}\r\nRange: bytes={}-{}\r\nConnection: close\r\n\r\n",
            self.start, self.end
        )
    }

    pub(super) fn digest(text: &str) -> Result<&str, LanError> {
        text.strip_prefix("GET /v1/")
            .and_then(|s| s.split_once(' '))
            .map(|(id, _)| id)
            .ok_or(LanError::Denied)
    }

    pub(super) fn parse(text: &str, total: u64) -> Result<(&str, Self), LanError> {
        let sha = Self::digest(text)?;
        let start = text
            .split_once("Range: bytes=")
            .and_then(|(_, s)| s.split_once('-'))
            .and_then(|(n, _)| n.parse::<u64>().ok())
            .ok_or(LanError::Denied)?;
        let block = Self::new(sha, start / BYTES, total.saturating_sub(start).min(BYTES))?;
        if text != block.request(sha) {
            return Err(LanError::Denied);
        }
        Ok((sha, block))
    }

    pub(super) fn response(&self, total: u64) -> String {
        format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.start, self.end, self.len
        )
    }

    pub(super) fn validate_response(&self, text: &str) -> Result<(), LanError> {
        let total = text
            .split_once("Content-Range: bytes ")
            .and_then(|(_, s)| s.split_once('/'))
            .and_then(|(_, s)| s.split_once("\r\n"))
            .and_then(|(n, _)| n.parse::<u64>().ok())
            .ok_or(LanError::Denied)?;
        if total <= self.end
            || (self.len < BYTES && total - self.start != self.len)
            || text != self.response(total)
        {
            return Err(LanError::Denied);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
