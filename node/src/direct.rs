//! Direct paths for terminals (docs/dev/terminals.md, "Direct paths"; James, thread 6216 [6650]): a
//! terminal's frames skip core when the app can reach the node itself. Core still opens and closes every
//! terminal; only the frames move. This is the listener and the attach; what flows once a path is attached,
//! and how the node moves between paths, is terminals.rs's. Video panes' frames take the same paths, and so
//! does a call pane's sound (docs/dev/video.md, video.rs; docs/dev/call.md, call.rs).
//!
//! - **The listener:** a WebSocket at `/term` (a terminal's), `/video` (a video pane's) and `/call` (a call
//!   pane's) on every interface (IPv4 and IPv6), on agent.toml's `[terminals] direct_port` (7744; 0 switches
//!   it off). It's up only while a terminal, a video pane or a call pane is open here. No TLS: the frames are
//!   sealed already, and the attach proves both ends hold the terminal's (or pane's) key.
//! - **Attaching:** the node says `hello` with a 16-byte challenge; the app answers `term_attach` (or
//!   `video_attach`, `call_attach`) with its own challenge and its proof, HMAC-SHA256 under the attach key of
//!   `"app" ‖ node's challenge ‖ id`; the node answers `term_attached` (`video_attached`, `call_attached`) with
//!   `"node" ‖ app's challenge ‖ id`. The attach key is HKDF-SHA256 of the terminal's key (no salt, info
//!   `pointman-term-attach-v1`; a video pane's `pointman-video-attach-v1`, a call pane's
//!   `pointman-call-attach-v1`), never the key frames are sealed with.
//! - **Closed without a word:** a wrong proof, a terminal that isn't open here, anything that isn't the
//!   attach, or no attach within 5 s. A request with an `Origin` header (a browser's) is refused. 64
//!   connections in all.
//! - **Where it can be reached:** up to 8 of the machine's own addresses (private IPv4, then IPv6
//!   unique-local, then global), with the port, in the terminal's `opened`. Never loopback: the app tries
//!   127.0.0.1 first anyway.

use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
#[cfg(unix)]
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand_core::{OsRng, RngCore};
use serde_json::{json, Value};
use sha2::Sha256;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Bytes, Message};
use tokio_tungstenite::WebSocketStream;
use tracing::{debug, warn};

/// agent.toml's `[terminals] direct_port` when it doesn't say.
pub const DEFAULT_PORT: u16 = 7744;
/// A connection that hasn't attached by then is closed.
pub const ATTACH_WITHIN: Duration = Duration::from_secs(5);
/// Connections attached to one terminal at once.
pub const PER_TERMINAL: usize = 8;
/// Connections to the listener at once, attached or not.
pub const IN_ALL: usize = 64;
/// Addresses listed in `opened`.
pub const MAX_ADDRS: usize = 8;
/// The most one message on a path may be: an app's largest frame sealed, in base64 and JSON, with room.
pub const MAX_MESSAGE: usize = 128 * 1024;
/// A call pane's binary frame at most: a share frame's (directions 6 and 7, docs/dev/call-video.md), nonce and tag
/// included. Text stays at [`MAX_MESSAGE`].
pub const MAX_CALL_FRAME: usize = 256 * 1024;

pub type Ws = WebSocketStream<TcpStream>;

/// What a path is for: a terminal's frames, a video pane's, or a call pane's sound. The listener tells them by
/// the WebSocket's path (`/term`, `/video`, `/call`), iroh by the connection's ALPN; each has its own attach
/// messages and attach key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proto {
    Term,
    Video,
    Call,
}

impl Proto {
    /// What its messages start with: `term` (`term_attach`, `term_attached`), `video` or `call`.
    pub fn name(self) -> &'static str {
        match self {
            Proto::Term => "term",
            Proto::Video => "video",
            Proto::Call => "call",
        }
    }

    fn info(self) -> &'static [u8] {
        match self {
            Proto::Term => b"pointman-term-attach-v1",
            Proto::Video => b"pointman-video-attach-v1",
            Proto::Call => b"pointman-call-attach-v1",
        }
    }

    fn valid_id(self, id: &str) -> bool {
        match self {
            Proto::Term => crate::terminals::valid_terminal_id(id),
            Proto::Video | Proto::Call => crate::extensions::panes::valid_pane_id(id),
        }
    }
}

// ------------------------------------------------------------------------------- the attach's proofs

/// A terminal's attach key: HKDF-SHA256 of its key, no salt, info `pointman-term-attach-v1`.
pub fn attach_key(key: &[u8; 32]) -> [u8; 32] {
    attach_key_for(Proto::Term, key)
}

