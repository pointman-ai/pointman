//! A delivery's bytes node to node over iroh (docs/dev/deliveries.md, "pointman/file/1"), never through core:
//! renders from nixos to mac-m4 went up to core and down again at 1–8 MB/s (PFE-18, thread 13661).
//!
//! - **The node it's on** (a `file.offer` job, deliveries.rs) hashes the file and offers it here: `(sha256,
//!   key)` → its path, with the size and modified time it was hashed at. `key` is 32 random bytes made for the
//!   offer, which core hands only to the node it goes to, so a file's sha256 (it's on its asset) isn't enough.
//!   Offers are kept in `<state>/files/offers.json`, so a node that restarts mid-delivery still serves them.
//! - **The node it goes to** dials this node's iroh endpoint under ALPN `pointman/file/1` and asks for a range
//!   a stream: one line, `{"sha256", "key", "offset", "length"}`. The answer is one line, `{"ok": true}` or
//!   `{"error": "…"}`, then exactly `length` bytes, then the stream's finished. Several streams on several
//!   connections at once are what makes it fast; each range stands alone, so a drop loses only what was in
//!   flight.
//! - **An offer lasts** until the fetcher says it has it (a last stream, `{"sha256", "key", "done": true}`), or
//!   [`KEPT`] passes with nothing asked of it. A file that's changed since it was hashed (its size or modified
//!   time) isn't served.
//! - **Dialled back** (PFE-48, thread 15638): a fetch with only a relay to this node (a firewall here that lets
//!   in only what this node sent for, as NixOS's does) asks on that connection, `{"sha256", "key", "back":
//!   {iroh, relay, addrs}, "lanes"}`, and this node dials the fetching node under [`BACK_ALPN`], outward through its
//!   own firewall, up to [`BACK_LANES`] times, and [`BACK_DIALS`] for all fetches at once. Each connection's
//!   first stream, opened from here, says which fetch it's for (`{"sha256", "key"}`); then ranges are asked for
//!   on it as on any other.
//! - **A stranger holds nothing:** at most [`CONNECTIONS`] connections for files at once (each one of the
//!   endpoint's own as well), the endpoint's 8 streams each, [`IDLE`] for anything to happen at each step, a
//!   line of at most [`ASK_MOST`] bytes, and only offered `(sha256, key)` pairs answered. QUIC encrypts it end to
//!   end, and the ID the fetcher dials is this node's, so it knows where the bytes came from.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iroh::endpoint::{ConnectOptions, Connection, QuicTransportConfig, RecvStream, SendStream, VarInt};
use iroh::{Endpoint, EndpointAddr, RelayUrl, TransportAddr};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::AsyncBufReadExt;
use tokio::task::JoinSet;
use tracing::{debug, info, warn};

use crate::compat::fs::FileExt;
use crate::direct::Conn;
use crate::irohpaths;

pub const ALPN: &[u8] = b"pointman/file/1";
/// The fetching node's, dialled from the node offering the file when it asks for that (`back`).
pub const BACK_ALPN: &[u8] = b"pointman/file-back/1";
/// Connections dialled back for one fetch, at most.
pub const BACK_LANES: usize = 4;
/// Dial-backs in flight at once, at most, each from its dial until its connection's served: a key holder
/// asking again and again is turned away past it.
pub const BACK_DIALS: usize = 2 * BACK_LANES;
/// Addresses a fetch may say it's at when it asks to be dialled back, at most.
const BACK_ADDRS: usize = 8;
/// Connections for files served at once: a fetch takes a few.
pub const CONNECTIONS: usize = 8;
/// How long each step may take with nothing happening: an ask, each piece of an answer, a connection with
/// no range in flight.
#[cfg(not(test))]
pub const IDLE: Duration = Duration::from_secs(30);
/// (Tests wait less for a peer that never answers.)
#[cfg(test)]
pub const IDLE: Duration = Duration::from_secs(5);
/// How long an offer lasts with nothing asked of it.
pub const KEPT: Duration = Duration::from_secs(24 * 3600);
/// An ask's line, at most: a `back` carries the fetching node's addresses.
pub const ASK_MOST: u64 = 2048;
/// A range, at most: a fetch asks for its chunks one at a time.
pub const RANGE_MOST: u64 = 64 << 20;
/// What's read from the file at once.
const BLOCK: usize = 2 << 20;
/// What's written to a stream at once, each within [`IDLE`]: a stream sharing a slow path (16 of them through a
/// relay at 1.7 MB/s) takes a 2 MiB block in about 20 s, so a block's whole write would be no measure of nothing
/// happening (irohnix, 13661 [14324]: "not taken within 30 s" on ranges still moving).
const PIECE: usize = 64 << 10;
/// What a fetch may have in flight to it, a stream and a connection: room for a fast LAN, and for a path a
/// long way round.
const FETCH_STREAM_WINDOW: u32 = 16 << 20;
const FETCH_WINDOW: u32 = 64 << 20;

