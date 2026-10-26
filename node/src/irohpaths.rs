//! Terminals' frames over iroh (docs/dev/terminals.md, "Direct paths", 3): an app that can't reach the node
//! itself (a MacBook away from home, a phone on mobile data) dials the node's iroh endpoint by its ID, and
//! gets a QUIC connection that's direct when the two networks allow and goes through a relay when they don't:
//! ours, from core's list (relays.rs, docs/dev/relays.md), never n0's. The relay sees only sealed bytes, and the
//! attach is the listener's (direct.rs).
//!
//! - **The endpoint** comes up with the node when node-allow.toml lets it take terminals (else with the
//!   first one: it can take a few seconds to find its relay), and stays up while the node runs. Its key is
//!   `~/.config/pointman/iroh.key` (`$XDG_CONFIG_HOME/pointman`), made at first start, owner-only: its ID is
//!   what `opened.direct.iroh` says, with the relay it uses as `relay`. A relay found after it came up, or
//!   another one later, is said again (ttyapp, 7347 [7581]).
//! - **ALPN `pointman/term/1`,** one bidirectional stream per terminal. The app opens it and writes an empty
//!   line first (QUIC shows a stream to its accepting side only once something's written on it); then the
//!   same messages as on the listener, one a line, and the same attach. An iroh connection finds a dead peer
//!   itself, so its paths aren't dropped for a silence.
//! - **ALPN `pointman/video/1`** (docs/dev/video.md): a video pane's stream, the same way, with the video
//!   attach; once attached the node writes only its frames on it (video.rs).
//! - **ALPN `pointman/call/1`** (docs/dev/call.md): a call pane's stream, the same way, with the call attach;
//!   once attached both ways are length-prefixed frames, an empty one a ping (call.rs, [`direct::call_wire`]).
//! - **A stranger holds nothing:** anyone with the node's ID can reach it before attaching (through the relay
//!   or a forwarded port), so no unidirectional streams and no datagrams, at most [`STREAMS_EACH`]
//!   bidirectional streams a connection with small receive windows, at most [`CONNECTIONS`] connections, and
//!   a connection with no attached stream after [`direct::ATTACH_WITHIN`] is closed. iroh's streams have
//!   their own budget ([`STREAMS`]), so they never crowd out the listener's (the home network's path); an
//!   attached one is still one of its terminal's 8 paths. No port is opened on the router (no portmapper).
//! - **A move's conversation** comes off the same endpoint under its own ALPN, `pointman/move/1`
//!   (moveoffer.rs), and so do a delivery's ranges, `pointman/file/1` (fileoffer.rs): a connection that asks
//!   for one is that protocol's, still one of the [`CONNECTIONS`].
//! - **The node stopping** closes the endpoint, so apps see the drop at once.

use std::net::SocketAddr;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use iroh::endpoint::{presets, Connection, PortmapperConfig, QuicTransportConfig, VarInt};
use iroh::{Endpoint, EndpointAddr, RelayMode, SecretKey, Watcher};
use tracing::{debug, info, warn};

use crate::config;
use crate::direct::{self, Conn, Proto, Wire};
use crate::relays::{Relay, Relays};

pub const ALPN: &[u8] = b"pointman/term/1";
/// A video pane's frames (video.rs).
pub const VIDEO_ALPN: &[u8] = b"pointman/video/1";
/// A call pane's sound (call.rs).
pub const CALL_ALPN: &[u8] = b"pointman/call/1";
/// iroh connections at once.
pub const CONNECTIONS: usize = 16;
/// Bidirectional streams a connection may have open.
pub const STREAMS_EACH: u32 = 8;
/// iroh streams at once, attached or not: iroh's own budget, apart from the listener's.
pub const STREAMS: usize = 32;
/// What a stream, and a connection, may have in flight to the node.
const STREAM_WINDOW: u32 = 256 * 1024;
const CONNECTION_WINDOW: u32 = 2 << 20;

/// How the node's iroh endpoint reaches out.
#[derive(Debug, Clone)]
pub enum Mode {
    Off,
    /// Our relays, core's list as it is from moment to moment (relays.rs), and no address lookup: every dial
    /// carries the relay and addresses it needs (agent.toml's `[terminals] iroh`, on by default).
    Relays(Arc<Relays>),
    /// No relay, no lookup: only this address (tests: `pointman run --iroh 127.0.0.1:0`).
    Local(SocketAddr),
}