/// The attach key of a terminal's, a video pane's or a call pane's key: HKDF-SHA256, no salt, info
/// `pointman-term-attach-v1`, `pointman-video-attach-v1` or `pointman-call-attach-v1`.
pub fn attach_key_for(proto: Proto, key: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    Hkdf::<Sha256>::new(None, key).expand(proto.info(), &mut out).expect("32 bytes is HKDF-SHA256's to give");
    out
}

fn mac(attach: &[u8; 32], side: &str, challenge: &[u8], id: &str) -> Hmac<Sha256> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(attach).expect("HMAC takes any key");
    m.update(side.as_bytes());
    m.update(challenge);
    m.update(id.as_bytes());
    m
}

/// HMAC-SHA256 under the attach key of `side ‖ challenge ‖ id` (`side` is `app` or `node`).
pub fn proof(attach: &[u8; 32], side: &str, challenge: &[u8], id: &str) -> [u8; 32] {
    mac(attach, side, challenge, id).finalize().into_bytes().into()
}

/// Whether `given` is that proof (compared in constant time).
pub fn proof_checks(attach: &[u8; 32], side: &str, challenge: &[u8], id: &str, given: &[u8]) -> bool {
    mac(attach, side, challenge, id).verify_slice(given).is_ok()
}

/// 16 fresh random bytes.
pub fn challenge() -> [u8; 16] {
    let mut c = [0u8; 16];
    OsRng.fill_bytes(&mut c);
    c
}

// ------------------------------------------------------------------------------- where it's reached

/// Whether an app on the same network could reach this machine at `ip`, and where it's listed: private
/// IPv4 first, then IPv6 unique-local (fc00::/7), then global (2000::/3). None for loopback, link-local
/// and the rest.
pub fn rank(ip: &IpAddr) -> Option<u8> {
    match ip {
        IpAddr::V4(v4) if v4.is_private() => Some(0),
        IpAddr::V6(v6) if v6.segments()[0] & 0xfe00 == 0xfc00 => Some(1),
        IpAddr::V6(v6) if v6.segments()[0] & 0xe000 == 0x2000 => Some(2),
        _ => None,
    }
}

/// Up to [`MAX_ADDRS`] of `ips` an app could reach, in [`rank`]'s order, each once.
pub fn listed(ips: impl IntoIterator<Item = IpAddr>) -> Vec<String> {
    let mut found: Vec<(u8, IpAddr)> = Vec::new();
    for ip in ips {
        if let Some(r) = rank(&ip) {
            if !found.iter().any(|(_, a)| *a == ip) {
                found.push((r, ip));
            }
        }
    }
    found.sort_by_key(|(r, _)| *r);
    found.into_iter().take(MAX_ADDRS).map(|(_, ip)| ip.to_string()).collect()
}

/// This machine's own addresses on interfaces that are up, as [`listed`] gives them.
#[cfg(unix)]
pub fn addresses() -> Vec<String> {
    let mut ips = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs makes a list, freed below once read
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        warn!("direct paths: the machine's addresses: {}", std::io::Error::last_os_error());
        return Vec::new();
    }
    let mut at = list;
    while !at.is_null() {
        // SAFETY: a node of getifaddrs's list, not freed yet
        let ifa = unsafe { &*at };
        at = ifa.ifa_next;
        let flags = ifa.ifa_flags as libc::c_int;
        if flags & libc::IFF_UP == 0 || flags & libc::IFF_LOOPBACK != 0 || ifa.ifa_addr.is_null() {
            continue;
        }
        // SAFETY: ifa_addr is a sockaddr of the family it says
        let ip = unsafe {
            match i32::from((*ifa.ifa_addr).sa_family) {
                libc::AF_INET => {
                    let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)))
                }
                libc::AF_INET6 => {
                    let sin6 = &*(ifa.ifa_addr as *const libc::sockaddr_in6);
                    IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr))
                }
                _ => continue,
            }
        };
        ips.push(ip);
    }
    // SAFETY: the list getifaddrs made, freed once
    unsafe { libc::freeifaddrs(list) };
    listed(ips)
}

/// Windows: the machine's addresses aren't read yet (MB-358), so none, as when they can't be.
#[cfg(windows)]
pub fn addresses() -> Vec<String> {
    Vec::new()
}

// ------------------------------------------------------------------------------- the listener