/// A file on offer.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Offered {
    pub sha256: String,
    pub key: String,
    pub path: PathBuf,
    pub size: u64,
    /// Its modified time when it was hashed (seconds, nanoseconds since 1970).
    pub mtime: (u64, u32),
    /// When it was offered, or last asked for (seconds since 1970).
    pub last: u64,
}

/// A file's modified time, as an offer keeps it.
pub fn mtime_of(meta: &std::fs::Metadata) -> (u64, u32) {
    let d = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    (d.as_secs(), d.subsec_nanos())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Offered {
    /// Its file as it was when hashed: the same size and modified time.
    pub fn unchanged(&self) -> bool {
        std::fs::metadata(&self.path).is_ok_and(|m| m.is_file() && m.len() == self.size && mtime_of(&m) == self.mtime)
    }
}

/// Where a dial-back goes out from: the node's iroh endpoint, which terminals start when it's first wanted.
pub type EndpointOf = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Option<Endpoint>> + Send>> + Send + Sync>;

/// The files this node offers, by key.
pub struct Offers {
    file: PathBuf,
    offered: Mutex<HashMap<String, Offered>>,
    live: Arc<AtomicUsize>,
    /// Dial-backs in flight, at most [`BACK_DIALS`].
    dialling: Arc<AtomicUsize>,
    /// Where a dial-back goes out from; none, none is made.
    dial_from: Mutex<Option<EndpointOf>>,
    /// Tests: a wait after each block sent, so a fetch can be caught halfway.
    #[cfg(test)]
    pub pace: std::sync::atomic::AtomicU64,
}

impl Offers {
    /// Offers kept in `file`: those a node before this one left that are still in time, their files unchanged.
    pub fn new(file: PathBuf) -> Arc<Offers> {
        let kept: Vec<Offered> =
            std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let left = kept.len();
        let offered: HashMap<String, Offered> = kept
            .into_iter()
            .filter(|o| now().saturating_sub(o.last) < KEPT.as_secs() && o.unchanged())
            .map(|o| (o.key.clone(), o))
            .collect();
        if left > 0 {
            info!("files: {} of {left} offers from before still on offer", offered.len());
        }
        let me = Arc::new(Offers {
            file,
            offered: Mutex::new(offered),
            live: Arc::default(),
            dialling: Arc::default(),
            dial_from: Mutex::default(),
            #[cfg(test)]
            pace: Default::default(),
        });
        me.save();
        me
    }

    /// Where offers are kept in the node's state folder.
    pub fn file_in(state_dir: &Path) -> PathBuf {
        state_dir.join("files").join("offers.json")
    }

    /// `path` (whose sha256 is `sha256`, hashed when it had `meta`) on offer: its key.
    pub fn offer(&self, sha256: &str, path: &Path, meta: &std::fs::Metadata) -> String {
        let mut raw = [0u8; 32];
        OsRng.fill_bytes(&mut raw);
        let key = raw.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let o = Offered {
            sha256: sha256.to_string(),
            key: key.clone(),
            path: path.to_path_buf(),
            size: meta.len(),
            mtime: mtime_of(meta),
            last: now(),
        };
        {
            let mut offered = self.offered.lock().unwrap();
            offered.retain(|_, o| now().saturating_sub(o.last) < KEPT.as_secs());
            offered.insert(key.clone(), o);
        }
        self.save();
        key
    }

    /// The offer under `key`, if it's for `sha256`.
    pub fn get(&self, sha256: &str, key: &str) -> Option<Offered> {
        let mut offered = self.offered.lock().unwrap();
        let o = offered.get_mut(key).filter(|o| o.sha256 == sha256)?;
        o.last = now();
        Some(o.clone())
    }

    /// No longer on offer: whether it was.
    pub fn withdraw(&self, key: &str) -> bool {
        let gone = self.offered.lock().unwrap().remove(key).is_some();
        if gone {
            self.save();
        }
        gone
    }

    /// Written whole to a file of its own, then renamed, owner-only.
    fn save(&self) {
        let list: Vec<Offered> = self.offered.lock().unwrap().values().cloned().collect();
        let write = || -> std::io::Result<()> {
            if let Some(dir) = self.file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = self.file.with_extension("json.new");
            std::fs::write(&tmp, serde_json::to_vec(&list).unwrap_or_default())?;
            crate::compat::set_mode(&tmp, 0o600)?;
            std::fs::rename(&tmp, &self.file)
        };
        if let Err(e) = write() {
            warn!("files: keeping offers in {}: {e}", self.file.display());
        }
    }

    /// Where its dial-backs go out from.
    pub fn dial_from(&self, endpoint: EndpointOf) {
        *self.dial_from.lock().unwrap() = Some(endpoint);
    }

    /// This protocol on the node's iroh endpoint.
    pub fn also(self: &Arc<Self>) -> irohpaths::Also {
        let me = self.clone();
        (ALPN, Arc::new(move |conn| me.clone().serve(conn)))
    }

    /// One connection asking for ranges, a stream each, until it closes or has nothing in flight for [`IDLE`].
    /// Boxed: an answer can dial back (`back`), which serves the connection it makes here again.
    fn serve(self: Arc<Self>, conn: Connection) -> irohpaths::BoxFuture {
        Box::pin(async move {
            let peer = format!("iroh {}", conn.remote_id().fmt_short());
            let Some(_slot) = Conn::take_up_to(&self.live, CONNECTIONS) else {
                debug!("{peer}: a file's fetch turned away, {CONNECTIONS} served");
                return conn.close(VarInt::from_u32(1), b"busy");
            };
            let mut ranges = JoinSet::new();
            loop {
                tokio::select! {
                    s = conn.accept_bi() => match s {
                        Ok((send, recv)) => {
                            let (me, peer) = (self.clone(), peer.clone());
                            ranges.spawn(async move {
                                if let Err(e) = me.answer(send, recv).await {
                                    debug!("{peer}: {e}");
                                }
                            });
                        }
                        Err(e) => return debug!("{peer}: gone ({e})"),
                    },
                    Some(_) = ranges.join_next(), if !ranges.is_empty() => {}
                    _ = tokio::time::sleep(IDLE), if ranges.is_empty() => {
                        debug!("{peer}: nothing asked in {} s; closed", IDLE.as_secs());
                        return conn.close(VarInt::from_u32(0), b"idle");
                    }
                }
            }
        })
    }

    /// The fetching node dialled from here under [`BACK_ALPN`]: which fetch it's for on a first stream, then its
    /// ranges answered as any connection's.
    async fn dial_back(self: Arc<Self>, endpoint: &Endpoint, back: EndpointAddr, sha256: &str, key: &str) {
        let peer = back.id.fmt_short().to_string();
        // its addresses alone, not its relay: a dial-back is for a direct way, and one raced against the relay
        // took the relay as soon as it answered first (PFE-48, 20 Oct: four dialled back, all by the relay)
        let back = EndpointAddr::from_parts(back.id, back.ip_addrs().map(|a| TransportAddr::Ip(*a)).collect::<Vec<_>>());
        let opts = ConnectOptions::new().with_transport_config(backing());
        let conn = match tokio::time::timeout(IDLE, endpoint.connect_with_opts(back, BACK_ALPN, opts)).await {
            Ok(Ok(connecting)) => match tokio::time::timeout(IDLE, connecting).await {
                Ok(Ok(conn)) => conn,
                Ok(Err(e)) => return debug!("files: dialling {peer} back: {e}"),
                Err(_) => return debug!("files: dialling {peer} back: nothing in {} s", IDLE.as_secs()),
            },
            Ok(Err(e)) => return debug!("files: dialling {peer} back: {e}"),
            Err(_) => return debug!("files: dialling {peer} back: nothing in {} s", IDLE.as_secs()),
        };
        let hello = async {
            let (mut send, _recv) = conn.open_bi().await.map_err(|e| e.to_string())?;
            send.write_all(format!("{}\n", json!({"sha256": sha256, "key": key})).as_bytes())
                .await
                .map_err(|e| e.to_string())?;
            send.finish().map_err(|e| e.to_string())
        };
        if let Err(e) = tokio::time::timeout(IDLE, hello).await.unwrap_or_else(|_| Err("not taken".into())) {
            return debug!("files: dialling {peer} back: {e}");
        }
        self.serve(conn).await
    }

    /// One stream: the ask, and the range if it's on offer.
    async fn answer(self: Arc<Self>, mut send: SendStream, recv: RecvStream) -> Result<(), String> {
        let within = |what: &'static str| move |_| format!("{what} within {} s", IDLE.as_secs());
        let mut line = String::new();
        let mut ask = tokio::io::BufReader::new(tokio::io::AsyncReadExt::take(recv, ASK_MOST));
        tokio::time::timeout(IDLE, ask.read_line(&mut line))
            .await
            .map_err(within("no ask"))?
            .map_err(|e| e.to_string())?;
        let refuse = |mut send: SendStream, why: &str| {
            let why = why.to_string();
            async move {
                let _ = send.write_all(format!("{}\n", json!({"error": why})).as_bytes()).await;
                let _ = send.finish();
                Err(why)
            }
        };
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            return refuse(send, "not an ask: {\"sha256\", \"key\", \"offset\", \"length\"}").await;
        };
        let (sha, key) = (v["sha256"].as_str().unwrap_or_default(), v["key"].as_str().unwrap_or_default());
        let Some(o) = self.get(sha, key) else { return refuse(send, "not on offer").await };
        if v["done"] == true {
            if self.withdraw(key) {
                info!("files: {} ({} bytes) fetched; no longer offered", o.path.display(), o.size);
            }
            send.write_all(b"{\"ok\":true}\n").await.map_err(|e| e.to_string())?;
            return send.finish().map_err(|e| e.to_string());
        }
        if v["back"].is_object() {
            let back = match addr_of(&v["back"]) {
                Ok(a) if a.ip_addrs().count() <= BACK_ADDRS => a,
                Ok(_) => return refuse(send, &format!("at most {BACK_ADDRS} addresses to dial back")).await,
                Err(e) => return refuse(send, &format!("back: {e}")).await,
            };
            let from = self.dial_from.lock().unwrap().clone();
            let Some(endpoint) = (match from {
                Some(f) => f().await,
                None => None,
            }) else {
                return refuse(send, "no endpoint here to dial back from").await;
            };
            let lanes = v["lanes"].as_u64().unwrap_or(1).clamp(1, BACK_LANES as u64);
            let slots: Vec<Conn> = (0..lanes).map_while(|_| Conn::take_up_to(&self.dialling, BACK_DIALS)).collect();
            if slots.is_empty() {
                return refuse(send, &format!("busy: {BACK_DIALS} dial-backs in flight")).await;
            }
            send.write_all(b"{\"ok\":true}\n").await.map_err(|e| e.to_string())?;
            send.finish().map_err(|e| e.to_string())?;
            info!("files: {} asked for by {} with no direct path to here; dialling it back ({} of {lanes})",
                  o.path.display(), back.id.fmt_short(), slots.len());
            for slot in slots {
                let (me, endpoint, back) = (self.clone(), endpoint.clone(), back.clone());
                let (sha, key) = (o.sha256.clone(), o.key.clone());
                tokio::spawn(async move {
                    me.dial_back(&endpoint, back, &sha, &key).await;
                    drop(slot);
                });
            }
            return Ok(());
        }
        let (Some(offset), Some(length)) = (v["offset"].as_u64(), v["length"].as_u64()) else {
            return refuse(send, "no offset and length").await;
        };
        if length == 0 || length > RANGE_MOST || offset.checked_add(length).is_none_or(|end| end > o.size) {
            return refuse(send, &format!("{offset}+{length} isn't a range of its {} bytes", o.size)).await;
        }
        if !o.unchanged() {
            return refuse(send, "it's changed since it was offered").await;
        }
        let file = std::fs::File::open(&o.path).map_err(|e| format!("{}: {e}", o.path.display()));
        let file = match file {
            Ok(f) => Arc::new(f),
            Err(e) => return refuse(send, &e).await,
        };
        tokio::time::timeout(IDLE, send.write_all(b"{\"ok\":true}\n"))
            .await
            .map_err(within("not taken"))?
            .map_err(|e| e.to_string())?;
        let (mut at, end) = (offset, offset + length);
        while at < end {
            let n = (end - at).min(BLOCK as u64) as usize;
            let (f, from) = (file.clone(), at);
            let block = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
                let mut buf = vec![0u8; n];
                f.read_exact_at(&mut buf, from)?;
                Ok(buf)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("reading {}: {e}", o.path.display()))?;
            for piece in block.chunks(PIECE) {
                tokio::time::timeout(IDLE, send.write_all(piece))
                    .await
                    .map_err(within("not taken"))?
                    .map_err(|e| e.to_string())?;
            }
            at += n as u64;
            #[cfg(test)]
            {
                let ms = self.pace.load(std::sync::atomic::Ordering::Relaxed);
                if ms > 0 {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                }
            }
        }
        send.finish().map_err(|e| e.to_string())
    }
}

