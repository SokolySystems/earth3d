//! Inventory and verification stay on the panel worker. Only the prompt and
//! cancellation handle cross into the render loop.

#[cfg(test)]
mod tests;
mod worker;
pub(super) use worker::Task;

use super::{Library, PanelJob, PublishError, Request, ResourcePanel};
use crate::{
    lan::{Approval, Conditions, Device, LinkEvent, LinkStop, Nearby},
    resources::APP,
};
use earth3d_publish::library::ShareOptions;
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, mpsc},
};

/// Available host resources. Setting these never starts a connection.
/// Withdraw immediately when the host goes offline. Conditions must be
/// refreshed on power, network and flight changes.
#[derive(Clone)]
pub struct LocalNetwork {
    /// Specific local IPv4 interface. None allows receiving only.
    pub address: Option<Ipv4Addr>,
    /// Positive permission signals. Unknown conditions disable uploading.
    pub conditions: Conditions,
    /// TLS implementation selected by the host application.
    pub provider: Arc<rustls::crypto::CryptoProvider>,
}

impl LocalNetwork {
    pub(super) fn ready(&self) -> bool {
        let c = self.conditions;
        self.address.is_some() && c.idle && c.unmetered && c.external_power
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Open,
    Back,
    Layer(usize),
    Rate(u64),
    Minutes(u64),
    Invite,
    Advertise,
    Find,
    Pair(usize),
    Receive(bool),
    Join,
    Approve,
    Stop,
    Clear,
    Network,
}

pub(super) struct Review {
    pub region: String,
    pub options: Option<ShareOptions>,
    pub selected: usize,
    pub rate: u64,
    pub minutes: u64,
    pub unmetered: bool,
    pub receive: bool,
    pub endpoint: String,
    pub nearby: Option<Vec<Nearby>>,
}

impl Review {
    pub(super) fn read_blocking(
        lib: &Library,
        region: &str,
        installed: bool,
    ) -> Result<Self, PublishError> {
        let options = installed
            .then(|| lib.share_options_blocking(APP, region))
            .transpose()?;
        Ok(Self {
            region: region.to_owned(),
            options,
            selected: 0,
            rate: 4,
            minutes: 15,
            unmetered: false,
            receive: false,
            endpoint: String::new(),
            nearby: None,
        })
    }

    pub(super) fn destination(&self) -> Option<SocketAddr> {
        let SocketAddr::V4(addr) = self.endpoint.parse().ok()? else {
            return None;
        };
        let ip = addr.ip();
        ((ip.is_private() || ip.is_link_local() || ip.is_loopback()) && addr.port() != 0)
            .then_some(SocketAddr::V4(addr))
    }
}

pub(super) enum Phase {
    Starting,
    Waiting(SocketAddr),
    Visible(SocketAddr, String),
    Searching(Vec<Nearby>),
    Match(Approval),
    Confirmed,
    Serving(u64),
    Stopping,
}

pub(super) struct Live {
    stop: LinkStop,
    events: mpsc::Receiver<LinkEvent>,
    pub phase: Phase,
}

impl Live {
    fn apply(&mut self, event: LinkEvent) {
        self.phase = match event {
            LinkEvent::Listening(addr) => Phase::Waiting(addr),
            LinkEvent::Visible(addr, code) => Phase::Visible(addr, code),
            LinkEvent::Searching => Phase::Searching(Vec::new()),
            LinkEvent::Found(found) => {
                if let Phase::Searching(list) = &mut self.phase {
                    list.push(found);
                }
                return;
            }
            LinkEvent::Compare(approval) => Phase::Match(approval),
            LinkEvent::Serving => Phase::Serving(0),
            LinkEvent::Sent(bytes) => Phase::Serving(bytes),
        };
    }

    fn stop(&mut self) {
        self.stop.stop();
        self.phase = Phase::Stopping;
    }
}

#[derive(Default)]
pub(super) struct Devices {
    pub host: Option<LocalNetwork>,
    pub review: Option<Review>,
    pub live: Option<Live>,
}

impl Devices {
    pub(super) fn finished(&mut self, review: Option<Review>) {
        if let Some(mut live) = self.live.take()
            && !matches!(live.phase, Phase::Stopping)
            && self.host.is_some()
            && let Some(review) = self.review.as_mut()
        {
            while let Ok(event) = live.events.try_recv() {
                live.apply(event);
            }
            if let Phase::Searching(results) = live.phase {
                review.nearby = Some(results);
                return;
            }
        }
        self.review = review.filter(|_| self.host.is_some());
    }

    pub(super) fn open(&self) -> bool {
        self.review.is_some()
    }