/// An IPv6 socket that takes IPv6 only (IPV6_V6ONLY), so the IPv4 one on the same port is its own.
#[cfg(unix)]
fn ipv6_only(s: &TcpSocket) -> std::io::Result<()> {
    let on: libc::c_int = 1;
    // SAFETY: IPV6_V6ONLY takes an int, on the socket just made
    let r = unsafe {
        libc::setsockopt(
            s.as_raw_fd(),
            libc::IPPROTO_IPV6,
            libc::IPV6_V6ONLY,
            (&on as *const libc::c_int).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if r != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Windows: its IPv6 sockets take IPv6 only already.
#[cfg(windows)]
fn ipv6_only(_s: &TcpSocket) -> std::io::Result<()> {
    Ok(())
}

/// The listener's sockets and the port they're on: every interface at `port`, IPv4 and IPv6 (each its own
/// socket, so neither takes the other's), or only `only` (tests: `pointman run --direct-listen`). An IPv6
/// socket that can't be had (a machine without IPv6) is left out.
pub fn bind(port: u16, only: Option<SocketAddr>) -> std::io::Result<(Vec<TcpListener>, u16)> {
    let listen = |addr: SocketAddr, v6_only: bool| -> std::io::Result<TcpListener> {
        let s = if addr.is_ipv4() { TcpSocket::new_v4()? } else { TcpSocket::new_v6()? };
        s.set_reuseaddr(true)?;
        if v6_only {
            ipv6_only(&s)?;
        }
        s.bind(addr)?;
        s.listen(128)
    };
    if let Some(addr) = only {
        let l = listen(addr, false)?;
        let port = l.local_addr()?.port();
        return Ok((vec![l], port));
    }
    let v4 = listen(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)), false)?;
    let port = v4.local_addr()?.port();
    let mut out = vec![v4];
    match listen(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)), true) {
        Ok(v6) => out.push(v6),
        Err(e) => warn!("direct paths: no IPv6 listener on port {port}: {e}"),
    }
    Ok((out, port))
}

/// The listener's sockets on this machine's loopback only (`127.0.0.1` and `::1`), for the local API while no pane
/// needs the wider one (MB-730). An IPv6 loopback that can't be had is left out.
pub fn bind_loopback(port: u16) -> std::io::Result<(Vec<TcpListener>, u16)> {
    let listen = |addr: SocketAddr| -> std::io::Result<TcpListener> {
        let s = if addr.is_ipv4() { TcpSocket::new_v4()? } else { TcpSocket::new_v6()? };
        s.set_reuseaddr(true)?;
        s.bind(addr)?;
        s.listen(128)
    };
    let v4 = listen(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))?;
    let port = v4.local_addr()?.port();
    let mut out = vec![v4];
    match listen(SocketAddr::from((Ipv6Addr::LOCALHOST, port))) {
        Ok(v6) => out.push(v6),
        Err(e) => debug!("local API: no IPv6 loopback listener on port {port}: {e}"),
    }
    Ok((out, port))
}

/// One connection to the listener, counted while it lasts.
pub struct Conn(Arc<AtomicUsize>);

impl Conn {
    /// One more, unless [`IN_ALL`] are open.
    pub fn take(live: &Arc<AtomicUsize>) -> Option<Conn> {
        Conn::take_up_to(live, IN_ALL)
    }

    /// One more, unless `most` are open.
    pub fn take_up_to(live: &Arc<AtomicUsize>, most: usize) -> Option<Conn> {
        live.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < most).then_some(n + 1))
            .ok()
            .map(|_| Conn(live.clone()))
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The listener while it's up: each connection goes to `on`, past [`IN_ALL`] none does. Stops when dropped
/// (connections already made carry on).
pub struct Listener {
    pub port: u16,
    accepting: Vec<tokio::task::JoinHandle<()>>,
}

impl Listener {
    pub fn start(
        sockets: Vec<TcpListener>,
        port: u16,
        live: Arc<AtomicUsize>,
        on: Arc<dyn Fn(TcpStream, Conn) + Send + Sync>,
    ) -> Listener {
        let accepting = sockets
            .into_iter()
            .map(|l| {
                let (live, on) = (live.clone(), on.clone());
                tokio::spawn(async move {
                    loop {
                        match l.accept().await {
                            Ok((tcp, peer)) => match Conn::take(&live) {
                                Some(c) => on(tcp, c),
                                None => debug!("direct paths: {peer} turned away, {IN_ALL} connections open"),
                            },
                            Err(e) => {
                                // out of descriptors, say: a moment, then on
                                warn!("direct paths: accepting: {e}");
                                tokio::time::sleep(Duration::from_millis(200)).await;
                            }
                        }
                    }
                })
            })
            .collect();
        Listener { port, accepting }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        for t in &self.accepting {
            t.abort();
        }
    }
}

// ------------------------------------------------------------------------------- what carries a path

/// What a path hears: a message, or a sign the far side is there (a WebSocket ping or pong). Only a call pane's
/// app sends binary ones (a sealed frame, or an empty one for a ping); the others' paths end on one.
#[derive(Debug, PartialEq)]
pub enum Heard {
    Text(String),
    Binary(Bytes),
    Alive,
}