/// Where this node offers what it offers, with the key: `{iroh, relay, addrs, key}`, as `file.offer`'s result
/// says it.
pub fn offer_of(endpoint: &Endpoint, key: &str) -> Value {
    let addr = endpoint.addr();
    json!({"iroh": endpoint.id().to_string(), "relay": addr.relay_urls().next().map(|u| u.to_string()),
           "addrs": addr.ip_addrs().map(|a| a.to_string()).collect::<Vec<_>>(), "key": key})
}

/// An endpoint as an offer (or a `back`) says it, `{iroh, relay, addrs}`: a relay or an address that isn't one is
/// left out.
pub fn addr_of(at: &Value) -> Result<EndpointAddr, String> {
    let id = at["iroh"].as_str().and_then(|s| s.parse().ok()).ok_or("no iroh ID")?;
    let mut addr = EndpointAddr::new(id);
    if let Some(relay) = at["relay"].as_str() {
        match relay.parse::<RelayUrl>() {
            Ok(r) => addr = addr.with_relay_url(r),
            Err(e) => warn!("files: relay {relay}: {e}; left out"),
        }
    }
    for a in at["addrs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        match a.parse::<SocketAddr>() {
            Ok(a) => addr = addr.with_ip_addr(a),
            Err(_) => warn!("files: {a} isn't an address; left out"),
        }
    }
    Ok(addr)
}

