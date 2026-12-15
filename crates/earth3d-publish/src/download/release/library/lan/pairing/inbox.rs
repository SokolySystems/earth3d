//! One ephemeral listener. A waker interrupts idle accept without a self-connection.

use super::{IpAddr, LanError, SocketAddr, channel, stop::Shared};
use mio::{Events, Interest, Poll, Token, Waker, net::TcpListener};
use std::{
    io,
    net::TcpStream,
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) struct Inbox {
    listener: TcpListener,
    poll: Poll,
    events: Events,
}

impl Inbox {
    pub(super) fn open_blocking(shared: &Shared, ip: IpAddr) -> Result<Self, LanError> {
        Self::bind_blocking(shared, SocketAddr::new(ip, 0))
    }

    pub(super) fn bind_blocking(shared: &Shared, addr: SocketAddr) -> Result<Self, LanError> {
        if !channel::local(addr.ip()) {
            return Err(LanError::Denied);
        }
        let poll = Poll::new()?;
        let wake = Arc::new(Waker::new(poll.registry(), Token(1))?);
        shared.listen(wake)?;
        let mut listener = TcpListener::bind(addr)?;
        poll.registry()
            .register(&mut listener, Token(0), Interest::READABLE)?;
        shared.check()?;
        Ok(Self {
            listener,
            poll,
            events: Events::with_capacity(2),
        })
    }

    pub(super) fn address(&self) -> Result<SocketAddr, LanError> {
        Ok(self.listener.local_addr()?)
    }

    pub(super) fn accept_blocking(
        &mut self,
        shared: &Shared,
        limit: Duration,
    ) -> Result<TcpStream, LanError> {
        let start = Instant::now();
        loop {
            shared.check()?;
            let wait = limit.saturating_sub(start.elapsed());
            if wait.is_zero() {
                return Err(io::Error::from(io::ErrorKind::TimedOut).into());
            }
            match self.listener.accept() {
                Ok((stream, peer)) => {
                    if !channel::local(peer.ip()) {
                        continue;
                    }
                    let stream: TcpStream = stream.into();
                    stream.set_nonblocking(false)?;
                    return Ok(stream);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
            if let Err(e) = self.poll.poll(&mut self.events, Some(wait))
                && e.kind() != io::ErrorKind::Interrupted
            {
                return Err(e.into());
            }
        }
    }
}
