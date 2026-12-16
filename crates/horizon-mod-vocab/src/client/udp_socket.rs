//! Client mod UDP datagram sockets (`ClientHost::open_udp_socket`): a voice-chat style
//! transport beside the game connection, whose custom payload route covers handshakes only.
use crate::wire::{Reader, Wire, WireError, Writer};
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
    sockets: Mutex<Vec<UdpSocket>>,
    local: SocketAddr,
    closed: AtomicBool,
}

impl StdUdpSocket {
    /// Bind ephemeral local ports on all interfaces, IPv4 and IPv6 when available.
    pub fn bind() -> Result<Arc<Self>, UdpRefusal> {
        let mut sockets = Vec::new();
        let mut local = None;
        if let Ok(socket) = UdpSocket::bind(("0.0.0.0", 0)) {
            if socket.set_nonblocking(true).is_ok() {
                if let Ok(addr) = socket.local_addr() {
                    local = Some(addr);
                    sockets.push(socket);
                }
            }
        }
        if let Ok(socket) = UdpSocket::bind(("[::]", 0)) {
            if socket.set_nonblocking(true).is_ok() {
                if let Ok(addr) = socket.local_addr() {
                    if local.is_none() {
                        local = Some(addr);
                    }
                    sockets.push(socket);
                }
            }
        }
        let local = local.ok_or(UdpRefusal::BindFailed)?;
        Ok(Arc::new(Self {
            sockets: Mutex::new(sockets),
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
        if self.is_closed() {
            return Err(UdpSendError::Closed);
        }
        if bytes.len() > MAX_UDP_DATAGRAM {
            return Err(UdpSendError::TooLarge);
        }
        let addrs = destination
            .to_socket_addrs()
            .map_err(|_| UdpSendError::BadDestination)?;
        let guard = self.sockets.lock().unwrap();
        if self.is_closed() || guard.is_empty() {
            return Err(UdpSendError::Closed);
        }
        for addr in addrs {
            let Some(socket) = guard.iter().find(|socket| {
                socket
                    .local_addr()
                    .is_ok_and(|local| local.is_ipv4() == addr.is_ipv4())
            }) else {
                continue;
            };
            return socket
                .send_to(bytes, addr)
                .map(|sent| sent as u32)
                .map_err(|_| UdpSendError::Failed);
        }
        Err(UdpSendError::BadDestination)
    }

    fn poll(&self) -> Vec<UdpDatagram> {
        let mut out = Vec::new();
        let guard = self.sockets.lock().unwrap();
        if guard.is_empty() {
            return out;
        }
        let mut buf = [0u8; MAX_UDP_DATAGRAM];
        'sockets: for socket in guard.iter() {
            loop {
                if out.len() >= MAX_UDP_POLL {
                    break 'sockets;
                }
                match socket.recv_from(&mut buf) {
                    Ok((len, source)) => out.push(UdpDatagram {
                        source: source.to_string(),
                        bytes: buf[..len].to_vec(),
                    }),
                    Err(_) => break,
                }
            }
        }
        out
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.sockets.lock() {
            guard.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port_of(addr: &str) -> u16 {
        addr.rsplit(':').next().unwrap().parse().unwrap()
    }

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
        let b_port = port_of(&b.local_addr());
        a.send_to(&format!("127.0.0.1:{b_port}"), b"ping")
            .unwrap();
        let got = wait_poll(&b);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].bytes, b"ping");
        assert_eq!(
            got[0].source,
            format!("127.0.0.1:{}", port_of(&a.local_addr()))
        );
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

    #[test]
    fn closed_socket_refuses_oversized_send_as_closed() {
        let a = StdUdpSocket::bind().unwrap();
        a.close();
        assert_eq!(
            a.send_to("127.0.0.1:9", &vec![0u8; MAX_UDP_DATAGRAM + 1]),
            Err(UdpSendError::Closed)
        );
    }

    #[test]
    fn ipv6_loopback_exchange_when_available() {
        let Ok(receiver) = UdpSocket::bind(("[::1]", 0)) else {
            return;
        };
        receiver.set_nonblocking(true).unwrap();
        let a = StdUdpSocket::bind().unwrap();
        let dest = receiver.local_addr().unwrap().to_string();
        if a.send_to(&dest, b"six").is_err() {
            return;
        }
        let mut buf = [0u8; MAX_UDP_DATAGRAM];
        let mut source = None;
        for _ in 0..200 {
            if let Ok((len, from)) = receiver.recv_from(&mut buf) {
                assert_eq!(&buf[..len], b"six");
                source = Some(from);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let source = source.expect("IPv6 datagram not received");
        receiver.send_to(b"reply", source).unwrap();
        let got = wait_poll(&a);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].bytes, b"reply");
    }
}