impl PartialEq for Mode {
    /// Relays are the same mode when they're the one list.
    fn eq(&self, other: &Mode) -> bool {
        match (self, other) {
            (Mode::Off, Mode::Off) => true,
            (Mode::Relays(a), Mode::Relays(b)) => Arc::ptr_eq(a, b),
            (Mode::Local(a), Mode::Local(b)) => a == b,
            _ => false,
        }
    }
}

/// `$XDG_CONFIG_HOME/pointman/iroh.key`, else `~/.config/pointman/iroh.key`.
pub fn key_file() -> PathBuf {
    config::config_dir().join("iroh.key")
}

/// This node's iroh key: the file's 32 bytes, else new ones written there first (owner-only, in an
/// owner-only folder), so its ID is the same from one start to the next.
/// One that others can read is made owner-only again, and said so. A new one is written whole to a file of
/// its own, then renamed, so a crash never leaves half a key.
pub fn key(path: &Path) -> Result<SecretKey, String> {
    let shown = path.display();
    match std::fs::read(path) {
        Ok(bytes) => {
            let raw: [u8; 32] = bytes.as_slice().try_into().map_err(|_| format!("{shown} isn't an iroh key"))?;
            let mode = std::fs::metadata(path).map(|m| m.permissions().mode() & 0o777).unwrap_or(0o600);
            if mode & 0o077 != 0 {
                warn!("iroh: {shown} was readable by others ({mode:o}); owner-only now");
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                    .map_err(|e| format!("{shown}: {e}"))?;
            }
            return Ok(SecretKey::from_bytes(&raw));
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{shown}: {e}")),
        Err(_) => {}
    }
    let key = SecretKey::generate();
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| format!("{shown}: {e}"))?;
    }
    let tmp = path.with_extension("key.new");
    let _ = std::fs::remove_file(&tmp);
    use std::io::Write as _;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(&key.to_bytes())?;
            f.sync_all()
        })
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| format!("{shown}: {e}"))?;
    info!("iroh: a new key in {shown}");
    Ok(key)
}

/// QUIC as a terminal's paths need it: no unidirectional streams, no datagrams, a few bidirectional ones,
/// small windows (over iroh's own defaults for keep-alives and paths).
fn transport() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .max_concurrent_bidi_streams(VarInt::from_u32(STREAMS_EACH))
        .stream_receive_window(VarInt::from_u32(STREAM_WINDOW))
        .receive_window(VarInt::from_u32(CONNECTION_WINDOW))
        .datagram_receive_buffer_size(None)
        .build()
}