/// The newest of something, and nothing older: a newer one put in replaces one not taken yet. A video
/// pane's frames wait in one from its extension, and each path's in one of its own, so a slow path or viewer
/// never queues frames (docs/dev/video.md, "Lossy, newest wins").
pub struct Latest<T> {
    slot: Mutex<Option<T>>,
    ready: Notify,
}

impl<T> Default for Latest<T> {
    fn default() -> Self {
        Latest { slot: Mutex::new(None), ready: Notify::new() }
    }
}

impl<T> Latest<T> {
    /// In, in place of one not taken yet: true when it replaced one.
    pub fn put(&self, v: T) -> bool {
        let replaced = self.slot.lock().unwrap().replace(v).is_some();
        self.ready.notify_one();
        replaced
    }

    /// In, only when nothing waits already (whatever waits says as much).
    pub fn put_if_empty(&self, v: T) {
        let mut slot = self.slot.lock().unwrap();
        if slot.is_none() {
            *slot = Some(v);
            self.ready.notify_one();
        }
    }

    pub fn take(&self) -> Option<T> {
        self.slot.lock().unwrap().take()
    }

    /// Until something's put in (at once when it was put in since the last wait).
    pub async fn wait(&self) {
        self.ready.notified().await
    }
}

/// The newest of each of several things, by key, and nothing older: a newer one for a key replaces the one waiting,
/// in its place in line, and they go oldest first. A call pane's share frames wait in one on each path, one a share,
/// so a slow path never queues them (docs/dev/call-video.md, "Newest wins").
pub struct Newest<K, T> {
    q: Mutex<VecDeque<(K, T)>>,
    ready: Notify,
}

impl<K, T> Default for Newest<K, T> {
    fn default() -> Self {
        Newest { q: Mutex::new(VecDeque::new()), ready: Notify::new() }
    }
}

impl<K: PartialEq, T> Newest<K, T> {
    /// In, in place of the one waiting for its key: true when it replaced one.
    pub fn put(&self, k: K, v: T) -> bool {
        let mut q = self.q.lock().unwrap();
        let replaced = match q.iter_mut().find(|(at, _)| *at == k) {
            Some(slot) => {
                slot.1 = v;
                true
            }
            None => {
                q.push_back((k, v));
                false
            }
        };
        self.ready.notify_one();
        replaced
    }

    pub fn pop(&self) -> Option<T> {
        self.q.lock().unwrap().pop_front().map(|(_, v)| v)
    }

    /// The one waiting for this key goes.
    pub fn remove(&self, k: &K) {
        self.q.lock().unwrap().retain(|(at, _)| at != k);
    }

    /// Until something's put in (at once when something was since the last wait).
    pub async fn wait(&self) {
        self.ready.notified().await
    }
}

/// Things in order, none replaced, each with the time it's from (ms): a video pane's sound, where a gap is
/// heard (docs/dev/video.md, "Sound"). Past a span of time, or a count, the oldest go.
pub struct Ordered<T> {
    q: Mutex<VecDeque<(u64, T)>>,
    ready: Notify,
}

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Ordered { q: Mutex::new(VecDeque::new()), ready: Notify::new() }
    }
}

impl<T> Ordered<T> {
    /// In at the back; then while what waits spans more than `keep_ms` (by its times) or is more than `most`,
    /// the oldest go. How many went.
    pub fn push(&self, at_ms: u64, v: T, keep_ms: u64, most: usize) -> usize {
        let mut q = self.q.lock().unwrap();
        q.push_back((at_ms, v));
        let mut gone = 0;
        while q.len() > most || q.front().is_some_and(|(t, _)| at_ms.saturating_sub(*t) > keep_ms) {
            q.pop_front();
            gone += 1;
        }
        self.ready.notify_one();
        gone
    }

    pub fn pop(&self) -> Option<T> {
        self.q.lock().unwrap().pop_front().map(|(_, v)| v)
    }

    pub fn clear(&self) {
        self.q.lock().unwrap().clear();
    }

    /// Until something's pushed (at once when something was since the last wait).
    pub async fn wait(&self) {
        self.ready.notified().await
    }
}

/// A path's two ways, whatever carries them (a WebSocket's text messages, or an iroh stream's lines):
/// what it hears comes on `rx` (closed once it's gone), and what's sent on `tx` is written in order.
/// Binary messages (a video pane's, a call pane's) are one binary WebSocket message each, or on a stream a
/// 4-byte big-endian length and then the bytes: a call's events from `events`, in order, its sound from
/// `sound`, in order, a video's pictures from `frames`, newest wins, and a call's share frames from `shares`, the
/// newest of each share. Text goes first, then events, then sound, then the newest picture (or a call's ping),
/// then share frames. `sent` counts the binary bytes once written. Dropping it ends both ways.
pub struct Wire {
    pub rx: mpsc::Receiver<Heard>,
    pub tx: mpsc::UnboundedSender<Arc<str>>,
    pub frames: Arc<Latest<Bytes>>,
    pub events: Arc<Ordered<Bytes>>,
    pub sound: Arc<Ordered<Bytes>>,
    pub shares: Arc<Newest<u16, Bytes>>,
    pub sent: Arc<AtomicU64>,
    /// Whether the far side pings (an app does on a WebSocket, every 5 s): only then is a silence it's gone.
    /// An iroh connection finds that out itself.
    pub pings: bool,
    /// Told once the path attaches (an iroh connection with no attached stream is closed after 5 s).
    pub on_attach: Option<Box<dyn FnOnce() + Send>>,
    tasks: [tokio::task::JoinHandle<()>; 2],
}