/// Where this node is, `{iroh, relay, addrs}`, for a `back`: its addresses, at most [`BACK_ADDRS`].
pub fn here_of(endpoint: &Endpoint) -> Value {
    let addr = endpoint.addr();
    json!({"iroh": endpoint.id().to_string(), "relay": addr.relay_urls().next().map(|u| u.to_string()),
           "addrs": addr.ip_addrs().take(BACK_ADDRS).map(|a| a.to_string()).collect::<Vec<_>>()})
}

/// Asks the node offering it, on a connection that has only its relay, to dial this node back `lanes` times.
pub async fn ask_back(conn: &Connection, sha256: &str, key: &str, here: &Value, lanes: usize) -> Result<(), RangeError> {
    let lost = |e: String| RangeError::Lost(e);
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| lost(e.to_string()))?;
    let ask = json!({"sha256": sha256, "key": key, "back": here, "lanes": lanes});
    send.write_all(format!("{ask}\n").as_bytes()).await.map_err(|e| lost(e.to_string()))?;
    send.finish().map_err(|e| lost(e.to_string()))?;
    answered(&mut recv).await
}

/// A dialled-back connection taken for a fetch: room for as much in flight as a fetch's own (its windows were
/// this node's, the accepting side's).
pub fn widen(conn: &Connection) {
    conn.set_receive_window(VarInt::from_u32(FETCH_WINDOW));
}