/// Another protocol on the same endpoint (a move's offered conversation, moveoffer.rs; a delivery's file,
/// fileoffer.rs): its ALPN, and what serves a connection that asks for it, each holding one of the
/// [`CONNECTIONS`] while it's served.
pub type Also = (&'static [u8], Arc<dyn Fn(Connection) -> BoxFuture + Send + Sync>);
pub type BoxFuture = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

/// The endpoint while it's up: each stream it's given goes to `on` as a path (a terminal's, a video pane's or a
/// call pane's, by its connection's ALPN), and `moved` is called when its relay changes.
pub struct Iroh {
    pub endpoint: Endpoint,
    accepting: tokio::task::JoinHandle<()>,
    relaying: tokio::task::JoinHandle<()>,
    /// Core's relay list, put to the endpoint as it changes (Mode::Relays).
    following: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Iroh {
    fn drop(&mut self) {
        self.accepting.abort();
        self.relaying.abort();
        if let Some(f) = &self.following {
            f.abort();
        }
    }
}

/// The relay an address goes through, if any.
fn relay_of(addr: &EndpointAddr) -> Option<String> {
    addr.relay_urls().next().map(|u| u.to_string())
}

/// Puts each change of core's relay list to the endpoint (relays.rs): relays gone are removed, new or changed ones
/// inserted, with no restart. The endpoint picks its home relay among them itself.
fn follow_relays(endpoint: &Endpoint, mut list: tokio::sync::watch::Receiver<Vec<Relay>>) -> tokio::task::JoinHandle<()> {
    let endpoint = endpoint.clone();
    let mut had = Relays::map(&list.borrow());
    tokio::spawn(async move {
        while list.changed().await.is_ok() {
            let now = Relays::map(&list.borrow_and_update());
            for url in had.urls::<Vec<_>>() {
                if !now.contains(&url) {
                    info!("iroh: relay {url} no longer listed");
                    endpoint.remove_relay(&url).await;
                }
            }
            for cfg in now.relays::<Vec<_>>() {
                if had.get(&cfg.url).as_deref() != Some(&*cfg) {
                    info!("iroh: relay {} listed", cfg.url);
                    endpoint.insert_relay(cfg.url.clone(), cfg).await;
                }
            }
            had = now;
        }
    })
}

/// Calls `moved` each time the endpoint's relay changes from what it is now: one found after it came up
/// (`online` gave up first: run 2 of 7347 [7581] waited 26 s for one), or another one, or none.
fn watch_relay(endpoint: &Endpoint, moved: Arc<dyn Fn() + Send + Sync>) -> tokio::task::JoinHandle<()> {
    let mut addrs = endpoint.watch_addr();
    let mut said = relay_of(&addrs.get());
    tokio::spawn(async move {
        while let Ok(addr) = addrs.updated().await {
            let now = relay_of(&addr);
            if now != said {
                info!("iroh: relay now {}", now.as_deref().unwrap_or("none"));
                said = now;
                moved();
            }
        }
    })
}

impl Iroh {
    pub async fn start(
        mode: &Mode,
        key: SecretKey,
        live: Arc<AtomicUsize>,
        on: Arc<dyn Fn(Wire, String, Conn, Proto) + Send + Sync>,
        moved: Arc<dyn Fn() + Send + Sync>,
        also: Vec<Also>,
    ) -> Result<Iroh, String> {
        let mut alpns = vec![ALPN.to_vec(), VIDEO_ALPN.to_vec(), CALL_ALPN.to_vec()];
        alpns.extend(also.iter().map(|(alpn, _)| alpn.to_vec()));
        let also = Arc::new(also);
        // the list as it is now, and its changes from here on
        let mut list = match mode {
            Mode::Relays(r) => Some(r.watch()),
            _ => None,
        };
        if let Some(l) = list.as_mut().filter(|l| l.borrow().is_empty()) {
            // core's first list: the node registers as it starts, and the endpoint often comes up a moment before
            // the answer (shipwright's review, 13661 [14330]); with none by then, relays listed later are taken up
            let _ = tokio::time::timeout(std::time::Duration::from_secs(3), l.changed()).await;
        }
        let builder = match mode {
            Mode::Off => return Err("iroh is off".into()),
            Mode::Relays(_) => {
                let now = list.as_mut().map(|l| l.borrow_and_update().clone()).unwrap_or_default();
                let builder = Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Custom(Relays::map(&now)));
                // iroh's test relays have certificates of their own
                #[cfg(test)]
                let builder = builder.ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify());
                builder
            }
            Mode::Local(addr) => Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Disabled)
                .clear_ip_transports()
                .bind_addr(*addr)
                .map_err(|e| format!("iroh on {addr}: {e}"))?,
        };
        // never a port opened on the router (UPnP, PCP, NAT-PMP)
        let endpoint = builder
            .portmapper_config(PortmapperConfig::Disabled)
            .transport_config(transport())
            .secret_key(key)
            .alpns(alpns)
            .bind()
            .await
            .map_err(|e| format!("iroh: {e}"))?;
        if matches!(mode, Mode::Relays(_)) {
            // the first terminal's `opened` says its relay, once it has one
            let _ = tokio::time::timeout(std::time::Duration::from_secs(3), endpoint.online()).await;
        }
        info!("iroh: up as {} on {:?}", endpoint.id(), endpoint.bound_sockets());
        // the apps hear of a relay found later, so one away from home tries again at once
        let relaying = watch_relay(&endpoint, moved);
        let following = list.map(|l| follow_relays(&endpoint, l));
        let ep = endpoint.clone();
        let connections = Arc::new(AtomicUsize::new(0));
        let accepting = tokio::spawn(async move {
            while let Some(incoming) = ep.accept().await {
                let Some(slot) = Conn::take_up_to(&connections, CONNECTIONS) else {
                    incoming.refuse();
                    debug!("iroh: a connection turned away, {CONNECTIONS} open");
                    continue;
                };
                let (live, on, also) = (live.clone(), on.clone(), also.clone());
                tokio::spawn(async move {
                    let _slot = slot;
                    let conn = match incoming.await {
                        Ok(c) => c,
                        // a device's dial that failed: info, as a call's device may be the one (VOICE-22)
                        Err(e) => return info!("iroh: a connection that didn't come: {e}"),
                    };
                    let peer = format!("iroh {}", conn.remote_id().fmt_short());
                    if let Some((alpn, serve)) = also.iter().find(|(alpn, _)| conn.alpn() == *alpn) {
                        debug!("{peer}: {}", String::from_utf8_lossy(alpn));
                        return serve(conn).await;
                    }
                    let proto = match conn.alpn() {
                        a if a == ALPN => Proto::Term,
                        a if a == VIDEO_ALPN => Proto::Video,
                        a if a == CALL_ALPN => Proto::Call,
                        a => {
                            info!("{peer}: an ALPN this node doesn't take ({}); closed", String::from_utf8_lossy(a));
                            return conn.close(VarInt::from_u32(0), b"");
                        }
                    };
                    if proto == Proto::Call {
                        info!("{peer}: a call's connection");
                    }
                    // a connection none of whose streams has attached by then goes, and its streams with it
                    let attached = Arc::new(AtomicBool::new(false));
                    {
                        let (conn, attached, peer) = (conn.clone(), attached.clone(), peer.clone());
                        tokio::spawn(async move {
                            tokio::time::sleep(direct::ATTACH_WITHIN).await;
                            if !attached.load(Ordering::SeqCst) {
                                if proto == Proto::Call {
                                    info!("{peer}: nothing attached; closed");
                                } else {
                                    debug!("{peer}: nothing attached; closed");
                                }
                                conn.close(VarInt::from_u32(0), b"");
                            }
                        });
                    }
                    // one stream a terminal (or pane), each a path; past iroh's budget, one is turned away
                    loop {
                        let (send, recv) = match conn.accept_bi().await {
                            Ok(s) => s,
                            Err(e) => return debug!("{peer}: gone ({e})"),
                        };
                        match Conn::take_up_to(&live, STREAMS) {
                            Some(c) => {
                                let mut wire = match proto {
                                    Proto::Call => direct::call_wire(recv, send),
                                    _ => direct::lines_wire(recv, send),
                                };
                                let attached = attached.clone();
                                wire.on_attach = Some(Box::new(move || attached.store(true, Ordering::SeqCst)));
                                on(wire, peer.clone(), c, proto)
                            }
                            None => debug!("{peer}: a stream turned away, {STREAMS} open"),
                        }
                    }
                });
            }
        });
        Ok(Iroh { endpoint, accepting, relaying, following })
    }

    /// Closes it: its connections end at once, so apps see their paths go.
    pub async fn close(&self) {
        self.accepting.abort();
        self.relaying.abort();
        if let Some(f) = &self.following {
            f.abort();
        }
        self.endpoint.close().await;
    }

    /// Its ID, as `opened.direct.iroh` says it: 64 lowercase hex characters.
    pub fn id(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// The relay it's reachable through now, if it has one yet.
    pub fn relay(&self) -> Option<String> {
        let relay = relay_of(&self.endpoint.addr());
        if relay.is_none() {
            debug!("iroh: no relay yet");
        }
        relay
    }
}