impl Drop for Wire {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// What a path writes next.
enum Out {
    Text(Arc<str>),
    Binary(Bytes),
}

/// What a path writes, binary: a call's events, sound, a video's newest picture, and a call's share frames.
#[derive(Clone, Default)]
struct Binary {
    events: Arc<Ordered<Bytes>>,
    sound: Arc<Ordered<Bytes>>,
    frames: Arc<Latest<Bytes>>,
    shares: Arc<Newest<u16, Bytes>>,
}

/// The next thing to write on a path: text first (the attach's, which goes before anything else), then events
/// and sound, each in order, then the newest picture, then share frames: video never holds up sound or events.
/// None once nothing more can be sent.
async fn next_out(out: &mut mpsc::UnboundedReceiver<Arc<str>>, b: &Binary) -> Option<Out> {
    let Binary { events, sound, frames, shares } = b;
    loop {
        if let Ok(t) = out.try_recv() {
            return Some(Out::Text(t));
        }
        if let Some(b) = events.pop() {
            return Some(Out::Binary(b));
        }
        if let Some(b) = sound.pop() {
            return Some(Out::Binary(b));
        }
        if let Some(b) = frames.take() {
            return Some(Out::Binary(b));
        }
        if let Some(b) = shares.pop() {
            return Some(Out::Binary(b));
        }
        tokio::select! {
            biased;
            t = out.recv() => return t.map(Out::Text),
            _ = events.wait() => {}
            _ = sound.wait() => {}
            _ = frames.wait() => {}
            _ = shares.wait() => {}
        }
    }
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(MAX_CALL_FRAME)).max_frame_size(Some(MAX_CALL_FRAME))
}

/// What a connection to the listener is for: a pane's frames (terminal, video, call), or the local API (`/local`,
/// MB-730; docs/dev/node-local.md), which only a connection from this machine reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Pane(Proto),
    Local,
}

/// Whether a peer address is this machine's own loopback. A dual-stack socket shows this Mac's IPv4 connection as
/// `::ffff:127.0.0.1`, which is loopback too; a v4-mapped LAN address is not.
pub fn is_this_machine(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback()
}

/// What a WebSocket path is for; `/local` only from this machine's own addresses.
pub fn route(path: &str, loopback: bool) -> Option<Route> {
    match path {
        "/term" => Some(Route::Pane(Proto::Term)),
        "/video" => Some(Route::Pane(Proto::Video)),
        "/call" => Some(Route::Pane(Proto::Call)),
        "/local" if loopback => Some(Route::Local),
        _ => None,
    }
}

/// The WebSocket at `/term`, `/video`, `/call` or (from this machine) `/local` on a new connection, and which. None for any other path, or a
/// request with an `Origin` header: only a browser sends one, so no web page reaches it (a page at
/// 127.0.0.1:7744 could try).
pub async fn accept_ws(tcp: TcpStream) -> Option<(Ws, Route)> {
    let _ = tcp.set_nodelay(true);
    // `/local` is for this machine's own apps only (MB-730): never from another address
    let loopback = tcp.peer_addr().map(|a| is_this_machine(a.ip())).unwrap_or(false);
    let asked = Mutex::new(None);
    // the callback's error is tungstenite's response, by value
    #[allow(clippy::result_large_err)]
    let only_ours = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        let proto = route(req.uri().path(), loopback);
        let refused = match proto {
            _ if req.headers().contains_key("origin") => StatusCode::FORBIDDEN,
            None => StatusCode::NOT_FOUND,
            Some(p) => {
                *asked.lock().unwrap() = Some(p);
                return Ok(resp);
            }
        };
        let mut no = ErrorResponse::new(None);
        *no.status_mut() = refused;
        Err(no)
    };
    let ws = tokio_tungstenite::accept_hdr_async_with_config(tcp, only_ours, Some(ws_config())).await.ok()?;
    let proto = asked.lock().unwrap().take()?;
    Some((ws, proto))
}

