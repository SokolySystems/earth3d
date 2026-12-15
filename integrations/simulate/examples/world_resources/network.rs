//! Standalone inventory window. Flight hosts supply their own live conditions.
use super::*;
use earth3d_simulate::{lan::Conditions, panel::LocalNetwork};
use std::{net::Ipv4Addr, sync::mpsc, time::Instant};
use winit::event_loop::ControlFlow;

#[derive(Clone)]
pub(super) struct Policy {
    pub interface: String,
    pub unmetered: bool,
}

impl Policy {
    fn powered_blocking(&self) -> Option<bool> {
        if !self.unmetered || !cfg!(target_os = "macos") {
            return None;
        }
        let power = std::process::Command::new("/usr/bin/pmset")
            .args(["-g", "batt"])
            .output()
            .ok()?;
        Some(power.status.success() && String::from_utf8(power.stdout).ok()?.contains("'AC Power'"))
    }

    fn address_blocking(&self) -> Option<Ipv4Addr> {
        if !cfg!(target_os = "macos") || !self.interface.starts_with("en") {
            return None;
        }
        let result = std::process::Command::new("/usr/sbin/ipconfig")
            .args(["getifaddr", &self.interface])
            .output()
            .ok()?;
        let address: Ipv4Addr = String::from_utf8(result.stdout).ok()?.trim().parse().ok()?;
        (result.status.success() && (address.is_private() || address.is_link_local()))
            .then_some(address)
    }
}

pub(super) fn input(panel: &mut ResourcePanel, key: &Key) -> bool {
    match key {
        Key::Named(NamedKey::Backspace) => panel.device_input(None),
        Key::Character(s) => s
            .chars()
            .next()
            .is_some_and(|c| panel.device_input(Some(c))),
        _ => false,
    }
}

pub(super) struct Watch {
    network: LocalNetwork,
    next_sample: Instant,
    next_draw: Instant,
    pending: Option<mpsc::Receiver<(Option<Ipv4Addr>, bool)>>,
}

impl Watch {
    pub fn new(ui: &mut ResourcePanel, policy: Option<&Policy>) -> Self {
        #[allow(
            deprecated,
            reason = "use the ring backend selected by the standalone LAN build without installing a global TLS provider"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let network = LocalNetwork {
            address: None,
            conditions: Conditions {
                external_power: false,
                unmetered: policy.is_some_and(|p| p.unmetered),
                idle: true,
            },
            provider,
        };
        ui.set_local_network(policy.map(|_| network.clone()));
        Self {
            network,
            next_sample: Instant::now(),
            next_draw: Instant::now(),
            pending: None,
        }
    }

    fn sample(&mut self, now: Instant, ui: &mut ResourcePanel, runtime: &Handle, policy: &Policy) {
        if let Some(rx) = &self.pending {
            let (address, powered) = match rx.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Disconnected) => (None, false),
                Err(mpsc::TryRecvError::Empty) if now < self.next_sample => return,
                Err(mpsc::TryRecvError::Empty) => (None, false),
            };
            self.pending = None;
            if self.network.address != address || self.network.conditions.external_power != powered
            {
                self.next_draw = now;
            }
            self.network.address = address;
            self.network.conditions.external_power = powered;
            ui.set_local_network(Some(self.network.clone()));
        }
        if now >= self.next_sample {
            let (tx, rx) = mpsc::sync_channel(1);
            let policy = policy.clone();
            let sharing = ui.reviewing_share();
            drop(runtime.spawn_blocking(move || {
                let address = policy.address_blocking();
                let powered = sharing && policy.powered_blocking().unwrap_or(false);
                tx.send((address, powered)).ok();
            }));
            self.pending = Some(rx);
            self.next_sample = now + Duration::from_secs(1);
        }
    }

    pub fn tick(
        &mut self,
        events: &ActiveEventLoop,
        window: &Window,
        ui: &mut ResourcePanel,
        runtime: &Handle,
        policy: &Policy,
    ) {
        let now = Instant::now();
        let review = (policy.unmetered && ui.reviewing_share()) || ui.reviewing_receive();
        if review {
            self.sample(now, ui, runtime, policy);
        } else {
            self.pending = None;
            self.next_sample = now;
            if self.network.conditions.external_power {
                self.network.conditions.external_power = false;
                ui.set_local_network(Some(self.network.clone()));
            }
        }
        if !review && !ui.device_active() {
            events.set_control_flow(ControlFlow::Wait);
            return;
        }
        if now >= self.next_draw {
            window.request_redraw();
            self.next_draw = now + Duration::from_millis(100);
        }
        let wake = if ui.device_active() || self.pending.is_some() {
            self.next_draw
        } else {
            self.next_sample
        };
        events.set_control_flow(ControlFlow::WaitUntil(wake));
    }
}