/// Starts the endpoint, saying why when it can't (the node carries on without it).
pub async fn try_start(
    mode: &Mode,
    key_path: &Path,
    live: Arc<AtomicUsize>,
    on: Arc<dyn Fn(Wire, String, Conn, Proto) + Send + Sync>,
    moved: Arc<dyn Fn() + Send + Sync>,
    also: Vec<Also>,
) -> Option<Iroh> {
    if *mode == Mode::Off {
        return None;
    }
    let result = match key(key_path) {
        Ok(k) => Iroh::start(mode, k, live, on, moved, also).await,
        Err(e) => Err(e),
    };
    match result {
        Ok(i) => Some(i),
        Err(e) => {
            warn!("{e}; terminals go without iroh");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_made_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("pointman-iroh-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("pointman/iroh.key");
        let made = key(&file).unwrap();
        assert_eq!(key(&file).unwrap().public(), made.public(), "the same ID from one start to the next");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(file.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        // one others can read is made owner-only again, the same key
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(key(&file).unwrap().public(), made.public());
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!file.with_extension("key.new").exists(), "no half-written key left beside it");
        std::fs::write(&file, b"short").unwrap();
        assert!(key(&file).unwrap_err().contains("isn't an iroh key"));
        let id = made.public().to_string();
        assert!(id.len() == 64 && id.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{id}");
        std::fs::remove_dir_all(dir).ok();
    }

    /// PFE-33 (thread 13661): the endpoint goes through our relays alone, core's list. It comes up with none listed
    /// yet (direct paths only), and a relay core lists after it's up is taken up there and then: its home relay, with
    /// no restart.
    #[tokio::test(flavor = "multi_thread")]
    async fn core_s_relays_are_taken_up_as_they_come() {
        let (_map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
        let list = Relays::new(vec![]);
        let on: Arc<dyn Fn(Wire, String, Conn, Proto) + Send + Sync> = Arc::new(|_, _, _, _| {});
        let iroh = Iroh::start(&Mode::Relays(list.clone()), SecretKey::generate(), Arc::default(), on, Arc::new(|| {}), vec![])
            .await
            .unwrap();
        assert_eq!(relay_of(&iroh.endpoint.addr()), None, "none listed: no relay");
        assert!(list.set(vec![Relay { url: url.to_string(), quic_port: None }]));
        let t = std::time::Instant::now();
        while relay_of(&iroh.endpoint.addr()) != Some(url.to_string()) {
            assert!(t.elapsed() < std::time::Duration::from_secs(10), "the listed relay isn't taken up");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(Mode::Relays(list.clone()), Mode::Relays(list.clone()));
        assert_ne!(Mode::Relays(list), Mode::Relays(Relays::new(vec![])), "another list is another mode");
        iroh.close().await;
    }

    /// shipwright's review (13661 [14330]): the endpoint usually comes up a moment before core's first answer, so it
    /// waits for that list (at most 3 s) and starts with its relay, rather than with none.
    #[tokio::test(flavor = "multi_thread")]
    async fn core_s_first_list_is_waited_for() {
        let (_map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
        let list = Relays::new(vec![]);
        let (later, at) = (list.clone(), url.to_string());
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            later.set(vec![Relay { url: at, quic_port: None }]);
        });
        let on: Arc<dyn Fn(Wire, String, Conn, Proto) + Send + Sync> = Arc::new(|_, _, _, _| {});
        let t = std::time::Instant::now();
        let iroh = Iroh::start(&Mode::Relays(list), SecretKey::generate(), Arc::default(), on, Arc::new(|| {}), vec![])
            .await
            .unwrap();
        assert_eq!(relay_of(&iroh.endpoint.addr()), Some(url.to_string()), "up with core's relay");
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        iroh.close().await;
    }

    /// ttyapp (7347 [7581], [7590]): a relay found after the endpoint came up is said, and so is another one
    /// later. iroh's own test relays, on localhost, held back until the watch has started.
    #[tokio::test]
    async fn a_relay_found_later_is_said() {
        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Custom(iroh::RelayMap::empty()))
            .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
            .portmapper_config(PortmapperConfig::Disabled)
            .clear_ip_transports()
            .bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
            .unwrap()
            .bind()
            .await
            .unwrap();
        let (tx, mut said) = tokio::sync::mpsc::unbounded_channel();
        let watch = watch_relay(
            &endpoint,
            Arc::new(move || {
                let _ = tx.send(());
            }),
        );
        let soon = |secs| tokio::time::sleep(std::time::Duration::from_secs(secs));
        tokio::select! {
            Some(()) = said.recv() => panic!("said with no relay"),
            _ = soon(1) => {}
        }
        assert_eq!(relay_of(&endpoint.addr()), None);

        let (map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
        endpoint.insert_relay(url.clone(), map.get(&url).unwrap()).await;
        tokio::select! {
            got = said.recv() => assert!(got.is_some(), "the watch stopped"),
            _ = soon(10) => panic!("the relay, once found, isn't said"),
        }
        assert_eq!(relay_of(&endpoint.addr()), Some(url.to_string()));
        tokio::select! {
            Some(()) = said.recv() => panic!("said twice for one relay"),
            _ = soon(1) => {}
        }

        // another relay, the first one gone (iroh keeps a lost relay as home until it has another)
        let (map, other, _other_relay) = iroh::test_utils::run_relay_server().await.unwrap();
        endpoint.insert_relay(other.clone(), map.get(&other).unwrap()).await;
        endpoint.remove_relay(&url).await;
        tokio::select! {
            got = said.recv() => assert!(got.is_some(), "the watch stopped"),
            _ = soon(10) => panic!("another relay isn't said"),
        }
        assert_eq!(relay_of(&endpoint.addr()), Some(other.to_string()));
        watch.abort();
        endpoint.close().await;
    }
}
