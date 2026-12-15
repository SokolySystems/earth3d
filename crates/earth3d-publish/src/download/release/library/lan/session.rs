//! The host owns the listener. An independent control handle can interrupt a
//! blocked handshake or a paced transfer without waiting for the worker.
use super::*;
use std::{
    net::Shutdown,
    sync::{Condvar, Mutex, MutexGuard},
    time::Instant,
};

/// Positive conditions required together. Unknown conditions pause service.
#[derive(Clone, Copy, Default)]
pub struct Conditions {
    /// The host is on external power.
    pub external_power: bool,
    /// The interface is unmetered.
    pub unmetered: bool,
    /// No active flight or performance pressure.
    pub idle: bool,
}

#[derive(Default)]
struct State {
    enabled: bool,
    closed: bool,
    active: Option<TcpStream>,
}

#[derive(Default)]
struct Signal {
    state: Mutex<State>,
    changed: Condvar,
}

impl Signal {
    fn lock(&self) -> Result<MutexGuard<'_, State>, LanError> {
        self.state.lock().map_err(|_| LanError::Denied)
    }

    fn change(&self, enabled: bool, close: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closed |= close;
        state.enabled = enabled && !state.closed;
        if !state.enabled
            && let Some(socket) = state.active.take()
        {
            socket.shutdown(Shutdown::Both).ok();
        }
        self.changed.notify_all();
    }

    fn wait_blocking(&self, until: Instant) -> Result<(), LanError> {
        let state = self.lock()?;
        let delay = until.saturating_duration_since(Instant::now());
        let (state, _) = self
            .changed
            .wait_timeout_while(state, delay, |s| s.active.is_some())
            .map_err(|_| LanError::Denied)?;
        if state.active.is_none() {
            return Err(LanError::Denied);
        }
        Ok(())
    }
}

/// Retain with the host's consent UI. Dropping this handle irreversibly stops
/// the session, including an active connection. Stop the host listener too.
pub struct Control(Arc<Signal>);

impl Control {
    /// Publish current host conditions. A pause cancels the current socket.
    pub fn update(&self, conditions: Conditions) {
        self.0.change(
            conditions.external_power && conditions.unmetered && conditions.idle,
            false,
        );
    }

    /// Stop all service for this consent, including the active socket.
    pub fn revoke(&self) {
        self.0.change(false, true);
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.revoke();
    }
}

/// All approved peers and archives share one total allowance. Initially paused.
pub struct Session<'p, 'l> {
    server: &'p Server,
    shares: Vec<LocalShare<'l>>,
    remaining: u64,
    signal: Arc<Signal>,
    ends: Instant,
    rate: u64,
}

impl Pair {
    /// Bind an approved archive to this peer. No socket is opened. Supply a
    /// positive payload rate in bytes per second and a maximum wall duration.
    /// Start only by confirming all host conditions via [Control::update].
    ///
    /// # Errors
    ///
    /// Rejects zero limits and unrepresentable expiration times.
    pub fn session<'p, 'l>(
        &'p self,
        share: LocalShare<'l>,
        lifetime: Duration,
        bytes_per_second: u64,
    ) -> Result<(Session<'p, 'l>, Control), LanError> {
        let cap = share.remaining_bytes();
        self.server
            .session(vec![share], lifetime, bytes_per_second, cap)
    }
}

impl Server {
    pub(super) fn session<'p, 'l>(
        &'p self,
        shares: Vec<LocalShare<'l>>,
        lifetime: Duration,
        bytes_per_second: u64,
        remaining: u64,
    ) -> Result<(Session<'p, 'l>, Control), LanError> {
        if bytes_per_second == 0 || lifetime.is_zero() || remaining == 0 || shares.is_empty() {
            return Err(LanError::Denied);
        }
        let signal = Arc::new(Signal::default());
        let ends = Instant::now()
            .checked_add(lifetime)
            .ok_or(LanError::Denied)?;
        let session = Session {
            server: self,
            shares,
            remaining,
            signal: signal.clone(),
            ends,
            rate: bytes_per_second,
        };
        Ok((session, Control(signal)))
    }
}

impl Session<'_, '_> {
    /// Unreserved payload bytes. An interrupted send is not refunded.
    #[must_use]
    pub const fn remaining_bytes(&self) -> u64 {
        self.remaining
    }

    /// Serve one request on a host-accepted socket from a blocking worker.
    /// Charge the allowance before writing. Release at most 16 KiB per paced
    /// write, including the first. The timeout includes handshake and pacing.
    ///
    /// # Errors
    ///
    /// Drops paused, expired, malformed, unpaired or unauthorized requests.
    pub fn serve_one_blocking(
        &mut self,
        stream: TcpStream,
        timeout: Duration,
    ) -> Result<u64, LanError> {
        let now = Instant::now();
        let timeout = timeout.min(self.ends.saturating_duration_since(now));
        let deadline = now.checked_add(timeout).ok_or(LanError::Denied)?;
        {
            let mut state = self.signal.lock()?;
            if !state.enabled || timeout.is_zero() || self.remaining_bytes() == 0 {
                return Err(LanError::Denied);
            }
            state.active = Some(stream.try_clone()?);
            self.signal.changed.notify_all();
        }
        let result = self.exchange_blocking(stream, timeout, deadline);
        self.signal.lock()?.active = None;
        result
    }

    fn exchange_blocking(
        &mut self,
        stream: TcpStream,
        timeout: Duration,
        deadline: Instant,
    ) -> Result<u64, LanError> {
        let mut stream = self
            .server
            .accept_blocking(Channel::new(stream, timeout)?)?;
        let request = range::header_blocking(&mut stream)?;
        let digest = Block::digest(&request)?;
        let position = self
            .shares
            .iter()
            .position(|s| s.sha256 == digest)
            .ok_or(LanError::Denied)?;
        let share = self.shares.get(position).ok_or(LanError::Denied)?;
        let size = share.size;
        let (id, block) = Block::parse(&request, size)?;
        if block.len > self.remaining || block.len > share.remaining_bytes() {
            return Err(LanError::Denied);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if self.cost(block.len) > remaining || self.signal.lock()?.active.is_none() {
            return Err(LanError::Denied);
        }
        let bytes = self
            .shares
            .get_mut(position)
            .ok_or(LanError::Denied)?
            .read_chunk_blocking(id, block.index)?;
        self.remaining -= block.len;
        let start = Instant::now();
        if self.cost(block.len) > deadline.saturating_duration_since(start) {
            return Err(LanError::Denied);
        }
        stream.write_all(block.response(size).as_bytes())?;
        let mut sent = 0;
        for slice in bytes.chunks(16 << 10) {
            sent += slice.len() as u64;
            let until = start.checked_add(self.cost(sent)).ok_or(LanError::Denied)?;
            self.signal.wait_blocking(until)?;
            stream.write_all(slice)?;
        }
        stream.conn.send_close_notify();
        stream.flush()?;
        Ok(sent)
    }

    fn cost(&self, bytes: u64) -> Duration {
        Duration::from_nanos((bytes * 1_000_000_000).div_ceil(self.rate))
    }
}

#[cfg(test)]
impl Control {
    pub(crate) fn wait_for_socket_blocking(&self, timeout: Duration) {
        let state = self.0.lock().unwrap();
        let (state, _) = self
            .0
            .changed
            .wait_timeout_while(state, timeout, |s| s.active.is_none())
            .unwrap();
        assert!(state.active.is_some());
    }
}
