//! The UI can interrupt any stage, including waiting for the first connection.

use super::super::{Conditions, Control, LanError};
use std::{
    net::{Shutdown, TcpStream},
    sync::{Arc, Mutex, mpsc},
};

#[derive(Default)]
struct State {
    closed: bool,
    wake: Option<Arc<mio::Waker>>,
    handshake: Option<TcpStream>,
    answer: Option<mpsc::SyncSender<bool>>,
    control: Option<Control>,
}

#[derive(Default)]
pub(in super::super) struct Shared(Mutex<State>);

impl Shared {
    fn change(&self, apply: impl FnOnce(&mut State)) -> Result<(), LanError> {
        let mut state = self.0.lock().map_err(|_| LanError::Denied)?;
        if state.closed {
            return Err(LanError::Denied);
        }
        apply(&mut state);
        Ok(())
    }

    pub(super) fn check(&self) -> Result<(), LanError> {
        self.change(|_| {})
    }

    pub(super) fn closed(&self) -> bool {
        self.check().is_err()
    }

    pub(super) fn listen(&self, wake: Arc<mio::Waker>) -> Result<(), LanError> {
        self.change(|s| s.wake = Some(wake))
    }

    pub(in super::super) fn watch_blocking(&self, stream: &TcpStream) -> Result<(), LanError> {
        let socket = stream.try_clone()?;
        self.change(|s| s.handshake = Some(socket))
    }

    pub(super) fn prompt(&self, answer: mpsc::SyncSender<bool>) -> Result<(), LanError> {
        self.change(|s| s.answer = Some(answer))
    }

    pub(super) fn serve(&self, control: Control) -> Result<(), LanError> {
        self.change(|s| {
            s.control = Some(control);
            s.answer = None;
            s.handshake = None;
        })
    }

    pub(super) fn stop(&self) {
        let state = {
            let mut current = self.0.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(
                &mut *current,
                State {
                    closed: true,
                    ..State::default()
                },
            )
        };
        if let Some(control) = state.control {
            control.revoke();
        }
        if let Some(socket) = state.handshake {
            socket.shutdown(Shutdown::Both).ok();
        }
        if let Some(answer) = state.answer {
            answer.try_send(false).ok();
        }
        if let Some(wake) = state.wake {
            wake.wake().ok();
        }
    }
}

/// Owner-side stop handle. Drop on exit, consent withdrawal or configuration
/// change. A cancelled invitation cannot be resumed by updating conditions.
pub struct LinkStop(pub(super) Arc<Shared>);

impl LinkStop {
    /// Stop accepting and interrupt the active socket or approval prompt.
    pub fn stop(&self) {
        self.0.stop();
    }

    /// End the offer on power, interface or flight changes. Resuming requires
    /// a new explicit invitation.
    pub fn update(&self, conditions: Conditions) {
        if !(conditions.external_power && conditions.unmetered && conditions.idle) {
            self.stop();
        }
    }
}

impl Drop for LinkStop {
    fn drop(&mut self) {
        self.stop();
    }
}
