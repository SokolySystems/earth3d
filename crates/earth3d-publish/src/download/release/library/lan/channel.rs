//! A slow peer must not renew the block deadline with every partial write.
use super::{Duration, LanError, Read, SocketAddr, TcpStream, Write, io};
use std::{net::IpAddr, time::Instant};

pub(super) fn validate(addr: SocketAddr, timeout: Duration) -> Result<(), LanError> {
    if !local(addr.ip()) || timeout.is_zero() || addr.port() == 0 {
        return Err(LanError::Denied);
    }
    Ok(())
}

pub(super) fn local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

pub(super) struct Channel {
    socket: TcpStream,
    start: Instant,
    limit: Duration,
}

impl Channel {
    pub(super) fn new(socket: TcpStream, limit: Duration) -> Result<Self, LanError> {
        validate(socket.peer_addr()?, limit)?;
        validate(socket.local_addr()?, limit)?;
        Ok(Self {
            socket,
            start: Instant::now(),
            limit,
        })
    }

    pub(super) fn connect_blocking(addr: SocketAddr, limit: Duration) -> Result<Self, LanError> {
        let start = Instant::now();
        let socket = TcpStream::connect_timeout(&addr, limit)?;
        let mut channel = Self::new(socket, limit)?;
        channel.start = start;
        Ok(channel)
    }

    pub(super) fn reset_deadline(&mut self, limit: Duration) {
        self.limit = limit;
        self.start = Instant::now();
    }

    pub(super) fn stream(&self) -> &TcpStream {
        &self.socket
    }

    fn remaining(&self) -> io::Result<Duration> {
        self.limit
            .checked_sub(self.start.elapsed())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::ErrorKind::TimedOut.into())
    }
}

impl Read for Channel {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        self.socket.set_read_timeout(Some(self.remaining()?))?;
        self.socket.read(dst)
    }
}

impl Write for Channel {
    fn write(&mut self, src: &[u8]) -> io::Result<usize> {
        self.socket.set_write_timeout(Some(self.remaining()?))?;
        self.socket.write(src)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}
