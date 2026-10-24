//! A moved conversation carried node to node over iroh (James, thread 7940 [9772], [9784]), not through core:
//! core is far from both (0.3–0.6 s away), and 12 MB took 27 s up to it from nixos alone.
//!
//! - **The node it leaves** (job 1 of a move between machines, moves.rs `move_out`) compresses and seals the
//!   transcript to the other machine's key (pointman-vault, format v2), keeps it in `<state>/moves/offers/`,
//!   and offers it by its sha256 on the node's iroh endpoint (irohpaths.rs) under ALPN `pointman/move/1`. Job
//!   1's result says where: `offer: {iroh, relay, addrs}`, which core hands to job 2 as `conversation`.
//! - **The node it goes to** (job 2, `move_in`) dials that, opens one bidirectional stream and writes one
//!   line, `{"sha256": …}`. The bytes come back only if that sha256 is on offer (else the connection's closed,
//!   saying so), then the stream's finished. It checks the size and sha256 before it unseals anything, and
//!   closes the connection with code 0 once it has them all.
//! - **An offer lasts** until it's been fetched whole (the fetcher's code 0) or [`KEPT`] has passed, and goes
//!   with the node: a node starting removes what one before it left offered.
//! - **A stranger holds nothing:** at most [`CONNECTIONS`] connections served at once (each one of the
//!   endpoint's own as well), [`IDLE`] for anything to happen at each step, a line of at most [`ASK_MOST`]
//!   bytes, and only offered sha256s answered. What it gets is sealed to another machine's key anyway. The
//!   endpoint opens no port on the router (no portmapper).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iroh::endpoint::{ConnectOptions, Connection, ConnectionError, QuicTransportConfig, SendStream, VarInt};
use iroh::{Endpoint, EndpointAddr, RelayUrl};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::AsyncBufReadExt;
use tracing::{debug, info, warn};

use crate::direct::Conn;
use crate::irohpaths;
use crate::types::pointman::v1::{agents_move_result, Conversation};

pub const ALPN: &[u8] = b"pointman/move/1";
/// Connections served at once.
pub const CONNECTIONS: usize = 4;
/// How long each step may take with nothing happening: the ask, each part of the answer, the fetcher's close.
pub const IDLE: Duration = Duration::from_secs(30);
/// How long a conversation stays on offer, unfetched.
pub const KEPT: Duration = Duration::from_secs(3600);
/// The ask's line, at most.
pub const ASK_MOST: u64 = 256;
const PART: usize = 64 * 1024;
/// What a fetch may have in flight to it: a conversation's a few MB, over paths a long way round.
const FETCH_STREAM_WINDOW: u32 = 8 << 20;
const FETCH_WINDOW: u32 = 16 << 20;

/// The conversations this node offers, by sha256: the sealed file each is.
pub struct Offers {
    dir: PathBuf,
    offered: Mutex<HashMap<String, PathBuf>>,
    live: Arc<AtomicUsize>,
}

impl Offers {
    /// Offers kept in `dir`; what's there from a node before this one goes, as nothing offers it now.
    pub fn new(dir: PathBuf) -> Arc<Offers> {
        if let Ok(left) = std::fs::read_dir(&dir) {
            for f in left.flatten() {
                let _ = std::fs::remove_file(f.path());
            }
        }
        Arc::new(Offers { dir, offered: Mutex::default(), live: Arc::default() })
    }

    /// Where an offer's file is kept: `<dir>/<sha256>`.
    pub fn file(&self, sha: &str) -> PathBuf {
        self.dir.join(sha)
    }

    /// `file` (sealed, whose sha256 is `sha`) on offer for `kept`, or until it's fetched whole.
    pub fn offer(self: &Arc<Self>, sha: &str, file: PathBuf, kept: Duration) {
        self.offered.lock().unwrap().insert(sha.to_string(), file);
        let (me, sha) = (Arc::downgrade(self), sha.to_string());
        tokio::spawn(async move {
            tokio::time::sleep(kept).await;
            if let Some(me) = me.upgrade() {
                if me.withdraw(&sha) {
                    info!(
                        "move: conversation {} unfetched in {} min; no longer offered",
                        &sha[..12],
                        kept.as_secs() / 60
                    );
                }
            }
        });
    }

    /// No longer on offer, its file gone: whether it was.
    pub fn withdraw(&self, sha: &str) -> bool {
        let Some(file) = self.offered.lock().unwrap().remove(sha) else { return false };
        let _ = std::fs::remove_file(file);
        true
    }

