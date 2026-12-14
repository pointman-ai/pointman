//! A pane's path away from home, over iroh (docs/dev/terminals.md, "Direct paths" 3; video.md and call.md; Swift's
//! IrohPaths, IrohHome and IrohLink in Support/TerminalDirect.swift): a QUIC stream to the node by its endpoint id,
//! direct when the two networks allow and through its relay when they don't.
//!
//! - **The endpoint:** one for the app, made the first time a pane's node names its iroh id. Its key is made first and
//!   its id registered with core as this device (`RegisterRelays`), which answers our relays: a relay lets through only
//!   the ids core has. Only then is it bound, on those relays only (iroh's Minimal preset: no n0 relays, no address
//!   lookup). A dial that finds the registration 6 h old registers again; a list that changed binds a new endpoint,
//!   and paths on the old one keep it until they end. No relays listed: iroh isn't tried.
//! - **A path:** a bidirectional stream under the kind's ALPN. The app writes an empty line first (the node only sees a
//!   stream once something's written on it), then the attach's lines as on the listener. The node writes lines up to
//!   and including its `*_attached`, then frames: a 4-byte big-endian length, then the bytes; an empty one answers a
//!   ping. A call's frames go up the same way and its ping is an empty frame; a video pane writes lines throughout,
//!   its ping `{"t": "ping"}`.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use iroh::endpoint::{Connection, RecvStream, SendStream, presets};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMap, RelayMode, RelayUrl, SecretKey};
use pointman_client::Client;
use serde_json::{Value, json};

use crate::call_path::{CallPath, DialFailed, Got, WRITE_WITHIN};
use crate::locks::Mutex;
use crate::video::{CALL, Kind};

/// how often the endpoint's id is registered again (core lets it through for 7 days after)
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// the longest line the node may send before its frames
const MOST_LINE: usize = 2 << 20;

/// Registers the endpoint's id with core as this device, and answers our relays' URLs.
pub(crate) type Register = Box<dyn Fn(&str) -> Result<Vec<String>, String> + Send + Sync>;

/// The app's endpoint over its life (Swift's IrohHome).
pub(crate) struct Home {
    register: Option<Register>,
    key: SecretKey,
    /// when it was registered last, and the relays core answered
    registered: Option<(Instant, Vec<String>)>,
    bound: Option<(Endpoint, Vec<String>)>,
}

/// iroh's runtime: the paths' threads block on it.
fn rt() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread().worker_threads(1).thread_name("live-iroh").enable_all().build().expect("a tokio runtime")
    })
}

/// `f` on iroh's runtime, by `wait`: None when it took longer.
fn within<T>(wait: Duration, f: impl Future<Output = T>) -> Option<T> {
    rt().block_on(async { tokio::time::timeout(wait, f).await.ok() })
}

fn home() -> &'static Mutex<Home> {
    static HOME: OnceLock<Mutex<Home>> = OnceLock::new();
    HOME.get_or_init(|| Mutex::new(Home::new(None)))
}

/// The endpoint registers through this board's client, as this device (LiveBoard sets it as it opens).
pub(crate) fn registering(client: &Client) {
    let client = client.clone();
    let mut h = home().lock().unwrap();
    h.registered = None;
    h.register = Some(Box::new(move |id| {
        let got: Value = futures::executor::block_on(client.call("RegisterRelays", &json!({"endpointId": id}))).map_err(|e| e.to_string())?;
        Ok(got["relays"].as_array().into_iter().flatten().filter_map(|r| r["url"].as_str()).map(String::from).collect())
    }));
}

impl Home {
    fn new(register: Option<Register>) -> Home {
        Home { register, key: SecretKey::generate(), registered: None, bound: None }
    }

