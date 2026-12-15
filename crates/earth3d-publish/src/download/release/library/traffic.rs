//! Local accounting for the lifetime of one library. Only aggregate counts and
//! durations cross the worker boundary. A publisher can be a CDN, so a client
//! GET does not imply an origin read.

use super::Library;
use serde::Serialize;
use std::{
    io::{self, Read},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Logical HTTP reads. Payload is measured as consumed by the archive or
/// metadata reader, excluding headers, transport framing and unread bodies.
#[derive(Default, Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct HttpTraffic {
    /// Attempted GETs, including connection failures.
    pub requests: u64,
    /// Bytes read even when the selection fails verification.
    pub body_bytes: u64,
    /// Connection, status, header or incomplete body failures.
    pub failures: u64,
    /// Accumulated wait for headers or request failure, in microseconds.
    pub headers_us: u128,
    /// Time in response body reads, excluding archive verification.
    pub read_us: u128,
}

/// Aggregate delivery for one library instance. Excludes publisher directories,
/// local adoption and offline reads. Mirror counters include host-provided mirrors.
#[derive(Default, Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct DeliveryTraffic {
    /// Signed release traffic.
    pub releases: HttpTraffic,
    /// Whole objects and range requests combined.
    pub archives: HttpTraffic,
    /// Subset of archive requests that used HTTP Range.
    pub range_requests: u64,
    /// Signed release responses reused on conditional GET.
    pub not_modified: u64,
    /// Metadata body bytes avoided by revalidation.
    pub saved_metadata_bytes: u64,
    /// Attempts to read from an eligible local mirror.
    pub mirror_requests: u64,
    /// Independently verified mirror blocks.
    pub mirror_hits: u64,
    /// Mirror payload bytes accepted by the verifier.
    pub mirror_bytes: u64,
    /// Invalid or truncated bytes received from a mirror.
    pub rejected_mirror_bytes: u64,
    /// Combined local mirror wait, in microseconds.
    pub mirror_us: u128,
}

impl Library {
    /// Snapshot completed reads including failed steps. The totals cover all
    /// callers sharing this instance. They are neither persisted nor uploaded.
    #[must_use]
    pub fn delivery_traffic(&self) -> DeliveryTraffic {
        self.publisher.meter.snapshot()
    }
}

/// Marginal request and payload costs. No storage, provider allowances or taxes.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct DeliveryCost {
    /// Logical publisher request charges in USD.
    pub requests_usd: f64,
    /// Publisher response body charges in USD, using decimal GB.
    pub egress_usd: f64,
    /// Combined estimate in USD.
    pub total_usd: f64,
    /// Combined estimate divided by the supplied hours, when available.
    pub usd_per_flight_hour: Option<f64>,
}

impl DeliveryTraffic {
    /// Estimate marginal charges at caller-supplied rates. Invalid or overflowing
    /// inputs return None. Use actual flight duration rather than download time.
    #[must_use]
    pub fn estimate(
        &self,
        usd_per_million: f64,
        usd_per_gb: f64,
        flight_hours: Option<f64>,
    ) -> Option<DeliveryCost> {
        if [usd_per_million, usd_per_gb]
            .iter()
            .any(|n| !n.is_finite() || *n < 0.)
            || flight_hours.is_some_and(|n| !n.is_finite() || n <= 0.)
        {
            return None;
        }
        let count = self.releases.requests as f64 + self.archives.requests as f64;
        let bytes = self.releases.body_bytes as f64 + self.archives.body_bytes as f64;
        let requests_usd = (count / 1e6) * usd_per_million;
        let egress_usd = (bytes / 1e9) * usd_per_gb;
        let total_usd = requests_usd + egress_usd;
        let usd_per_flight_hour = flight_hours.map(|h| total_usd / h);
        if !total_usd.is_finite() || usd_per_flight_hour.is_some_and(|n| !n.is_finite()) {
            return None;
        }
        Some(DeliveryCost {
            requests_usd,
            egress_usd,
            total_usd,
            usd_per_flight_hour,
        })
    }
}

#[derive(Default, Clone)]
pub(super) struct Meter(Arc<Mutex<DeliveryTraffic>>);

impl Meter {
    fn snapshot(&self) -> DeliveryTraffic {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn mirror(&self, bytes: u64, accepted: bool, wait: Duration) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.mirror_requests = s.mirror_requests.wrapping_add(1);
        s.mirror_us = s.mirror_us.saturating_add(wait.as_micros());
        if accepted {
            s.mirror_hits = s.mirror_hits.wrapping_add(1);
            s.mirror_bytes = s.mirror_bytes.saturating_add(bytes);
        } else {
            s.rejected_mirror_bytes = s.rejected_mirror_bytes.saturating_add(bytes);
        }
    }

    pub fn start(&self, archive_size: Option<u64>, range: bool) -> Readout {
        Readout {
            meter: self.clone(),
            start: Instant::now(),
            headers: None,
            expected: archive_size,
            range,
            bytes: 0,
            reading: Duration::ZERO,
            complete: false,
            saved: None,
        }
    }
}

// Merge once per response, even when a caller returns early on a bad header
// or hash. Never lock per socket read or while waiting for the network.
pub(super) struct Readout {
    meter: Meter,
    start: Instant,
    headers: Option<Duration>,
    expected: Option<u64>,
    range: bool,
    bytes: u64,
    reading: Duration,
    complete: bool,
    saved: Option<u64>,
}

impl Readout {
    pub fn headers(&mut self) {
        self.headers = Some(self.start.elapsed());
    }
    pub fn revalidated(mut self, bytes: u64) {
        self.saved = Some(bytes);
        self.complete = true;
    }
    pub fn body(self, response: ureq::Response) -> impl Read {
        Body {
            inner: response.into_reader(),
            report: self,
        }
    }
}

impl Drop for Readout {
    fn drop(&mut self) {
        let mut s = self.meter.0.lock().unwrap_or_else(|e| e.into_inner());
        if self.range {
            s.range_requests = s.range_requests.wrapping_add(1);
        }
        if let Some(bytes) = self.saved {
            s.not_modified = s.not_modified.wrapping_add(1);
            s.saved_metadata_bytes = s.saved_metadata_bytes.saturating_add(bytes);
        }
        let stats = if self.expected.is_some() {
            &mut s.archives
        } else {
            &mut s.releases
        };
        stats.requests = stats.requests.wrapping_add(1);
        stats.body_bytes = stats.body_bytes.saturating_add(self.bytes);
        stats.headers_us = stats.headers_us.saturating_add(
            self.headers
                .unwrap_or_else(|| self.start.elapsed())
                .as_micros(),
        );
        stats.read_us = stats.read_us.saturating_add(self.reading.as_micros());
        if !self.complete {
            stats.failures = stats.failures.wrapping_add(1);
        }
    }
}

struct Body<R> {
    inner: R,
    report: Readout,
}

impl<R: Read> Read for Body<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let start = Instant::now();
        let result = self.inner.read(buf);
        let s = &mut self.report;
        s.reading = s.reading.saturating_add(start.elapsed());
        let n = result?;
        s.bytes = s.bytes.saturating_add(n as u64);
        s.complete = match s.expected {
            Some(size) => size == s.bytes,
            None => n == 0 && !buf.is_empty(),
        };
        Ok(n)
    }
}
