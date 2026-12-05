//! Port helpers for tests that run in parallel processes.

use std::{
    io,
    net::SocketAddr,
    ops::Range,
    sync::atomic::{AtomicU32, Ordering},
};

use tokio::net::TcpSocket;

/// Below Linux's default ephemeral range (32768..60999), so the kernel never
/// hands these ports out for `bind(0)` or as the source port of a connection.
const PORTS: Range<u32> = 20_000..32_000;

/// `N` distinct ports on 127.0.0.1 that were free when chosen, for a server
/// under test to listen on. Each process starts at its own offset in the range.
pub fn free_ports<const N: usize>() -> io::Result<[u16; N]> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let span = PORTS.end - PORTS.start;
    let mut free = [0; N];
    let mut found = 0;
    for _ in 0..span {
        if found == N {
            return Ok(free);
        }
        let offset = (std::process::id().wrapping_mul(61) + NEXT.fetch_add(1, Ordering::Relaxed)) % span;
        let port = u16::try_from(PORTS.start + offset).map_err(io::Error::other)?;
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            free[found] = port;
            found += 1;
        }
    }
    if found == N {
        Ok(free)
    } else {
        Err(io::Error::from(io::ErrorKind::AddrInUse))
    }
}

/// A port on 127.0.0.1 that refuses connections for as long as this value
/// lives: it is bound without listening, so no other socket can take it.
pub struct RefusedPort(TcpSocket);

impl RefusedPort {
    pub fn bind() -> io::Result<Self> {
        let socket = TcpSocket::new_v4()?;
        socket.bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
        Ok(Self(socket))
    }

    pub fn port(&self) -> u16 {
        self.0.local_addr().map_or(0, |a| a.port())
    }
}