    /// The endpoint, registered (again when it's due) and bound on our relays.
    fn ready(&mut self) -> Result<Endpoint, String> {
        if self.registered.as_ref().is_none_or(|(at, _)| at.elapsed() >= EVERY) {
            let register = self.register.as_ref().ok_or("sign in to a board to use its relays")?;
            let mut urls: Vec<String> = vec![];
            for u in register(&self.key.public().to_string())? {
                if u.starts_with("https://") && !urls.contains(&u) {
                    urls.push(u);
                }
            }
            self.registered = Some((Instant::now(), urls));
        }
        let relays = self.registered.as_ref().map(|(_, r)| r.clone()).unwrap_or_default();
        if let Some((endpoint, had)) = &self.bound
            && *had == relays
            && !endpoint.is_closed()
        {
            return Ok(endpoint.clone());
        }
        if relays.is_empty() {
            return Err("this board lists no relays, so a machine is reached only on its own network".into());
        }
        let map: RelayMap = relays.iter().filter_map(|u| u.parse::<RelayUrl>().ok()).collect();
        let builder = Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Custom(map)).secret_key(self.key.clone());
        // iroh's test relay has a certificate of its own
        #[cfg(test)]
        let builder = builder.ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify());
        let endpoint = rt().block_on(builder.bind()).map_err(|e| format!("iroh: {e}"))?;
        self.bound = Some((endpoint.clone(), relays));
        Ok(endpoint)
    }
}

/// A path to `node` (through `relay` when it named one) for a `kind` of pane, open and ready for the attach.
pub(crate) fn dial(node: &str, relay: Option<&str>, kind: &'static Kind, within: Duration) -> Result<Box<dyn CallPath>, DialFailed> {
    let endpoint = home().lock().unwrap().ready().map_err(DialFailed::Because)?;
    Ok(Box::new(open(endpoint, node, relay, kind, within)?))
}

fn open(endpoint: Endpoint, node: &str, relay: Option<&str>, kind: &'static Kind, wait: Duration) -> Result<IrohPath, DialFailed> {
    let id: EndpointId = node.parse().map_err(|_| DialFailed::Because("not an iroh id".into()))?;
    let addr = match relay.and_then(|r| r.parse::<RelayUrl>().ok()) {
        Some(r) => EndpointAddr::new(id).with_relay_url(r),
        None => EndpointAddr::new(id),
    };
    let opened = within(wait, async {
        let conn = endpoint.connect(addr, kind.alpn).await.map_err(|e| e.to_string())?;
        let (mut send, recv) = conn.open_bi().await.map_err(|e| e.to_string())?;
        send.write_all(b"\n").await.map_err(|e| e.to_string())?;
        Ok::<_, String>((conn, send, recv))
    });
    let (conn, send, recv) = opened.ok_or(DialFailed::Late)?.map_err(DialFailed::Because)?;
    Ok(IrohPath { _endpoint: endpoint, conn, send, recv, buf: vec![], framed: false, kind })
}

/// One pane's stream to its node.
pub(crate) struct IrohPath {
    /// the endpoint it's on, kept while it's open (a newer one may be bound meanwhile)
    _endpoint: Endpoint,
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    /// what's come and isn't a whole line or frame yet
    buf: Vec<u8>,
    /// past the node's `*_attached`: frames from here on
    framed: bool,
    kind: &'static Kind,
}

impl IrohPath {
    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        within(WRITE_WITHIN, self.send.write_all(bytes)).ok_or("a write stalled")?.map_err(|e| e.to_string())
    }

    /// A whole line, or after the attach a whole frame, from what's come.
    fn take(&mut self) -> Result<Option<Got>, String> {
        if !self.framed {
            let Some(end) = self.buf.iter().position(|&b| b == b'\n') else {
                return if self.buf.len() > MOST_LINE { Err("no line in 2 MiB".into()) } else { Ok(None) };
            };
            let line: Vec<u8> = self.buf.drain(..=end).collect();
            let text = String::from_utf8_lossy(&line[..end]).trim().to_string();
            if text.is_empty() {
                return Ok(Some(Got::Heard));
            }
            self.framed = serde_json::from_str::<Value>(&text).is_ok_and(|v| v["t"] == self.kind.attached);
            return Ok(Some(Got::Text(text)));
        }
        let Some(len) = self.buf.get(..4) else { return Ok(None) };
        let n = u32::from_be_bytes(len.try_into().expect("4 bytes")) as usize;
        if n > self.kind.most {
            return Err("a frame over its most".into());
        }
        if self.buf.len() < 4 + n {
            return Ok(None);
        }
        Ok(Some(Got::Frame(self.buf.drain(..4 + n).skip(4).collect())))
    }
}

