//! Extraction of an EPSG code from codes, `EPSG:` strings, OGC URNs, and OGC URLs.

use alloc::string::ToString;

use super::{Crs, CrsError};

impl Crs {
    /// Parses `28992`, `EPSG:28992`, `urn:ogc:def:crs:EPSG::28992`,
    /// `https://www.opengis.net/def/crs/EPSG/0/7415`, `CRS84`, or a compound such as
    /// `EPSG:25832+7837` (the horizontal component is used).
    ///
    /// # Errors
    ///
    /// [`CrsError::Unparseable`] when no code can be found, [`CrsError::UnknownEpsg`] when
    /// the code is unsupported.
    pub fn parse(text: &str) -> Result<Self, CrsError> {
        let lower = text.trim().to_ascii_lowercase();
        if lower.contains("crs84") {
            return Ok(Self::lon_lat());
        }
        if let Some(zone) = adv_utm_zone(&lower) {
            return Self::from_epsg(25800 + zone);
        }
        let code = match lower.find("epsg") {
            Some(at) => lower.get(at + 4..).and_then(first_code),
            None => digits_prefix(&lower),
        };
        match code {
            Some(code) => Self::from_epsg(code),
            None => Err(CrsError::Unparseable(text.to_string())),
        }
    }
}

fn digits_prefix(text: &str) -> Option<u32> {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    text.get(..end)?.parse().ok()
}

/// Skips the optional authority version (`6.12` in URNs, `0` in URLs) before the code.
fn first_code(after_authority: &str) -> Option<u32> {
    let mut tokens = after_authority
        .split([':', '/'])
        .filter(|t| !t.is_empty())
        .peekable();
    let first = *tokens.peek()?;
    if first.contains('.') || first == "0" {
        tokens.next();
    }
    digits_prefix(tokens.next()?)
}

/// German AdV URNs such as `urn:adv:crs:ETRS89_UTM32*DE_DHHN2016_NH` name the ETRS89 UTM zone.
fn adv_utm_zone(lower: &str) -> Option<u32> {
    const MARKER: &str = "etrs89_utm";
    let at = lower.find(MARKER)?;
    digits_prefix(lower.get(at + MARKER.len()..)?)
}
