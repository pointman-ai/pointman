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
#[cfg(unix)]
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
#[cfg(unix)]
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

/// Windows: the key is owner-only, which isn't there yet (MB-361), so no iroh paths there.
#[cfg(windows)]
pub fn key(path: &Path) -> Result<SecretKey, String> {
    Err(crate::compat::not_yet(&format!("keeping {} owner-only", path.display())).to_string())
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
    /// The home relay kept connected ([`Iroh::keep_relay`]).
    keeping: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Iroh {
    fn drop(&mut self) {
        self.accepting.abort();
        self.relaying.abort();
        for t in [&self.following, &self.keeping].into_iter().flatten() {
            t.abort();
        }
    }
}

/// The relay an address goes through, if any.
fn relay_of(addr: &EndpointAddr) -> Option<String> {
    addr.relay_urls().next().map(|u| u.to_string())
}

/// Puts each change of core's relay list to the endpoint (relays.rs): relays gone are removed, new or changed ones
/// inserted, with no restart. The endpoint picks its home relay among them itself. `had` is the map the endpoint was
/// built with, not the list as it is now: a list that came while the endpoint came up is a change it hasn't had
/// (PFE-93: taken as the endpoint's own, it never reached it, so iroh had no relays and picked no home relay).
fn follow_relays(
    endpoint: &Endpoint,
    mut had: iroh::RelayMap,
    mut list: tokio::sync::watch::Receiver<Vec<Relay>>,
) -> tokio::task::JoinHandle<()> {
    let endpoint = endpoint.clone();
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

/// The health check's part for the home relay (VOICE-22).
pub const RELAY_PART: &str = "node/relay";
/// How often the machine's addresses are looked at, and the home relay's connection with them.
const RELAY_LOOK: std::time::Duration = std::time::Duration::from_secs(5);
/// A home relay not connected this long fails the health check, and iroh is told to look again each time this
/// long passes while it stays down.
const RELAY_DOWN: std::time::Duration = std::time::Duration::from_secs(60);

/// What the machine's addresses are now ([`direct::addresses`]; a test's own).
pub type Addresses = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// The home relay's connection as the node last saw it (VOICE-22). iroh keeps a relay as home after its connection
/// drops, so its URL alone (`relay now`, `opened.direct.relay`) said nothing when mac-m4 changed networks and never
/// got its relay back: James's first call dialed sin1, and nobody was there. This is the connection itself, for the
/// log, the health check (`node/relay`) and [`keep_relay`]'s nudges.
#[derive(Default)]
pub struct RelayWatch {
    link: std::sync::Mutex<Link>,
    /// The health check's: called when the part changes (down a minute, or back after that).
    kick: std::sync::Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// How often iroh was told to look again.
    nudges: AtomicUsize,
}

#[derive(Default)]
struct Link {
    /// Whether core lists relays for this node: with none, having no relay isn't a fault.
    listed: bool,
    /// The home relay and whether it's connected; None before iroh picks one.
    relay: Option<(String, bool)>,
    /// iroh's last error connecting to it.
    error: Option<String>,
    /// Since when it hasn't been connected (relays listed).
    down_since: Option<std::time::Instant>,
    /// Whether the health check was told it's down.
    said_down: bool,
}

impl RelayWatch {
    /// Calls `kick` each time the health part changes.
    pub fn on_change(&self, kick: Arc<dyn Fn() + Send + Sync>) {
        *self.kick.lock().unwrap() = Some(kick);
    }

    /// iroh's home relays' status: each change is said at info.
    fn saw(&self, status: &[iroh::endpoint::RelayStatus], listed: bool) {
        let relay = status
            .iter()
            .find(|s| s.is_connected())
            .or(status.first())
            .map(|s| (s.url().to_string(), s.is_connected()));
        let error = status.iter().find_map(|s| s.last_error()).map(|e| format!("{e:#}"));
        let mut l = self.link.lock().unwrap();
        // none while it's given afresh: still the one it had, not connected
        let relay = relay.or_else(|| l.relay.clone().filter(|_| listed).map(|(url, _)| (url, false)));
        let error = error.or_else(|| l.error.clone().filter(|_| relay.as_ref().is_some_and(|r| !r.1)));
        if relay != l.relay {
            match &relay {
                Some((url, true)) => info!("iroh: relay {url} connected"),
                Some((url, false)) => {
                    info!("iroh: relay {url} not connected: {}", error.as_deref().unwrap_or("no error yet"))
                }
                None if listed => info!("iroh: no home relay"),
                None => {}
            }
        }
        l.relay = relay;
        l.error = error;
        self.listed_now(&mut l, listed);
    }

    fn listed_now(&self, l: &mut Link, listed: bool) {
        l.listed = listed;
        let up = matches!(l.relay, Some((_, true)));
        if up || !listed {
            l.down_since = None;
        } else if l.down_since.is_none() {
            l.down_since = Some(std::time::Instant::now());
        }
    }

    /// How long the home relay has been down, if it is; whether the health check should hear of a change.
    fn look(
        &self,
        listed: bool,
        down_after: std::time::Duration,
    ) -> (Option<std::time::Duration>, Option<String>, bool) {
        let mut l = self.link.lock().unwrap();
        self.listed_now(&mut l, listed);
        let down = l.down_since.map(|t| t.elapsed());
        let failing = down.is_some_and(|d| d >= down_after);
        let changed = failing != l.said_down;
        l.said_down = failing;
        (down, l.relay.as_ref().map(|(url, _)| url.clone()), changed)
    }

    fn kick(&self) {
        let kick = self.kick.lock().unwrap().clone();
        if let Some(k) = kick {
            k();
        }
    }

    /// How often iroh was told to look again.
    pub fn nudges(&self) -> usize {
        self.nudges.load(Ordering::Relaxed)
    }

    /// The health check's `node/relay`: once relays are listed, whether the home relay is connected. Down a minute,
    /// it fails, and a restart of the node (which makes a new connection) is offered.
    pub fn part(&self) -> Option<crate::health::common::Part> {
        let l = self.link.lock().unwrap();
        if !l.listed {
            return None;
        }
        let mut p = crate::health::common::Part::new(RELAY_PART, "node").name("relay");
        p.parent = Some("node".into());
        Some(match (&l.relay, l.said_down) {
            (Some((url, true)), _) => p.why(Some(format!("connected to {url}"))),
            (relay, true) => {
                let mins = l.down_since.map_or(1, |t| (t.elapsed().as_secs() / 60).max(1));
                let to = relay.as_ref().map(|(url, _)| format!(" to {url}")).unwrap_or_default();
                let error = l.error.as_deref().map(|e| format!(": {e}")).unwrap_or_default();
                p.state("failing").needs(&["restart"]).why(Some(format!(
                    "relay: not connected{to} for {mins} min{error}. Calls and terminals from other networks can't \
                     reach this machine; restarting the node connects again"
                )))
            }
            _ => p.why(Some("connecting".into())),
        })
    }
}

/// Tells iroh the network may have changed, and gives it its home relay afresh: removed and put back, so it dials it
/// again at once, whatever state its last connection left (a network change alone does nothing when iroh's own
/// watch already saw it). With none picked yet, every relay core lists.
async fn refresh(endpoint: &Endpoint, watch: &RelayWatch, urls: Vec<String>) {
    watch.nudges.fetch_add(1, Ordering::Relaxed);
    endpoint.network_change().await;
    for url in urls.iter().filter_map(|u| u.parse::<iroh::RelayUrl>().ok()) {
        if let Some(cfg) = endpoint.remove_relay(&url).await {
            endpoint.insert_relay(url, cfg).await;
        }
    }
}

/// Keeps the home relay connected (VOICE-22): says each change in its connection, and gives iroh its relay afresh
/// ([`refresh`]) when the machine's addresses change (iroh watches for that itself, but mac-m4's change on 26 Oct
/// left it with no relay for hours) and each `down_after` while the relay stays down.
fn keep_relay(
    endpoint: &Endpoint,
    watch: Arc<RelayWatch>,
    list: tokio::sync::watch::Receiver<Vec<Relay>>,
    addresses: Addresses,
    look_every: std::time::Duration,
    down_after: std::time::Duration,
) -> tokio::task::JoinHandle<()> {
    let endpoint = endpoint.clone();
    tokio::spawn(async move {
        let listed = || !list.borrow().is_empty();
        let afresh = |url: &Option<String>| match url {
            Some(u) => vec![u.clone()],
            None => list.borrow().iter().map(|r| r.url.clone()).collect(),
        };
        let mut status = endpoint.home_relay_status();
        watch.saw(&status.get(), listed());
        let mut had = addresses();
        let mut looks = tokio::time::interval(look_every);
        looks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut refreshed: Option<std::time::Instant> = None;
        loop {
            tokio::select! {
                s = status.updated() => match s {
                    Ok(s) => {
                        watch.saw(&s, listed());
                        if s.iter().any(|s| s.is_connected()) && watch.look(listed(), down_after).2 {
                            watch.kick();
                        }
                    }
                    Err(_) => return,
                },
                _ = looks.tick() => {
                    let (down, url, changed) = watch.look(listed(), down_after);
                    if changed {
                        watch.kick();
                    }
                    let now = addresses();
                    if now != had {
                        info!("iroh: this machine's addresses changed ({} to {}); giving iroh its relay afresh", had.join(", "), now.join(", "));
                        had = now;
                        refresh(&endpoint, &watch, afresh(&url)).await;
                        refreshed = Some(std::time::Instant::now());
                        continue;
                    }
                    let Some(down) = down.filter(|d| *d >= down_after) else { continue };
                    if refreshed.is_some_and(|t| t.elapsed() < down_after) {
                        continue;
                    }
                    info!(
                        "iroh: relay {} not connected for {} s; giving iroh its relay afresh",
                        url.as_deref().unwrap_or("(none picked)"),
                        down.as_secs()
                    );
                    refresh(&endpoint, &watch, afresh(&url)).await;
                    refreshed = Some(std::time::Instant::now());
                }
            }
        }
    })
}

impl Iroh {
    /// Keeps its home relay connected and said to `watch` ([`keep_relay`]), with core's relays (Mode::Relays).
    pub fn keep_relay(&mut self, mode: &Mode, watch: Arc<RelayWatch>, addresses: Addresses) {
        if let Mode::Relays(r) = mode {
            self.keeping = Some(keep_relay(&self.endpoint, watch, r.watch(), addresses, RELAY_LOOK, RELAY_DOWN));
        }
    }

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
        // the list the endpoint is built with: any change after it is followed (follow_relays)
        let built = list.as_mut().map(|l| l.borrow_and_update().clone()).unwrap_or_default();
        let builder = match mode {
            Mode::Off => return Err("iroh is off".into()),
            Mode::Relays(_) => {
                let builder = Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Custom(Relays::map(&built)));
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
        let following = list.map(|l| follow_relays(&endpoint, Relays::map(&built), l));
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
        Ok(Iroh { endpoint, accepting, relaying, following, keeping: None })
    }

    /// Closes it: its connections end at once, so apps see their paths go.
    pub async fn close(&self) {
        self.accepting.abort();
        self.relaying.abort();
        for t in [&self.following, &self.keeping].into_iter().flatten() {
            t.abort();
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
    relay: &Arc<RelayWatch>,
) -> Option<Iroh> {
    if *mode == Mode::Off {
        return None;
    }
    let result = match key(key_path) {
        Ok(k) => Iroh::start(mode, k, live, on, moved, also).await,
        Err(e) => Err(e),
    };
    match result {
        Ok(mut i) => {
            i.keep_relay(mode, relay.clone(), Arc::new(direct::addresses));
            Some(i)
        }
        Err(e) => {
            warn!("{e}; terminals go without iroh");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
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

    /// A relay server on 127.0.0.1:`port` (0: any), with a certificate of its own, as iroh's test relays are.
    async fn relay_at(port: u16) -> iroh_relay::server::Server {
        use iroh_relay::server::{CertConfig, RelayConfig, Server, ServerConfig, TlsConfig};
        let (_, server_config) = iroh_relay::server::testing::self_signed_tls_certs_and_config();
        let mut relay = RelayConfig::new((std::net::Ipv4Addr::LOCALHOST, 0));
        relay.tls = Some(TlsConfig::new((std::net::Ipv4Addr::LOCALHOST, port), CertConfig::Manual { server_config }));
        let mut config = ServerConfig::default();
        config.relay = Some(relay);
        Server::spawn(config).await.unwrap()
    }

    async fn until(what: &str, within: std::time::Duration, ok: impl Fn() -> bool) {
        let t = std::time::Instant::now();
        while !ok() {
            assert!(t.elapsed() < within, "{what}: not within {within:?}");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    /// VOICE-22 (James's first call): the home relay's connection is watched, not its URL. A relay that goes away
    /// fails `node/relay` once it's been down `down_after`, with a restart offered and the health check kicked, and
    /// iroh is given it afresh; a change in the machine's addresses (a network change, simulated) gives it afresh
    /// at once, so it's connected again within seconds of being back, and passes again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_lost_relay_fails_the_check_and_a_network_change_brings_it_back() {
        let first = relay_at(0).await;
        let port = first.https_addr().unwrap().port();
        let url: iroh::RelayUrl = format!("https://127.0.0.1:{port}").parse().unwrap();
        let list = Relays::new(vec![Relay { url: url.to_string(), quic_port: None }]);
        let on: Arc<dyn Fn(Wire, String, Conn, Proto) + Send + Sync> = Arc::new(|_, _, _, _| {});
        let iroh = Iroh::start(
            &Mode::Relays(list.clone()),
            SecretKey::generate(),
            Arc::default(),
            on,
            Arc::new(|| {}),
            vec![],
        )
        .await
        .unwrap();
        let watch = Arc::new(RelayWatch::default());
        let kicks = Arc::new(AtomicUsize::new(0));
        let k = kicks.clone();
        watch.on_change(Arc::new(move || {
            k.fetch_add(1, Ordering::SeqCst);
        }));
        let addresses = Arc::new(std::sync::Mutex::new(vec!["192.168.101.25".to_string()]));
        let now = addresses.clone();
        let secs = std::time::Duration::from_secs;
        let keeping = keep_relay(
            &iroh.endpoint,
            watch.clone(),
            list.watch(),
            Arc::new(move || now.lock().unwrap().clone()),
            std::time::Duration::from_millis(100),
            secs(2),
        );
        let part = || watch.part().unwrap();
        // the part comes with the watch's first look, once it has core's list
        until("connected", secs(10), || watch.part().and_then(|p| p.why) == Some(format!("connected to {url}"))).await;
        assert_eq!(
            (part().id.as_str(), part().state.as_str(), part().parent.as_deref()),
            (RELAY_PART, "ok", Some("node"))
        );
        assert_eq!((kicks.load(Ordering::SeqCst), watch.nudges()), (0, 0), "nothing to say while it's up");

        // the relay goes away: said, and after 2 s the part fails and the check is kicked
        first.shutdown().await.unwrap();
        until("failing", secs(10), || part().state == "failing").await;
        let p = part();
        assert_eq!(p.needs, ["restart"]);
        let why = p.why.unwrap();
        assert!(why.starts_with(&format!("relay: not connected to {url} for 1 min")), "{why}");
        assert!(why.contains("Calls and terminals from other networks can't reach this machine"), "{why}");
        assert_eq!(kicks.load(Ordering::SeqCst), 1, "kicked once for the change");
        until("given afresh while down", secs(5), || watch.nudges() >= 1).await;

        // it's back, and the machine's addresses change: connected again within seconds
        let _back = relay_at(port).await;
        let before = watch.nudges();
        *addresses.lock().unwrap() = vec!["10.0.58.11".to_string()];
        until("given afresh for the change", secs(1), || watch.nudges() > before).await;
        until("connected again", secs(5), || part().state == "ok").await;
        assert_eq!(part().why, Some(format!("connected to {url}")));
        assert_eq!(kicks.load(Ordering::SeqCst), 2, "kicked again: it passes now");

        // no relays listed: no part
        list.set(vec![]);
        until("no part with none listed", secs(2), || watch.part().is_none()).await;
        keeping.abort();
        iroh.close().await;
    }

    /// PFE-93: core's first list can come after the endpoint was built with none but before its changes are
    /// followed (mac-m4's POST /v1/node/relays took 3.9-5.6 s on each of its 6 restarts since 6 Nov that picked no
    /// relay, 2.5-3.7 s on those that did). The list then has to reach the endpoint all the same: it was taken as the
    /// endpoint's already, so iroh had no relay map, ran no net report and picked no home relay until a restart.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_list_that_comes_while_the_endpoint_comes_up_is_taken() {
        let relay = relay_at(0).await;
        let url: iroh::RelayUrl = format!("https://127.0.0.1:{}", relay.https_addr().unwrap().port()).parse().unwrap();
        let list = Relays::new(vec![]);
        // after start's 3 s wait for a first list (the endpoint is built with none) and within its 3 s wait to be
        // online, so before the list is followed
        let late = list.clone();
        let relays = vec![Relay { url: url.to_string(), quic_port: None }];
        let setting = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(4500)).await;
            late.set(relays);
        });
        let on: Arc<dyn Fn(Wire, String, Conn, Proto) + Send + Sync> = Arc::new(|_, _, _, _| {});
        let iroh = Iroh::start(
            &Mode::Relays(list.clone()),
            SecretKey::generate(),
            Arc::default(),
            on,
            Arc::new(|| {}),
            vec![],
        )
        .await
        .unwrap();
        assert!(!list.watch().borrow().is_empty(), "the list came after start returned: not the race");
        setting.await.unwrap();
        let endpoint = iroh.endpoint.clone();
        until("a home relay from the late list", std::time::Duration::from_secs(10), || {
            relay_of(&endpoint.addr()) == Some(url.to_string())
        })
        .await;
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