impl CallPath for IrohPath {
    fn send_line(&mut self, line: &str) -> Result<(), String> {
        self.write(format!("{line}\n").as_bytes())
    }

    fn send(&mut self, frame: &[u8]) -> Result<(), String> {
        self.write(&[&(frame.len() as u32).to_be_bytes()[..], frame].concat())
    }

    fn receive(&mut self, wait: Duration) -> Result<Got, String> {
        let end = Instant::now() + wait;
        loop {
            if let Some(got) = self.take()? {
                return Ok(got);
            }
            match within(end.saturating_duration_since(Instant::now()), self.recv.read_chunk(64 << 10)) {
                None => return Ok(Got::Nothing),
                Some(Ok(Some(chunk))) => self.buf.extend_from_slice(&chunk),
                Some(Ok(None)) => return Err("the node closed it".into()),
                Some(Err(e)) => return Err(e.to_string()),
            }
        }
    }

    fn ping(&mut self) -> Result<(), String> {
        if self.kind.route == CALL.route { self.send(&[]) } else { self.send_line(r#"{"t": "ping"}"#) }
    }

    /// iroh's selected path is a relay's, or it hasn't picked one yet
    fn relayed(&self) -> bool {
        self.conn.paths().iter().find(|p| p.is_selected()).is_none_or(|p| p.is_relay())
    }

    fn close(&mut self) {
        self.conn.close(0u32.into(), b"");
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as B64;

    use super::*;
    use crate::call_path::tests::{KEY, counting};
    use crate::call_path::{AttachFailed, attach};
    use crate::video::{self, VIDEO};

    /// The next line the app wrote, skipping its empty first one.
    async fn line(recv: &mut RecvStream, buf: &mut Vec<u8>) -> Value {
        loop {
            if let Some(end) = buf.iter().position(|&b| b == b'\n') {
                let l: Vec<u8> = buf.drain(..=end).collect();
                if end > 0 {
                    return serde_json::from_slice(&l[..end]).unwrap();
                }
                continue;
            }
            buf.extend_from_slice(&recv.read_chunk(1 << 16).await.unwrap().unwrap());
        }
    }

    /// A node behind iroh's local relay, as irohpaths.rs serves: each stream's attach for its ALPN's kind, then one
    /// frame, then the empty frame for the app's ping (a video pane's line, a call's empty frame).
    async fn node(relay: RelayMap) -> Endpoint {
        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Custom(relay))
            .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
            .alpns(vec![VIDEO.alpn.to_vec(), CALL.alpn.to_vec()])
            .bind()
            .await
            .unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(5), endpoint.online()).await;
        let ep = endpoint.clone();
        tokio::spawn(async move {
            while let Some(incoming) = ep.accept().await {
                tokio::spawn(async move {
                    let conn = incoming.await.unwrap();
                    let kind = if conn.alpn() == VIDEO.alpn { &VIDEO } else { &CALL };
                    let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                    let mut buf = vec![];
                    let challenge = counting(0x40);
                    let ak = video::attach_key(&KEY, kind);
                    send.write_all(format!("{}\n", json!({"t": "hello", "v": 1, "challenge": B64.encode(challenge)})).as_bytes()).await.unwrap();
                    let attach = line(&mut recv, &mut buf).await;
                    if attach["t"] != kind.attach || attach["proof"].as_str() != Some(video::proof("app", &challenge, "pane_40", &ak).as_str()) {
                        return conn.close(0u32.into(), b"");
                    }
                    let theirs = B64.decode(attach["challenge"].as_str().unwrap()).unwrap();
                    let attached = json!({"t": kind.attached, "id": "pane_40", "proof": video::proof("node", &theirs, "pane_40", &ak)});
                    send.write_all(format!("{attached}\n").as_bytes()).await.unwrap();
                    send.write_all(&[0, 0, 0, 3, 1, 2, 3]).await.unwrap();
                    let ping: &[u8] = if kind == &CALL { &[0, 0, 0, 0] } else { b"{\"t\": \"ping\"}\n" };
                    let mut got = vec![0u8; ping.len()];
                    recv.read_exact(&mut got).await.unwrap();
                    assert_eq!(got, ping, "the app's ping, as its kind sends it");
                    send.write_all(&[0, 0, 0, 0]).await.unwrap();
                    tokio::time::sleep(Duration::from_secs(5)).await;
                });
            }
        });
        endpoint
    }

    fn next(path: &mut IrohPath) -> Got {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            match path.receive(Duration::from_millis(100)).unwrap() {
                Got::Nothing | Got::Heard if Instant::now() < end => {}
                g => return g,
            }
        }
    }