    /// This protocol on the node's iroh endpoint.
    pub fn also(self: &Arc<Self>) -> irohpaths::Also {
        let me = self.clone();
        (ALPN, Arc::new(move |conn| Box::pin(me.clone().serve(conn))))
    }

    /// One connection asking for a conversation.
    async fn serve(self: Arc<Self>, conn: Connection) {
        let peer = format!("iroh {}", conn.remote_id().fmt_short());
        let Some(_slot) = Conn::take_up_to(&self.live, CONNECTIONS) else {
            debug!("{peer}: a move's fetch turned away, {CONNECTIONS} served");
            return conn.close(VarInt::from_u32(1), b"busy");
        };
        // the answer's stream stays until the connection's closed: dropped first, it would finish, and on a refusal
        // the fetcher could read an empty answer before it heard why (one test run in three, thread 7945 [14183])
        let mut held = None;
        match self.answer(&conn, &mut held).await {
            Ok(sha) => {
                info!("move: conversation {} fetched by {peer}", &sha[..12]);
                self.withdraw(&sha);
            }
            Err(e) => {
                debug!("{peer}: {e}");
                conn.close(VarInt::from_u32(1), e.as_bytes());
            }
        }
    }

    /// The ask, and the bytes if they're on offer, until the fetcher says it has them all: their sha256.
    async fn answer(&self, conn: &Connection, held: &mut Option<SendStream>) -> Result<String, String> {
        let within = |what: &'static str| move |_| format!("{what} within {} s", IDLE.as_secs());
        let (send, recv) =
            tokio::time::timeout(IDLE, conn.accept_bi()).await.map_err(within("no ask"))?.map_err(|e| e.to_string())?;
        let send = held.insert(send);
        let mut line = String::new();
        let mut ask = tokio::io::BufReader::new(tokio::io::AsyncReadExt::take(recv, ASK_MOST));
        tokio::time::timeout(IDLE, ask.read_line(&mut line))
            .await
            .map_err(within("no ask"))?
            .map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(line.trim()).map_err(|_| "not an ask: {\"sha256\": …}".to_string())?;
        let sha = v["sha256"].as_str().unwrap_or_default().to_string();
        let file = self.offered.lock().unwrap().get(&sha).cloned().ok_or("not on offer")?;
        let bytes = crate::runs::off_runtime(|| std::fs::read(&file)).map_err(|_| "not on offer any more")?;
        for part in bytes.chunks(PART) {
            tokio::time::timeout(IDLE, send.write_all(part))
                .await
                .map_err(within("not taken"))?
                .map_err(|e| e.to_string())?;
        }
        send.finish().map_err(|e| e.to_string())?;
        // the fetcher closes the connection with 0 once it has every byte
        match tokio::time::timeout(IDLE, conn.closed()).await.map_err(within("not all taken"))? {
            ConnectionError::ApplicationClosed(c) if c.error_code == VarInt::from_u32(0) => Ok(sha),
            e => Err(format!("not all taken: {e}")),
        }
    }
}

/// Where this node offers what it offers: `{iroh, relay, addrs}`, as job 1's result says it.
pub fn offer(endpoint: &Endpoint) -> agents_move_result::Offer {
    let addr = endpoint.addr();
    agents_move_result::Offer {
        iroh: endpoint.id().to_string(),
        relay: addr.relay_urls().next().map(|u| u.to_string()),
        addrs: addr.ip_addrs().map(|a| a.to_string()).collect(),
        ..Default::default()
    }
}

/// [`offer`] as today's JSON.
#[cfg(test)]
pub fn offer_of(endpoint: &Endpoint) -> Value {
    crate::jobparams::value(&offer(endpoint))
}

/// [`fetch_offered`] for a conversation in today's JSON, read through its message.
#[cfg(test)]
pub async fn fetch(endpoint: &Endpoint, conversation: &Value) -> Result<Vec<u8>, String> {
    fetch_offered(endpoint, &crate::jobparams::params(conversation).map_err(|e| format!("conversation: {e}"))?).await
}