/// Why a range didn't come.
#[derive(Debug, PartialEq)]
pub enum RangeError {
    /// The node offering it said no (not on offer, changed since): asking again won't help.
    Refused(String),
    /// The way there failed (a drop, nothing for [`IDLE`]): asking again may.
    Lost(String),
    /// This node couldn't keep what came (its disk): no way of asking will help.
    Here(String),
    /// No direct path to it, only a relay: the board's is faster.
    Indirect(String),
}

impl std::fmt::Display for RangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RangeError::Refused(e) => write!(f, "it says {e}"),
            RangeError::Lost(e) | RangeError::Here(e) | RangeError::Indirect(e) => write!(f, "{e}"),
        }
    }
}

/// A connection to the node offering a file (`offer`: `{iroh, relay, addrs}`), on a fetch's own QUIC.
pub async fn dial(endpoint: &Endpoint, offer: &Value) -> Result<Connection, RangeError> {
    dial_within(endpoint, offer, IDLE).await
}

/// [`dial`], given up on after `within` in all: a fetch's first contact waits no longer than it would for a direct
/// path (MB-908).
pub async fn dial_within(endpoint: &Endpoint, offer: &Value, within: Duration) -> Result<Connection, RangeError> {
    let lost = RangeError::Lost;
    let addr = addr_of(offer).map_err(RangeError::Refused)?;
    let opts = ConnectOptions::new().with_transport_config(fetching());
    let reaching = async {
        let connecting =
            endpoint.connect_with_opts(addr, ALPN, opts).await.map_err(|e| lost(format!("reaching it: {e}")))?;
        connecting.await.map_err(|e| lost(format!("reaching it: {e}")))
    };
    tokio::time::timeout(within, reaching)
        .await
        .map_err(|_| lost(format!("no way to it within {:.0} s", within.as_secs_f64())))?
}