    /// A video pane's path and a call's, to a node on another network (here: reached only through the relay): the
    /// endpoint registers first and binds on the relays core answered, each path attaches under its own ALPN and
    /// names, reads the node's length-prefixed frame and pings as its kind does. A wrong key is turned away.
    #[test]
    fn a_video_and_a_call_attach_over_iroh_through_the_relay() {
        let (map, url, _relay) = rt().block_on(iroh::test_utils::run_relay_server()).unwrap();
        let node = rt().block_on(node(map));
        let asked = std::sync::Arc::new(Mutex::new(vec![]));
        let (u, a) = (url.to_string(), asked.clone());
        let mut home = Home::new(Some(Box::new(move |id: &str| {
            a.lock().unwrap().push(id.to_string());
            Ok(vec![u.clone(), "http://not-ours".into()])
        })));
        let endpoint = home.ready().unwrap();
        assert_eq!(*asked.lock().unwrap(), [endpoint.id().to_string()], "registered once, as its own id, before it binds");
        assert_eq!(home.ready().unwrap().id(), endpoint.id(), "the same endpoint, not registered again");
        assert_eq!(asked.lock().unwrap().len(), 1);

        for kind in [&VIDEO, &CALL] {
            let mut path = open(endpoint.clone(), &node.id().to_string(), Some(&url.to_string()), kind, Duration::from_secs(10)).unwrap();
            attach(&mut path, kind, "pane_40", &KEY, Instant::now() + Duration::from_secs(10)).unwrap();
            assert_eq!(next(&mut path), Got::Frame(vec![1, 2, 3]), "{}: a 4-byte length, then the bytes", kind.route);
            path.ping().unwrap();
            assert_eq!(next(&mut path), Got::Frame(vec![]), "{}: the node's answer to the ping", kind.route);
            path.close();
        }

        let mut other = KEY;
        other[3] ^= 1;
        let mut path = open(endpoint, &node.id().to_string(), Some(&url.to_string()), &VIDEO, Duration::from_secs(10)).unwrap();
        let refused = attach(&mut path, &VIDEO, "pane_40", &other, Instant::now() + Duration::from_secs(10));
        assert!(matches!(refused, Err(AttachFailed::Closed(_) | AttachFailed::Refused)), "{refused:?}");
        assert_eq!(
            Home::new(Some(Box::new(|_: &str| Ok(vec![])))).ready().err().as_deref(),
            Some("this board lists no relays, so a machine is reached only on its own network")
        );
    }
}