/// The conversation core said is on offer (`{sha256, size, iroh, relay, addrs}`), fetched from that node
/// over `endpoint`: its sealed bytes, their size and sha256 checked.
pub async fn fetch_offered(endpoint: &Endpoint, conversation: &Conversation) -> Result<Vec<u8>, String> {
    let sha = Some(conversation.sha256.as_str()).filter(|s| s.len() == 64).ok_or("conversation: no sha256")?;
    // none: a conversation is never empty, sealed
    let size = Some(conversation.size).filter(|n| *n > 0).ok_or("conversation: no size")?;
    let id = conversation.iroh.parse().ok().ok_or("conversation: no iroh ID")?;
    let mut addr = EndpointAddr::new(id);
    if let Some(relay) = conversation.relay.as_deref() {
        addr = addr.with_relay_url(relay.parse::<RelayUrl>().map_err(|e| format!("conversation: relay {relay}: {e}"))?);
    }
    for a in &conversation.addrs {
        match a.parse::<SocketAddr>() {
            Ok(a) => addr = addr.with_ip_addr(a),
            Err(_) => warn!("move: {a} isn't an address; left out"),
        }
    }
    let within = |what: &'static str| move |_| format!("{what} within {} s", IDLE.as_secs());
    let opts = ConnectOptions::new().with_transport_config(fetching());
    let connecting = tokio::time::timeout(IDLE, endpoint.connect_with_opts(addr, ALPN, opts))
        .await
        .map_err(within("no way to it"))?
        .map_err(|e| format!("reaching it: {e}"))?;
    let conn = tokio::time::timeout(IDLE, connecting)
        .await
        .map_err(within("no way to it"))?
        .map_err(|e| format!("reaching it: {e}"))?;
    let got = take(&conn, sha, size).await;
    match &got {
        Ok(_) => conn.close(VarInt::from_u32(0), b"got it"),
        Err(_) => conn.close(VarInt::from_u32(1), b"not taken"),
    }
    got
}

async fn take(conn: &Connection, sha: &str, size: u64) -> Result<Vec<u8>, String> {
    let within = |what: &'static str| move |_| format!("{what} within {} s", IDLE.as_secs());
    // what the other node said, when it closed the connection on us (not on offer, busy)
    let said = |e: String| match conn.close_reason() {
        Some(ConnectionError::ApplicationClosed(c)) => format!("it says {}", String::from_utf8_lossy(&c.reason)),
        _ => e,
    };
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| said(e.to_string()))?;
    send.write_all(format!("{}\n", json!({"sha256": sha})).as_bytes()).await.map_err(|e| said(e.to_string()))?;
    send.finish().map_err(|e| said(e.to_string()))?;
    let mut bytes = Vec::with_capacity(size.min(64 << 20) as usize);
    let mut part = vec![0u8; PART];
    loop {
        let n = tokio::time::timeout(IDLE, recv.read(&mut part)).await.map_err(within("nothing came"))?;
        match n.map_err(|e| said(e.to_string()))? {
            Some(n) => bytes.extend_from_slice(&part[..n]),
            None => break,
        }
        if bytes.len() as u64 > size {
            return Err(format!("more than the {size} bytes core said"));
        }
    }
    if bytes.len() as u64 != size {
        return Err(format!("{} bytes of {size}", bytes.len()));
    }
    let got = format!("{:x}", Sha256::digest(&bytes));
    if got != sha {
        return Err(format!("its sha256 is {}…, not {}…", &got[..12], &sha[..12]));
    }
    Ok(bytes)
}

/// A fetch's own QUIC: the endpoint's is a terminal's (small windows), too little for a few MB from far away.
fn fetching() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .max_concurrent_bidi_streams(VarInt::from_u32(1))
        .stream_receive_window(VarInt::from_u32(FETCH_STREAM_WINDOW))
        .receive_window(VarInt::from_u32(FETCH_WINDOW))
        .datagram_receive_buffer_size(None)
        .build()
}