/// The answer's first line, on a stream just asked: `{"ok": true}`, else what it says.
async fn answered(recv: &mut RecvStream) -> Result<(), RangeError> {
    let lost = |e: String| RangeError::Lost(e);
    let mut line = Vec::with_capacity(64);
    let mut byte = [0u8; 1];
    loop {
        let n = tokio::time::timeout(IDLE, recv.read(&mut byte))
            .await
            .map_err(|_| lost(format!("no answer within {} s", IDLE.as_secs())))?
            .map_err(|e| lost(e.to_string()))?;
        match n {
            Some(_) if byte[0] == b'\n' => break,
            Some(_) if line.len() < ASK_MOST as usize => line.push(byte[0]),
            Some(_) => return Err(lost("an answer that never ends".into())),
            None => return Err(lost("no answer".into())),
        }
    }
    let v: Value = serde_json::from_slice(&line).map_err(|_| lost("not an answer".into()))?;
    match v["error"].as_str() {
        Some(e) => Err(RangeError::Refused(e.to_string())),
        None if v["ok"] == true => Ok(()),
        None => Err(lost("not an answer".into())),
    }
}

/// `length` bytes of the file from `offset`, on a stream of their own: given to `put` a block at a time (at
/// most [`BLOCK`], filled before it's given), each with where it goes.
pub async fn range<F, Fut>(
    conn: &Connection,
    sha256: &str,
    key: &str,
    offset: u64,
    length: u64,
    mut put: F,
) -> Result<(), RangeError>
where
    F: FnMut(u64, Vec<u8>) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let lost = |e: String| RangeError::Lost(e);
    let ask = json!({"sha256": sha256, "key": key, "offset": offset, "length": length});
    let (_send, mut recv) = asked(conn, &ask).await?;
    answered(&mut recv).await?;
    let mut got = 0u64;
    while got < length {
        let mut block = vec![0u8; (length - got).min(BLOCK as u64) as usize];
        let mut filled = 0;
        while filled < block.len() {
            let n = tokio::time::timeout(IDLE, recv.read(&mut block[filled..]))
                .await
                .map_err(|_| lost(format!("nothing came for {} s", IDLE.as_secs())))?
                .map_err(|e| lost(e.to_string()))?;
            match n {
                Some(n) => filled += n,
                None => return Err(lost(format!("{} bytes of {length}", got + filled as u64))),
            }
        }
        put(offset + got, block).await.map_err(RangeError::Here)?;
        got += filled as u64;
    }
    // nothing past what was asked for
    let mut more = [0u8; 1];
    match tokio::time::timeout(IDLE, recv.read(&mut more)).await {
        Ok(Ok(None)) => Ok(()),
        Ok(Ok(Some(_))) => Err(lost(format!("more than the {length} bytes asked for"))),
        Ok(Err(e)) => Err(lost(e.to_string())),
        Err(_) => Err(lost(format!("not finished within {} s", IDLE.as_secs()))),
    }
}

