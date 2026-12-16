//! Client mod UDP datagram sockets (`ClientHost::open_udp_socket`): a voice-chat style
//! transport beside the game connection, whose custom payload route covers handshakes only.
use crate::{AccessRefusal, NoBackend};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Largest datagram a mod socket sends or receives; larger sends are refused and larger
/// incoming datagrams are truncated by the receive buffer, as UDP itself allows.
pub const MAX_UDP_DATAGRAM: usize = 2048;
/// Most datagrams one `poll` call returns, so a flood cannot monopolise a tick.
pub const MAX_UDP_POLL: usize = 64;
/// Most sockets one mod may hold open at once.
pub const MAX_UDP_SOCKETS_PER_MOD: usize = 4;

/// One received datagram and where it came from.
#[derive(Clone, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct UdpDatagram {
    /// Source address as `host:port` text.
    pub source: String,
    /// The datagram bytes, at most [`MAX_UDP_DATAGRAM`].
    pub bytes: Vec<u8>,
}

/// Why `ClientHost::open_udp_socket` refused to open a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum UdpRefusal {
    /// The calling mod's own manifest does not declare `[native] udp_socket`.
    NotPermitted,
    /// The mod already holds [`MAX_UDP_SOCKETS_PER_MOD`] open sockets.
    TooManySockets,
    /// The operating system refused the bind.
    BindFailed,
    /// Sockets are unavailable on this side, phase, host, or without a calling mod.
    Unavailable,
}

impl std::fmt::Display for UdpRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotPermitted => f.write_str("the mod does not declare [native] udp_socket"),
            Self::TooManySockets => f.write_str("too many open mod UDP sockets"),
            Self::BindFailed => f.write_str("the UDP socket could not be bound"),
            Self::Unavailable => f.write_str("UDP sockets are unavailable in this context"),
        }
    }
}

impl std::error::Error for UdpRefusal {}

impl NoBackend for UdpRefusal {
    fn no_backend() -> Self {
        Self::Unavailable
    }
}

impl AccessRefusal for UdpRefusal {
    fn access_refused() -> Self {
        Self::Unavailable
    }
}

/// Why a datagram was not sent. Nothing was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum UdpSendError {
    /// The destination did not resolve to a socket address.
    BadDestination,
    /// The datagram is larger than [`MAX_UDP_DATAGRAM`].
    TooLarge,
    /// The socket is closed.
    Closed,
    /// The operating system refused the send.
    Failed,
}

/// The game's side of an open client UDP socket. Mods interact with it through
/// [`UdpSocketRef`]; a wasm mod holds it by id across the wire boundary.
pub trait UdpDatagramSocket: Send + Sync + 'static {
    /// The bound local address as `host:port` text, empty once closed.
    fn local_addr(&self) -> String;
    /// Send one datagram to `destination` (`host:port`; the host is resolved per send).
    /// Returns the bytes sent.
    fn send_to(&self, destination: &str, bytes: &[u8]) -> Result<u32, UdpSendError>;
    /// Drain up to [`MAX_UDP_POLL`] waiting datagrams without blocking; empty when none
    /// are waiting or the socket is closed.
    fn poll(&self) -> Vec<UdpDatagram>;
    /// Whether the socket is closed.
    fn is_closed(&self) -> bool;
    /// Close the socket and release its port. Later sends refuse with `Closed`.
    fn close(&self);
}
crate::wire::wire_handlers::handler!(dyn UdpDatagramSocket, "UdpDatagramSocket");

/// A held handle to an open client UDP socket (`ClientHost::open_udp_socket`).
///
/// Native mods may send this handle to another thread and poll or send without waiting
/// on the game thread. Dropping the last handle closes the socket.
// no wire: the alias uses the handler's held Arc slot, not a separate value codec.
pub type UdpSocketRef = Arc<dyn UdpDatagramSocket>;

impl std::fmt::Debug for dyn UdpDatagramSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UdpSocketRef")
            .field("local_addr", &self.local_addr())
            .field("closed", &self.is_closed())
            .finish()
    }
}