/// The sha256 of a sealed file, as it's offered.
pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The offers' folder in the node's state folder.
pub fn dir(state_dir: &Path) -> PathBuf {
    state_dir.join("moves").join("offers")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::irohpaths::{Iroh, Mode};
    use pointman_vault::MachineKey;
    use std::time::Instant;

    async fn endpoint(also: Vec<irohpaths::Also>) -> Iroh {
        let local = Mode::Local(SocketAddr::from(([127, 0, 0, 1], 0)));
        let on: Arc<dyn Fn(crate::direct::Wire, String, Conn, crate::direct::Proto) + Send + Sync> =
            Arc::new(|_, _, _, _| {});
        Iroh::start(&local, iroh::SecretKey::generate(), Arc::default(), on, Arc::new(|| {}), also).await.unwrap()
    }

    /// A transcript as Claude Code writes one: a JSON line a turn, each its own text.
    fn transcript(size: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(size + 512);
        let mut n: u64 = 0x9e3779b97f4a7c15;
        while out.len() < size {
            n ^= n << 13;
            n ^= n >> 7;
            n ^= n << 17;
            let words: Vec<String> = (0..40).map(|i| format!("w{:x}", (n >> (i % 48)) & 0xfff)).collect();
            let line = json!({"type": "assistant", "cwd": "/home/j/Documents/message-board", "uuid": format!("{n:016x}"),
                              "message": {"role": "assistant", "content": [{"type": "text", "text": words.join(" ")}]}});
            out.extend_from_slice(format!("{line}\n").as_bytes());
        }
        out
    }

    /// thread 7940 [9784]: a 12 MB conversation from one node to another on localhost, as job 1 offers it and
    /// job 2 fetches it: sealed (compressed) to D's key, offered by S, fetched by D by its sha256, checked and
    /// opened. Fetched whole, it's offered no more; asked for again, or for anything else, it isn't sent.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_conversation_goes_node_to_node_over_iroh() {
        let dir = std::env::temp_dir().join(format!("pointman-moveoffer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let offers = Offers::new(dir.clone());
        let (s, d) = (endpoint(vec![offers.also()]).await, endpoint(vec![]).await);
        let key = MachineKey::from_bytes([9u8; 32]);
        let text = transcript(12 << 20);

        let t = Instant::now();
        let sealed = pointman_vault::seal_conversation(&text, &key.public_key(), "rtx-render", "fe64a1ca").unwrap();
        let sha = sha256_hex(&sealed);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(offers.file(&sha), &sealed).unwrap();
        offers.offer(&sha, offers.file(&sha), KEPT);
        let sealing = t.elapsed();
        let mut conversation = offer_of(&s.endpoint);
        conversation["sha256"] = json!(sha);
        conversation["size"] = json!(sealed.len());
        assert_eq!(conversation["iroh"], s.id());
        assert!(conversation["addrs"].as_array().is_some_and(|a| !a.is_empty()), "{conversation}");

        let t = Instant::now();
        let got = fetch(&d.endpoint, &conversation).await.unwrap();
        let fetching = t.elapsed();
        let t = Instant::now();
        let opened = pointman_vault::unseal_conversation(&got, &key, "rtx-render", "fe64a1ca").unwrap();
        let opening = t.elapsed();
        assert!(opened == text, "the same conversation");
        eprintln!(
            "12 MB transcript: {} bytes sealed ({:.1}%); seal {sealing:?}, fetch {fetching:?}, open {opening:?}",
            sealed.len(),
            100.0 * sealed.len() as f64 / text.len() as f64
        );

        // fetched whole: no longer offered, its file gone
        let t = Instant::now();
        while offers.file(&sha).exists() && t.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!offers.file(&sha).exists(), "fetched whole, it's no longer kept");
        let again = fetch(&d.endpoint, &conversation).await.unwrap_err();
        assert!(again.contains("not on offer"), "{again}");

        // only what's offered: another sha256 isn't sent, nor more than core said
        let other = b"another".to_vec();
        let other_sha = sha256_hex(&other);
        std::fs::write(offers.file(&other_sha), &other).unwrap();
        offers.offer(&other_sha, offers.file(&other_sha), KEPT);
        let mut wrong = conversation.clone();
        wrong["sha256"] = json!("ab".repeat(32));
        let e = fetch(&d.endpoint, &wrong).await.unwrap_err();
        assert!(e.contains("not on offer"), "{e}");
        let mut short = conversation.clone();
        short["sha256"] = json!(other_sha);
        short["size"] = json!(3);
        let e = fetch(&d.endpoint, &short).await.unwrap_err();
        assert!(e.contains("more than the 3 bytes"), "{e}");
        assert!(offers.file(&other_sha).exists(), "not taken whole, still offered");

        // past CONNECTIONS at once, one's turned away
        let addr = EndpointAddr::new(s.endpoint.id()).with_ip_addr(s.endpoint.bound_sockets()[0]);
        let mut held = Vec::new();
        for _ in 0..CONNECTIONS {
            held.push(d.endpoint.connect(addr.clone(), ALPN).await.unwrap());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut ok = conversation.clone();
        ok["sha256"] = json!(other_sha);
        ok["size"] = json!(other.len());
        let e = fetch(&d.endpoint, &ok).await.unwrap_err();
        assert!(e.contains("busy"), "{e}");
        drop(held);

        // withdrawn when its time's up
        offers.offer(&other_sha, offers.file(&other_sha), Duration::from_millis(50));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!offers.file(&other_sha).exists(), "unfetched in its time, it's gone");
        s.close().await;
        d.close().await;
        std::fs::remove_dir_all(dir).ok();
    }

    /// What a node before this one left on offer goes when one starts.
    #[test]
    fn a_new_node_offers_nothing_left_from_before() {
        let dir = std::env::temp_dir().join(format!("pointman-moveoffer-left-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ab".repeat(32)), b"x").unwrap();
        let _offers = Offers::new(dir.clone());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).ok();
    }
}