/// Tells the node offering it that it's all here: it's offered no more.
pub async fn done(conn: &Connection, sha256: &str, key: &str) -> Result<(), RangeError> {
    let (_send, mut recv) = asked(conn, &json!({"sha256": sha256, "key": key, "done": true})).await?;
    answered(&mut recv).await
}

/// A stream of its own with `ask` written on it, its side finished: each step within [`IDLE`], so a peer that never
/// answers (a relay that doesn't carry its packets, 13661 [14261]) fails the range, and never holds the fetch.
async fn asked(conn: &Connection, ask: &Value) -> Result<(SendStream, RecvStream), RangeError> {
    let lost = |e: String| RangeError::Lost(e);
    let within = |what: &'static str| move |_| lost(format!("{what} within {} s", IDLE.as_secs()));
    let (mut send, recv) = tokio::time::timeout(IDLE, conn.open_bi())
        .await
        .map_err(within("no stream"))?
        .map_err(|e| lost(e.to_string()))?;
    tokio::time::timeout(IDLE, send.write_all(format!("{ask}\n").as_bytes()))
        .await
        .map_err(within("the ask not taken"))?
        .map_err(|e| lost(e.to_string()))?;
    send.finish().map_err(|e| lost(e.to_string()))?;
    Ok((send, recv))
}

/// A dial-back's QUIC, from the node offering the file: the fetching node opens its range streams on it.
fn backing() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .max_concurrent_bidi_streams(VarInt::from_u32(16))
        .datagram_receive_buffer_size(None)
        .build()
}

/// A fetch's own QUIC: it opens streams and takes none, with room for many MB in flight.
fn fetching() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .max_concurrent_bidi_streams(VarInt::from_u32(0))
        .stream_receive_window(VarInt::from_u32(FETCH_STREAM_WINDOW))
        .receive_window(VarInt::from_u32(FETCH_WINDOW))
        .datagram_receive_buffer_size(None)
        .build()
}