/// The standard-library socket behind [`UdpSocketRef`]: an ephemeral non-blocking bind.
pub struct StdUdpSocket {
    socket: Mutex<Option<UdpSocket>>,
    local: SocketAddr,
    closed: AtomicBool,
}

impl StdUdpSocket {
    /// Bind an ephemeral local port on all interfaces.
    pub fn bind() -> Result<Arc<Self>, UdpRefusal> {
        let socket = UdpSocket::bind(("0.0.0.0", 0)).map_err(|_| UdpRefusal::BindFailed)?;
        socket
            .set_nonblocking(true)
            .map_err(|_| UdpRefusal::BindFailed)?;
        let local = socket.local_addr().map_err(|_| UdpRefusal::BindFailed)?;
        Ok(Arc::new(Self {
            socket: Mutex::new(Some(socket)),
            local,
            closed: AtomicBool::new(false),
        }))
    }
}

impl UdpDatagramSocket for StdUdpSocket {
    fn local_addr(&self) -> String {
        if self.is_closed() {
            String::new()
        } else {
            self.local.to_string()
        }
    }

    fn send_to(&self, destination: &str, bytes: &[u8]) -> Result<u32, UdpSendError> {
        if bytes.len() > MAX_UDP_DATAGRAM {
            return Err(UdpSendError::TooLarge);
        }
        let addr = destination
            .to_socket_addrs()
            .ok()
            .and_then(|mut addrs| addrs.next())
            .ok_or(UdpSendError::BadDestination)?;
        let guard = self.socket.lock().unwrap();
        let socket = guard.as_ref().ok_or(UdpSendError::Closed)?;
        socket
            .send_to(bytes, addr)
            .map(|sent| sent as u32)
            .map_err(|_| UdpSendError::Failed)
    }

    fn poll(&self) -> Vec<UdpDatagram> {
        let mut out = Vec::new();
        let guard = self.socket.lock().unwrap();
        let Some(socket) = guard.as_ref() else {
            return out;
        };
        let mut buf = [0u8; MAX_UDP_DATAGRAM];
        while out.len() < MAX_UDP_POLL {
            match socket.recv_from(&mut buf) {
                Ok((len, source)) => out.push(UdpDatagram {
                    source: source.to_string(),
                    bytes: buf[..len].to_vec(),
                }),
                Err(_) => break,
            }
        }
        out
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.socket.lock() {
            *guard = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_poll(socket: &StdUdpSocket) -> Vec<UdpDatagram> {
        for _ in 0..200 {
            let got = socket.poll();
            if !got.is_empty() {
                return got;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Vec::new()
    }

    #[test]
    fn loopback_datagrams_exchange_both_ways_and_close_releases() {
        let a = StdUdpSocket::bind().unwrap();
        let b = StdUdpSocket::bind().unwrap();
        assert!(!a.local_addr().is_empty());
        a.send_to(&b.local_addr(), b"ping").unwrap();
        let got = wait_poll(&b);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].bytes, b"ping");
        assert_eq!(got[0].source, a.local_addr());
        b.send_to(&got[0].source, b"pong").unwrap();
        let back = wait_poll(&a);
        assert_eq!(back[0].bytes, b"pong");
        a.close();
        assert!(a.is_closed());
        assert_eq!(a.local_addr(), "");
        assert_eq!(a.send_to(&b.local_addr(), b"x"), Err(UdpSendError::Closed));
        assert!(a.poll().is_empty());
    }

    #[test]
    fn oversized_and_bad_destination_sends_refuse() {
        let a = StdUdpSocket::bind().unwrap();
        assert_eq!(
            a.send_to("127.0.0.1:9", &vec![0u8; MAX_UDP_DATAGRAM + 1]),
            Err(UdpSendError::TooLarge)
        );
        assert_eq!(
            a.send_to("not a destination", b"x"),
            Err(UdpSendError::BadDestination)
        );
    }
}