/// A WebSocket's messages as a path's (a close ends it).
pub fn ws_wire(ws: Ws) -> Wire {
    let (mut sink, mut source) = ws.split();
    let (heard, rx) = mpsc::channel(16);
    let (tx, mut out) = mpsc::unbounded_channel::<Arc<str>>();
    let (binary, sent) = (Binary::default(), Arc::<AtomicU64>::default());
    let reading = tokio::spawn(async move {
        // a ping's pong goes as the next read starts (tungstenite's)
        while let Some(Ok(m)) = source.next().await {
            let h = match m {
                // binary up to a call's share frame (only a call's app sends binary), text up to MAX_MESSAGE
                Message::Text(t) if t.len() > MAX_MESSAGE => break,
                Message::Text(t) => Heard::Text(t.as_str().to_string()),
                Message::Binary(b) => Heard::Binary(b),
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => Heard::Alive,
                Message::Close(_) => break,
            };
            if heard.send(h).await.is_err() {
                break;
            }
        }
    });
    let (next, counted) = (binary.clone(), Arc::clone(&sent));
    let writing = tokio::spawn(async move {
        while let Some(o) = next_out(&mut out, &next).await {
            let (m, len) = match o {
                Out::Text(t) => (Message::text(t.to_string()), None),
                Out::Binary(b) => {
                    let n = b.len();
                    (Message::Binary(b), Some(n))
                }
            };
            if sink.send(m).await.is_err() {
                break;
            }
            if let Some(n) = len {
                counted.fetch_add(n as u64, Ordering::Relaxed);
            }
        }
    });
    let Binary { events, sound, frames, shares } = binary;
    Wire { rx, tx, frames, events, sound, shares, sent, pings: true, on_attach: None, tasks: [reading, writing] }
}

/// A byte stream's lines as a path's, each one message (an iroh stream's): a line over [`MAX_MESSAGE`], or
/// one that isn't UTF-8, ends it.
pub fn lines_wire<R, W>(read: R, write: W) -> Wire
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    stream_wire(read, write, false)
}

/// A call pane's stream as a path's (docs/dev/call.md, "On the direct paths"): lines until its attach (empty
/// ones skipped: the app opens its stream with one), then frames both ways, each a 4-byte big-endian length and
/// that many bytes; an empty one is a ping. A line over [`MAX_MESSAGE`], or a frame over [`MAX_CALL_FRAME`], ends it.
pub fn call_wire<R, W>(read: R, write: W) -> Wire
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    stream_wire(read, write, true)
}

fn stream_wire<R, W>(read: R, mut write: W, binary_after_attach: bool) -> Wire
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (heard, rx) = mpsc::channel(16);
    let (tx, mut out) = mpsc::unbounded_channel::<Arc<str>>();
    let (binary, sent) = (Binary::default(), Arc::<AtomicU64>::default());
    let reading = tokio::spawn(async move {
        let mut read = BufReader::new(read);
        let mut line = Vec::new();
        loop {
            line.clear();
            match (&mut read).take(MAX_MESSAGE as u64 + 1).read_until(b'\n', &mut line).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            if line.last() == Some(&b'\n') {
                line.pop();
            } else if line.len() > MAX_MESSAGE {
                return;
            }
            let Ok(text) = String::from_utf8(std::mem::take(&mut line)) else { return };
            // the attach is the last line a call's app writes: frames follow it
            let attach = binary_after_attach && !text.trim().is_empty();
            if heard.send(Heard::Text(text)).await.is_err() {
                return;
            }
            if attach {
                break;
            }
        }
        loop {
            let mut len = [0u8; 4];
            if read.read_exact(&mut len).await.is_err() {
                return;
            }
            let len = u32::from_be_bytes(len) as usize;
            if len > MAX_CALL_FRAME {
                return;
            }
            let mut b = vec![0u8; len];
            if read.read_exact(&mut b).await.is_err() || heard.send(Heard::Binary(b.into())).await.is_err() {
                return;
            }
        }
    });
    let (next, counted) = (binary.clone(), Arc::clone(&sent));
    let writing = tokio::spawn(async move {
        while let Some(o) = next_out(&mut out, &next).await {
            match o {
                Out::Text(t) => {
                    let mut b = Vec::with_capacity(t.len() + 1);
                    b.extend_from_slice(t.as_bytes());
                    b.push(b'\n');
                    if write.write_all(&b).await.is_err() {
                        break;
                    }
                }
                Out::Binary(b) => {
                    let len = u32::try_from(b.len()).expect("a frame is under 4 GiB").to_be_bytes();
                    if write.write_all(&len).await.is_err() || write.write_all(&b).await.is_err() {
                        break;
                    }
                    counted.fetch_add(b.len() as u64, Ordering::Relaxed);
                }
            }
        }
        let _ = write.shutdown().await;
    });
    let Binary { events, sound, frames, shares } = binary;
    Wire { rx, tx, frames, events, sound, shares, sent, pings: false, on_attach: None, tasks: [reading, writing] }
}

