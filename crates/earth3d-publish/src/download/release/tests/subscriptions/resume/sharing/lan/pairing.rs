use super::*;
use crate::library::lan::{Approval, Device, LinkEvent, OfferLimits};
use std::{
    net::{Ipv4Addr, SocketAddr, TcpStream},
    sync::mpsc,
};

mod tests;

fn devices() -> (Device, crate::library::lan::LinkStop) {
    Device::new(rustls::ClientConfig::builder().crypto_provider().clone())
}

fn limits() -> OfferLimits {
    OfferLimits {
        address: Ipv4Addr::LOCALHOST.into(),
        conditions: IDLE,
        lifetime: TIMEOUT,
        rate: 32 << 20,
        block_timeout: TIMEOUT,
    }
}

fn listening(events: &mpsc::Receiver<LinkEvent>) -> SocketAddr {
    let LinkEvent::Listening(addr) = events.recv_timeout(TIMEOUT).unwrap() else {
        panic!("missing local endpoint");
    };
    addr
}

fn compare(events: &mpsc::Receiver<LinkEvent>) -> Approval {
    let LinkEvent::Compare(prompt) = events.recv_timeout(TIMEOUT).unwrap() else {
        panic!("missing device check");
    };
    prompt
}