    pub(super) fn poll(&mut self, online: bool) {
        if !online && let Some(review) = self.review.as_mut() {
            review.nearby = None;
        }
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if self.review.as_ref().is_some_and(|r| r.receive) && !online {
            live.stop();
        }
        if matches!(live.phase, Phase::Stopping) {
            return;
        }
        while let Ok(event) = live.events.try_recv() {
            live.apply(event);
        }
    }
}

impl ResourcePanel {
    /// Enable the device tab for this host or withdraw access. A changed
    /// interface or loss of permission cancels the outstanding invitation.
    pub fn set_local_network(&mut self, network: Option<LocalNetwork>) {
        let receive = self.devices.review.as_ref().is_some_and(|r| r.receive);
        let previous = self.devices.host.as_ref().and_then(|h| h.address);
        let current = network.as_ref().and_then(|h| h.address);
        let changed = previous != current && previous.is_some();
        let lost = self.devices.host.as_ref().is_some_and(LocalNetwork::ready)
            && !network.as_ref().is_some_and(LocalNetwork::ready);
        if self
            .devices
            .host
            .as_ref()
            .is_some_and(|n| n.conditions.idle)
            && (changed || network.as_ref().is_none_or(|n| !n.conditions.idle))
        {
            self.updates.cancel();
        }
        if network.is_none() || changed || (!receive && lost) {
            if let Some(live) = &mut self.devices.live {
                live.stop();
            }
            if network.is_none() || changed {
                self.devices.review = None;
            } else if let Some(review) = self.devices.review.as_mut() {
                review.unmetered = false;
            }
            self.hits.clear();
        }
        self.devices.host = network;
    }

    /// Refresh power and network conditions while reviewing or sharing a layer.
    #[must_use]
    pub fn reviewing_share(&self) -> bool {
        self.devices
            .review
            .as_ref()
            .is_some_and(|r| !r.receive && r.options.as_ref().is_some_and(|o| !o.layers.is_empty()))
    }

    /// The host may update its local receiving interface without opening sockets.
    #[must_use]
    pub fn reviewing_receive(&self) -> bool {
        self.devices.review.as_ref().is_some_and(|r| r.receive)
    }

    /// While true, request redraws for asynchronous device progress.
    #[must_use]
    pub fn device_active(&self) -> bool {
        self.devices.live.is_some()
    }

    /// Append numeric endpoint input, or delete the last character for None.
    /// Returns true when the receiver editor handled the key.
    pub fn device_input(&mut self, input: Option<char>) -> bool {
        let Some(review) = self
            .devices
            .review
            .as_mut()
            .filter(|r| r.receive && !self.busy)
        else {
            return false;
        };
        if let Some(c) = input {
            if !(c.is_ascii_digit() || matches!(c, '.' | ':')) || review.endpoint.len() >= 21 {
                return false;
            }
            review.endpoint.push(c);
        } else {
            review.endpoint.pop();
        }
        review.nearby = None;
        self.hits.clear();
        true
    }

    pub(super) fn click_device(&mut self, action: Action) -> Option<PanelJob> {
        if let Some(live) = &mut self.devices.live {
            match action {
                Action::Stop => live.stop(),
                Action::Approve if matches!(live.phase, Phase::Match(_)) => {
                    if let Phase::Match(code) = std::mem::replace(&mut live.phase, Phase::Confirmed)
                    {
                        code.approve();
                    }
                }
                _ => {}
            }
            return None;
        }
        if self.busy {
            return None;
        }
        if action == Action::Open {
            let (id, row) = self.entries.get(self.selected)?;
            let installed = row
                .saved
                .as_ref()
                .is_some_and(|s| s.interest.active.is_some());
            return self.start(Request::Review(id.clone(), installed));
        }
        let review = self.devices.review.as_mut()?;
        match action {
            Action::Back => self.devices.review = None,
            Action::Layer(index) => review.selected = index,
            Action::Rate(rate) => review.rate = rate,
            Action::Minutes(n) => review.minutes = n,
            Action::Network => review.unmetered = !review.unmetered,
            Action::Receive(enabled) => {
                review.receive = enabled;
                review.unmetered = false;
                review.endpoint.clear();
                review.nearby = None;
            }
            Action::Clear => {
                review.endpoint.clear();
                review.nearby = None;
            }
            Action::Invite | Action::Advertise | Action::Join | Action::Find | Action::Pair(_) => {
                let host = self.devices.host.as_ref()?;
                let (device, stop) = Device::new(host.provider.clone());
                let (tx, events) = mpsc::sync_channel(8);
                let task = Task::create(action, host, review, device, tx)?;
                self.devices.live = Some(Live {
                    stop,
                    events,
                    phase: Phase::Starting,
                });
                return self.start(Request::Device(Box::new(task)));
            }
            _ => {}
        }
        None
    }
}