// ------------------------------------------------------------------------------- one attach

/// The attach on a new path, as the doc says: `hello`, the app's `term_attach` (`video_attach`, `call_attach`
/// for a pane's path; empty lines before it are skipped: on iroh the app opens its stream with one), its proof
/// checked under the attach key `find` gives for its terminal or pane (None: not open here). Gives what `find`
/// found and the `term_attached` (`video_attached`, `call_attached`) to send; None for anything else, and the
/// path is closed without a word when it's dropped. The caller limits it to [`ATTACH_WITHIN`].
pub async fn attach<T>(
    wire: &mut Wire,
    proto: Proto,
    find: impl FnOnce(&str) -> Option<(T, [u8; 32])>,
) -> Option<(T, String)> {
    attach_or_why(wire, proto, find).await.ok()
}

/// [`attach`], saying why a path didn't attach: what the app sent, or didn't (a call's paths log it, VOICE-22).
pub async fn attach_or_why<T>(
    wire: &mut Wire,
    proto: Proto,
    find: impl FnOnce(&str) -> Option<(T, [u8; 32])>,
) -> Result<(T, String), String> {
    let ours = challenge();
    let hello = json!({"t": "hello", "v": 1, "challenge": B64.encode(ours)}).to_string();
    wire.tx.send(hello.into()).map_err(|_| "it went before the hello".to_string())?;
    let text = loop {
        match wire.rx.recv().await.ok_or("it closed before its attach line")? {
            Heard::Text(t) if t.trim().is_empty() => continue,
            Heard::Text(t) => break t,
            Heard::Alive => continue,
            Heard::Binary(_) => return Err("it sent a binary frame before attaching".into()),
        }
    };
    let v: Value = serde_json::from_str(&text).map_err(|_| "its attach line isn't JSON".to_string())?;
    let want = format!("{}_attach", proto.name());
    if v["t"].as_str() != Some(&want) {
        return Err(format!("its first line is {:?}, not {want}", v["t"].as_str().unwrap_or("")));
    }
    let id = v["id"].as_str().filter(|i| proto.valid_id(i)).ok_or("its attach names no pane id")?;
    let bytes = |k: &str, n: usize| v[k].as_str().and_then(|s| B64.decode(s).ok()).filter(|b| b.len() == n);
    let (theirs, given) = match (bytes("challenge", 16), bytes("proof", 32)) {
        (Some(c), Some(p)) => (c, p),
        _ => return Err(format!("{id}: its attach has no 16-byte challenge or 32-byte proof")),
    };
    let (found, attach) = find(id).ok_or_else(|| format!("{id} isn't open here"))?;
    if !proof_checks(&attach, "app", &ours, id, &given) {
        return Err(format!("{id}: its proof doesn't check (another key, or another pane's)"));
    }
    let reply = json!({"t": format!("{}_attached", proto.name()), "id": id,
                       "proof": B64.encode(proof(&attach, "node", &theirs, id))});
    Ok((found, reply.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// A call's path writes its events, then its sound, then a ping, then the newest frame of each share; and it
    /// takes a frame up to a share frame's most (docs/dev/call-video.md), and ends on one over.
    #[tokio::test]
    async fn a_call_path_writes_events_sound_a_ping_then_each_shares_newest_and_reads_256_kib() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (node, mut app) = tokio::io::duplex(4 << 20);
        let (r, w) = tokio::io::split(node);
        let mut wire = call_wire(r, w);
        // queued before the writer runs, in the reverse of the order they go
        assert!(!wire.shares.put(1, Bytes::from_static(b"share 1, older")));
        wire.shares.put(2, Bytes::from_static(b"share 2"));
        assert!(wire.shares.put(1, Bytes::from_static(b"share 1, newest")), "newest wins, in its place");
        wire.frames.put_if_empty(Bytes::new());
        wire.sound.push(0, Bytes::from_static(b"sound"), u64::MAX, 8);
        wire.events.push(0, Bytes::from_static(b"event"), u64::MAX, 8);
        let mut got = vec![];
        for _ in 0..5 {
            let mut len = [0u8; 4];
            app.read_exact(&mut len).await.unwrap();
            let mut b = vec![0u8; u32::from_be_bytes(len) as usize];
            app.read_exact(&mut b).await.unwrap();
            got.push(String::from_utf8(b).unwrap());
        }
        assert_eq!(got, ["event", "sound", "", "share 1, newest", "share 2"]);
        app.write_all(b"{\"t\":\"call_attach\"}\n").await.unwrap();
        assert!(matches!(wire.rx.recv().await, Some(Heard::Text(_))));
        for n in [MAX_CALL_FRAME, MAX_CALL_FRAME + 1] {
            app.write_all(&(n as u32).to_be_bytes()).await.unwrap();
            app.write_all(&vec![7u8; n]).await.unwrap();
        }
        assert!(matches!(wire.rx.recv().await, Some(Heard::Binary(b)) if b.len() == MAX_CALL_FRAME));
        assert!(wire.rx.recv().await.is_none(), "one over ends it");
    }

    #[test]
    fn a_v4_mapped_loopback_peer_is_this_machine_and_a_mapped_lan_address_is_not() {
        for yes in ["127.0.0.1", "::1", "::ffff:127.0.0.1", "127.5.5.5"] {
            assert!(is_this_machine(yes.parse().unwrap()), "{yes}");
        }
        for no in ["192.168.1.20", "::ffff:192.168.1.20", "::ffff:8.8.8.8", "fd7a::1", "2001:db8::5"] {
            assert!(!is_this_machine(no.parse().unwrap()), "{no}");
        }
    }

    #[test]
    fn attach_keys_and_proofs() {
        // known answers (from Python's hmac, HKDF written out over it), for the apps to check theirs against
        let a = attach_key(&[9; 32]);
        assert_eq!(hex(&a), "25aa4647cc41689ab2b7d011c642817fbe3ef2df6bde054ed51089c4e1cbabae");
        let p = proof(&a, "app", &[1; 16], "term_7");
        assert_eq!(hex(&p), "06f01e18d029e6fd15d4ae39631ce901c00f2b3693161a13beef71d35db84c2f");
        assert!(proof_checks(&a, "app", &[1; 16], "term_7", &p));
        assert!(!proof_checks(&a, "node", &[1; 16], "term_7", &p), "the other side's");
        assert!(!proof_checks(&a, "app", &[2; 16], "term_7", &p), "another challenge");
        assert!(!proof_checks(&a, "app", &[1; 16], "term_8", &p), "another terminal");
        assert!(!proof_checks(&attach_key(&[8; 32]), "app", &[1; 16], "term_7", &p), "another key");
        assert!(!proof_checks(&a, "app", &[1; 16], "term_7", &p[..31]), "cut short");
        assert_ne!(a, [9; 32], "never the frames' key");
        assert_ne!(challenge(), challenge());
    }

    #[test]
    fn the_apps_vectors_agree() {
        // ttyapp's, from CryptoKit (thread 6653 [6722]): key 0…31, node challenge 16…31, app challenge 32…47
        let key: [u8; 32] = std::array::from_fn(|i| i as u8);
        let (node, app): (Vec<u8>, Vec<u8>) = ((16..32).collect(), (32..48).collect());
        let a = attach_key(&key);
        assert_eq!(hex(&a), "1f6ab9acca5a6b5324d249810f9c8deb64c7e608eab42c40729f9ee8f105b829");
        assert_eq!(B64.encode(proof(&a, "app", &node, "term_7")), "Zi0RXUpb8jYL01vGcdLAuzvwmCdHH0XT8JrasYH8nSQ=");
        assert_eq!(B64.encode(proof(&a, "node", &app, "term_7")), "EswOh7/9FeNjkzlFLRgAph/BvS9ztUbSsPXrRDbVmzg=");
    }

    #[test]
    fn addresses_an_app_could_reach() {
        let ips: Vec<IpAddr> = [
            "127.0.0.1",
            "2001:db8::5",
            "169.254.3.4",
            "192.168.1.20",
            "fe80::1",
            "::1",
            "fd7a:115c::1",
            "8.8.8.8",
            "10.0.0.2",
            "172.16.5.5",
            "172.32.0.1",
            "192.168.1.20",
            "100.64.0.1",
        ]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect();
        assert_eq!(listed(ips), ["192.168.1.20", "10.0.0.2", "172.16.5.5", "fd7a:115c::1", "2001:db8::5"]);
        let many = (1..=20u8).map(|n| IpAddr::V4(Ipv4Addr::new(10, 0, 0, n)));
        assert_eq!(listed(many).len(), MAX_ADDRS);
        // this machine's: none loopback, none link-local
        for a in addresses() {
            let ip: IpAddr = a.parse().unwrap();
            assert!(rank(&ip).is_some() && !ip.is_loopback(), "{a}");
        }
    }

    #[test]
    fn connections_are_counted_to_a_limit() {
        let live = Arc::new(AtomicUsize::new(0));
        let held: Vec<Conn> = (0..IN_ALL).map(|_| Conn::take(&live).unwrap()).collect();
        assert!(Conn::take(&live).is_none());
        drop(held);
        assert_eq!(live.load(Ordering::SeqCst), 0);
        assert!(Conn::take(&live).is_some());
    }
}
