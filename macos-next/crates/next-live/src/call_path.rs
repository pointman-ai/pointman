//! A call pane's direct paths (docs/dev/call.md, "On the direct paths"; Swift's Support/TerminalDirect.swift TermAttach,
//! and Panes/PaneCall.swift's CallSocket): where the app finds the node that runs the call, and how one path carries it.
//!
//! - **A path** is the [`CallPath`] trait: lines for the attach, then sealed frames both ways, and a ping. A [`Dial`]
//!   opens one to a [`Place`]. WebSocket is the first kind ([`WsDial`]): `ws://<addr>:<port>/call`, one binary message
//!   a frame, its own ping. iroh's beside it (iroh_path.rs: lines, then a 4-byte length and the bytes, ALPN per kind),
//!   and nothing above this file sees which: the feed (call_feed.rs), the sound (call_sound.rs) and a video pane
//!   (video.rs) only ever see a `CallPath`.
//! - **Attaching** is a video pane's handshake under the call's names (video.rs's helpers, kind [`CALL`]): the node's
//!   hello and challenge, this app's `call_attach` with its own challenge and an HMAC-SHA256 proof under the attach key
//!   (HKDF of the pane's key, info `pointman-call-attach-v1`), and the node's `call_attached` proving the same of ours.
//!   Nothing is read from a path before its proof checks.
//! - **The race:** this Mac's listener first, for 1 s, when the call's node is on this Mac (one of its addresses is
//!   this Mac's, or it named none); then every address it named together, 3 s each, and iroh, 8 s. The first that attaches is kept
//!   and the rest let go. Each place that didn't attach says why ("192.168.1.20: no answer in 3 s"), for the call's
//!   line while there's no path.

use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, SendError, channel};
use std::time::{Duration, Instant};

use next_board::call_room::Direct;
use rand_core::{OsRng, RngCore};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::video;

/// the biggest message a call's path takes: a share frame (call_feed.rs's `MOST_SHARE`) and room to spare
pub(crate) const MOST_MESSAGE: usize = (256 << 10) + 64;
/// how long a write may stall before the path counts as gone
pub(crate) const WRITE_WITHIN: Duration = Duration::from_secs(2);
/// how long an attach's read waits before it looks at its deadline again
const ATTACH_TICK: Duration = Duration::from_millis(50);

/// What a path brought.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Got {
    /// a line: the attach's, or (after it) text a call's node never sends
    Text(String),
    /// a frame: sealed, or empty (iroh's answer to a ping)
    Frame(Vec<u8>),
    /// something that isn't for the call but says the path is alive (a ping, a pong)
    Heard,
    /// nothing in the time given
    Nothing,
}

/// One way to a call's node, dialed: the attach's lines, then sealed frames both ways.
pub(crate) trait CallPath: Send {
    /// one line of the attach (JSON, as text)
    fn send_line(&mut self, line: &str) -> Result<(), String>;
    /// one sealed frame
    fn send(&mut self, frame: &[u8]) -> Result<(), String>;
    /// what came, waiting at most `wait`; an error when the path ended
    fn receive(&mut self, wait: Duration) -> Result<Got, String>;
    /// the path's ping: a WebSocket ping, or iroh's empty frame
    fn ping(&mut self) -> Result<(), String>;
    /// through a relay (iroh's), not straight to the node
    fn relayed(&self) -> bool {
        false
    }
    fn close(&mut self);
}

/// How a place is reached, for the call's line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Via {
    ThisMac,
    Home,
    Relayed,
}

/// Where a path goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum To {
    /// `ws://<addr>:<port>/call`
    Ws(String),
    /// iroh: the node's endpoint id and its relay
    Iroh { node: String, relay: Option<String> },
}

/// Somewhere to try: what it's called in a reason, where it goes, how it's reached, how long it has to open and
/// attach, and whose path it is (a call's, a video pane's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub label: String,
    pub to: To,
    pub via: Via,
    pub within: Duration,
    pub kind: &'static video::Kind,
}

/// Why a dial failed: by its deadline, or in a few words.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DialFailed {
    Late,
    Because(String),
}

/// Opens paths. The app's is [`WsDial`]; tests have their own.
pub(crate) trait Dial: Send + Sync {
    /// A path to `place`, connected (not attached), within `place.within`.
    fn dial(&self, place: &Place) -> Result<Box<dyn CallPath>, DialFailed>;
    /// whether it reaches iroh's places
    fn iroh(&self) -> bool {
        false
    }
}

/// The time left until `end`, never nothing (a socket's timeout can't be 0).
fn left(end: Instant) -> Duration {
    end.saturating_duration_since(Instant::now()).max(Duration::from_millis(1))
}

/// "no answer in 3 s", "no answer in 150 ms"
pub(crate) fn no_answer(within: Duration) -> String {
    let ms = within.as_millis();
    if ms.is_multiple_of(1000) { format!("no answer in {} s", ms / 1000) } else { format!("no answer in {ms} ms") }
}

/// An I/O error in a few words: the system's, without its code.
fn words(e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::ConnectionRefused => "refused".into(),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted => "the connection was dropped".into(),
        ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable => "not reachable from here".into(),
        ErrorKind::AddrNotAvailable => "not an address here".into(),
        _ => {
            let s = e.to_string();
            s.split(" (os error").next().unwrap_or(&s).to_string()
        }
    }
}

fn late(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)
}

// ---- the WebSocket kind

type Socket = tungstenite::WebSocket<TcpStream>;

/// A call's path on the node's listener: binary messages after the attach, the WebSocket's own pings.
pub(crate) struct WsPath {
    ws: Socket,
    /// the read timeout set now, so it's set only when it changes
    waiting: Option<Duration>,
}

impl CallPath for WsPath {
    fn send_line(&mut self, line: &str) -> Result<(), String> {
        self.ws.send(tungstenite::Message::text(line)).map_err(|e| e.to_string())
    }

    fn send(&mut self, frame: &[u8]) -> Result<(), String> {
        self.ws.send(tungstenite::Message::binary(frame.to_vec())).map_err(|e| e.to_string())
    }

    fn receive(&mut self, wait: Duration) -> Result<Got, String> {
        use tungstenite::{Error, Message};
        let wait = wait.max(Duration::from_millis(1));
        if self.waiting != Some(wait) {
            self.ws.get_ref().set_read_timeout(Some(wait)).map_err(|e| e.to_string())?;
            self.waiting = Some(wait);
        }
        match self.ws.read() {
            Ok(Message::Text(t)) => Ok(Got::Text(t.to_string())),
            Ok(Message::Binary(b)) => Ok(Got::Frame(b.to_vec())),
            Ok(Message::Close(_)) => Err("the node closed it".into()),
            Ok(_) => Ok(Got::Heard),
            Err(Error::Io(e)) if late(&e) => Ok(Got::Nothing),
            Err(e) => Err(e.to_string()),
        }
    }

    fn ping(&mut self) -> Result<(), String> {
        self.ws.send(tungstenite::Message::Ping(Default::default())).map_err(|e| e.to_string())
    }

    fn close(&mut self) {
        let _ = self.ws.close(None);
        let _ = self.ws.flush();
    }
}

/// The app's dialer: WebSocket, and iroh (iroh_path.rs).
pub(crate) struct WsDial;

impl Dial for WsDial {
    fn iroh(&self) -> bool {
        true
    }

    fn dial(&self, place: &Place) -> Result<Box<dyn CallPath>, DialFailed> {
        let url = match &place.to {
            To::Ws(url) => url,
            To::Iroh { node, relay } => return crate::iroh_path::dial(node, relay.as_deref(), place.kind, place.within),
        };
        let end = Instant::now() + place.within;
        let host = url.strip_prefix("ws://").and_then(|r| r.split('/').next()).ok_or_else(|| DialFailed::Because("not a ws URL".into()))?;
        let addr: SocketAddr = host
            .to_socket_addrs()
            .map_err(|e| DialFailed::Because(words(&e)))?
            .next()
            .ok_or_else(|| DialFailed::Because("no address".into()))?;
        let stream = TcpStream::connect_timeout(&addr, left(end)).map_err(|e| if late(&e) { DialFailed::Late } else { DialFailed::Because(words(&e)) })?;
        stream.set_nodelay(true).ok();
        stream.set_read_timeout(Some(left(end))).map_err(|e| DialFailed::Because(words(&e)))?;
        stream.set_write_timeout(Some(WRITE_WITHIN)).map_err(|e| DialFailed::Because(words(&e)))?;
        let most = place.kind.most;
        let config = tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(most)).max_frame_size(Some(most));
        match tungstenite::client::client_with_config(url.as_str(), stream, Some(config)) {
            Ok((ws, _)) => Ok(Box::new(WsPath { ws, waiting: None })),
            Err(tungstenite::HandshakeError::Interrupted(_)) => Err(DialFailed::Late),
            Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Io(e))) if late(&e) => Err(DialFailed::Late),
            Err(tungstenite::HandshakeError::Failure(e)) => Err(DialFailed::Because(e.to_string())),
        }
    }
}

// ---- the attach

/// Why an attach didn't take.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AttachFailed {
    /// its deadline passed
    Late,
    /// the node turned it away: no hello, or a proof that doesn't check
    Refused,
    /// the path ended on the way, and why
    Closed(String),
}

/// The next line on a path before `end`, as JSON. A binary message before the attach isn't a call's node.
fn line(path: &mut dyn CallPath, end: Instant) -> Result<Value, AttachFailed> {
    loop {
        if Instant::now() >= end {
            return Err(AttachFailed::Late);
        }
        match path.receive(left(end).min(ATTACH_TICK)).map_err(AttachFailed::Closed)? {
            Got::Text(t) => return serde_json::from_str(&t).map_err(|_| AttachFailed::Refused),
            Got::Frame(_) => return Err(AttachFailed::Refused),
            Got::Heard | Got::Nothing => {}
        }
    }
}

/// The attach on a path just dialed, by `end`: the node's hello, this app's `call_attach` (`video_attach`), the node's
/// `call_attached` with its proof, which is checked before anything is taken from the path. `key` is the pane's.
pub(crate) fn attach(path: &mut dyn CallPath, kind: &video::Kind, id: &str, key: &[u8; 32], end: Instant) -> Result<(), AttachFailed> {
    let ak = video::attach_key(key, kind);
    let theirs = video::hello_challenge(&line(path, end)?).ok_or(AttachFailed::Refused)?;
    let mut mine = [0u8; 16];
    OsRng.fill_bytes(&mut mine);
    path.send_line(&video::attach_line(kind, id, &mine, &theirs, &ak)).map_err(AttachFailed::Closed)?;
    if video::node_proves(kind, &line(path, end)?, id, &mine, &ak) { Ok(()) } else { Err(AttachFailed::Refused) }
}

/// One place: dialed and attached in its time, or why not, in Swift's words (TermAttach.failed).
fn try_place(dial: &dyn Dial, place: &Place, id: &str, key: &[u8; 32]) -> Result<Box<dyn CallPath>, String> {
    let end = Instant::now() + place.within;
    let mut path = match dial.dial(place) {
        Ok(p) => p,
        Err(DialFailed::Late) => return Err(no_answer(place.within)),
        Err(DialFailed::Because(_)) if Instant::now() >= end => return Err(no_answer(place.within)),
        Err(DialFailed::Because(why)) => return Err(format!("couldn't connect: {why}")),
    };
    match attach(&mut *path, place.kind, id, key, end) {
        Ok(()) => Ok(path),
        Err(e) => {
            path.close();
            Err(match e {
                AttachFailed::Late => no_answer(place.within),
                AttachFailed::Refused => "turned away at the attach".into(),
                AttachFailed::Closed(why) => format!("closed at the attach: {why}"),
            })
        }
    }
}

/// Tries every place at once and keeps the first that attaches; the others are closed as they come. None when none
/// did within its time; `why` hears each that didn't, and why. A place that attaches after its own deadline is closed.
pub(crate) fn first(places: &[Place], dial: &Arc<dyn Dial>, id: &str, key: &[u8; 32], why: &mut Vec<String>) -> Option<(Box<dyn CallPath>, Via)> {
    if places.is_empty() {
        return None;
    }
    let start = Instant::now();
    let (tx, rx) = channel::<(usize, Result<Box<dyn CallPath>, String>)>();
    let mut pending: Vec<usize> = vec![];
    for (i, place) in places.iter().enumerate() {
        let (tx, dial, place, id, key) = (tx.clone(), dial.clone(), place.clone(), id.to_string(), Zeroizing::new(*key));
        let spawned = std::thread::Builder::new().name("live-call-try".into()).spawn(move || {
            let got = try_place(&*dial, &place, &id, &key);
            // nobody's waiting any more: given up on
            if let Err(SendError((_, Ok(mut path)))) = tx.send((i, got)) {
                path.close();
            }
        });
        match spawned {
            Ok(_) => pending.push(i),
            Err(e) => why.push(format!("{}: {e}", places[i].label)),
        }
    }
    drop(tx);
    while let Some(next) = pending.iter().map(|&i| start + places[i].within).min() {
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok((i, Ok(path))) if pending.contains(&i) => {
                // the rest: closed as they come
                let _ = std::thread::Builder::new().name("live-call-tried".into()).spawn(move || {
                    for (_, got) in rx {
                        if let Ok(mut p) = got {
                            p.close();
                        }
                    }
                });
                return Some((path, places[i].via));
            }
            Ok((_, Ok(mut given_up))) => given_up.close(),
            Ok((i, Err(w))) => {
                if let Some(at) = pending.iter().position(|&p| p == i) {
                    pending.remove(at);
                    why.push(format!("{}: {w}", places[i].label));
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                pending.retain(|&i| {
                    let gone = now >= start + places[i].within;
                    if gone {
                        why.push(format!("{}: {}", places[i].label, no_answer(places[i].within)));
                    }
                    !gone
                });
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    None
}

/// What a call's `direct` says to try, when it says somewhere this app can use: its listener's port (with up to 8 of
/// the machine's addresses, each at most 64 characters), or iroh's id. None for neither, or a port that isn't one.
pub(crate) fn usable(d: &Direct) -> Option<Direct> {
    let port = d.port.filter(|p| *p > 0);
    let iroh = d.iroh.clone().filter(|i| !i.is_empty());
    if port.is_none() && iroh.is_none() {
        return None;
    }
    let addrs = if port.is_some() { d.addrs.iter().filter(|a| a.len() <= 64).take(8).cloned().collect() } else { vec![] };
    Some(Direct { port, addrs, iroh, relay: d.relay.clone() })
}

/// Why there's nowhere to try, when `usable` finds nothing (Swift's words, callprobe 21260 [22076]).
pub(crate) fn nowhere(d: &Direct) -> &'static str {
    if *d == Direct::default() { "the node sent no address" } else { "the node sent no address this app can use" }
}

/// The places to try, in Swift's order and times (TermAttach.race): this Mac's listener for 1 s when the call's node is
/// on this Mac (`this_mac`: one of its addresses is this Mac's), then the machine's addresses together, 3 s each, and
/// iroh's (8 s: a relay takes a moment) when the dialer reaches it. Tests give shorter times.
pub(crate) fn places(d: &Direct, this_mac: bool, iroh: bool, kind: &'static video::Kind, times: &PlaceTimes) -> (Option<Place>, Vec<Place>) {
    let listener = video::Direct { port: d.port, addrs: d.addrs.clone() };
    let here = listener.tries(this_mac, kind).0.map(|(label, url)| Place { label, to: To::Ws(url), via: Via::ThisMac, within: times.this_mac, kind });
    let mut rest: Vec<Place> = d
        .addrs
        .iter()
        .filter_map(|a| listener.url(a, kind).map(|url| Place { label: a.clone(), to: To::Ws(url), via: Via::Home, within: times.home, kind }))
        .collect();
    if let (true, Some(node)) = (iroh, d.iroh.clone()) {
        rest.push(Place { label: "iroh".into(), to: To::Iroh { node, relay: d.relay.clone() }, via: Via::Relayed, within: times.iroh, kind });
    }
    (here, rest)
}

/// How long each kind of place gets.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaceTimes {
    pub this_mac: Duration,
    pub home: Duration,
    pub iroh: Duration,
}

impl Default for PlaceTimes {
    fn default() -> PlaceTimes {
        PlaceTimes { this_mac: Duration::from_secs(1), home: Duration::from_secs(3), iroh: Duration::from_secs(8) }
    }
}

/// The path that won the race, and how it went.
pub(crate) type Won = (Box<dyn CallPath>, Via);

/// The race (TermAttach.race): this Mac's listener first, then every other place together. The path that attached and
/// how, or None, with each place's reason.
pub(crate) fn race(
    d: &Direct,
    this_mac: bool,
    dial: &Arc<dyn Dial>,
    kind: &'static video::Kind,
    id: &str,
    key: &[u8; 32],
    times: &PlaceTimes,
) -> (Option<Won>, Vec<String>) {
    let mut why = vec![];
    let (here, rest) = places(d, this_mac, dial.iroh(), kind, times);
    if let Some(here) = here
        && let Some(won) = first(std::slice::from_ref(&here), dial, id, key, &mut why)
    {
        return (Some(won), vec![]);
    }
    if let Some(won) = first(&rest, dial, id, key, &mut why) {
        return (Some(won), vec![]);
    }
    if d.iroh.is_some() && !dial.iroh() {
        why.push("iroh: not built in".into());
    }
    (None, why)
}

/// Whether `addr` is one of this Mac's own addresses: a UDP socket "connected" to it (nothing is sent) takes it as its
/// own address then. Loopback is this Mac's.
pub(crate) fn this_macs(addr: &str) -> bool {
    let Ok(ip) = addr.parse::<IpAddr>() else { return false };
    if ip.is_loopback() {
        return true;
    }
    let Ok(s) = UdpSocket::bind(if ip.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }) else { return false };
    s.connect(SocketAddr::new(ip, 9)).is_ok() && s.local_addr().is_ok_and(|l| l.ip() == ip)
}

/// Again after 1, 2 and 4 s, then every 5 s (Swift's tryAgain): `tries` counts from 1; `unit` is a second, shorter in
/// tests.
pub(crate) fn backoff(tries: u32, unit: Duration) -> Duration {
    unit * (1u32 << tries.saturating_sub(1).min(3)).min(5)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::net::TcpListener;
    use std::sync::Mutex;

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as B64;
    use serde_json::json;

    use super::*;
    use crate::video::CALL;

    pub(crate) const KEY: [u8; 32] = {
        let mut k = [0u8; 32];
        let mut i = 0;
        while i < 32 {
            k[i] = i as u8;
            i += 1;
        }
        k
    };

    pub(crate) fn counting(from: u8) -> [u8; 16] {
        std::array::from_fn(|i| from + i as u8)
    }

    pub(crate) fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// call.md's known answers: the attach key for key bytes 0…31, and pane_40's proofs with the node's challenge
    /// 16…31 and the app's 32…47; the call's own route and names.
    #[test]
    fn the_attach_is_a_calls_own_as_call_mds_known_answers_say() {
        let ak = video::attach_key(&KEY, &CALL);
        assert_eq!(hex(ak.as_slice()), "96bef9e77af871a7cb77daa58d61d4c032354a1457091b97edfda9efef8f966f");
        assert_ne!(ak.as_slice(), video::attach_key(&KEY, &video::VIDEO).as_slice(), "never a video pane's");
        assert_eq!(video::proof("app", &counting(16), "pane_40", &ak), "wjmufAO6WwD0lOCj1Hf0/p1mXSs9BjkIWZqplZtqraE=");
        let node = json!({"t": "call_attached", "id": "pane_40", "proof": "DaiTjarawpD4hMuVvm9ZM7JUP0+brhIsO5xnbtlo3WM="});
        assert!(video::node_proves(&CALL, &node, "pane_40", &counting(32), &ak));
        let as_video = json!({"t": "video_attached", "id": "pane_40", "proof": "DaiTjarawpD4hMuVvm9ZM7JUP0+brhIsO5xnbtlo3WM="});
        assert!(!video::node_proves(&CALL, &as_video, "pane_40", &counting(32), &ak), "a video pane's answer isn't a call's");
        let line: Value = serde_json::from_str(&video::attach_line(&CALL, "pane_40", &counting(32), &counting(16), &ak)).unwrap();
        assert_eq!(line["t"], "call_attach");
        assert_eq!(line["proof"], "wjmufAO6WwD0lOCj1Hf0/p1mXSs9BjkIWZqplZtqraE=");
        assert_eq!(line["challenge"], B64.encode(counting(32)));
    }

    #[test]
    fn this_mac_first_then_every_address_with_its_own_time() {
        let d = Direct { port: Some(7744), addrs: vec!["192.168.1.20".into(), "fd7a::1".into(), "host.local".into()], iroh: Some("n1".into()), relay: None };
        let t = PlaceTimes::default();
        let (here, rest) = places(&d, true, false, &CALL, &t);
        assert_eq!(here, Some(Place { label: "this Mac".into(), to: To::Ws("ws://127.0.0.1:7744/call".into()), via: Via::ThisMac, within: Duration::from_secs(1), kind: &CALL }));
        assert_eq!(rest.iter().map(|p| (p.label.as_str(), p.to.clone(), p.within)).collect::<Vec<_>>(), [
            ("192.168.1.20", To::Ws("ws://192.168.1.20:7744/call".into()), Duration::from_secs(3)),
            ("fd7a::1", To::Ws("ws://[fd7a::1]:7744/call".into()), Duration::from_secs(3)),
        ], "no host names, and no iroh where the dialer has none");
        assert_eq!(places(&d, false, false, &CALL, &t).0, None, "another machine's: not this Mac's own node");
        assert_eq!(places(&d, false, true, &CALL, &t).1.last().map(|p| (p.label.as_str(), p.via, p.within)), Some(("iroh", Via::Relayed, Duration::from_secs(8))));
        assert_eq!(usable(&Direct::default()), None);
        assert_eq!(nowhere(&Direct::default()), "the node sent no address");
        assert_eq!(usable(&Direct { port: Some(0), addrs: vec!["10.0.0.1".into()], ..Default::default() }), None);
        assert_eq!(nowhere(&Direct { port: Some(0), ..Default::default() }), "the node sent no address this app can use");
        let only_iroh = usable(&Direct { port: None, addrs: vec!["10.0.0.1".into()], iroh: Some("n1".into()), relay: None }).unwrap();
        assert!(only_iroh.addrs.is_empty(), "no listener: its addresses aren't tried");
        let many = usable(&Direct { port: Some(1), addrs: (0..12).map(|i| format!("10.0.0.{i}")).chain(["1".repeat(65)]).collect(), ..Default::default() }).unwrap();
        assert_eq!(many.addrs.len(), 8, "at most 8");
        assert!(this_macs("127.0.0.1") && this_macs("::1"));
        assert!(!this_macs("host.local") && !this_macs(""));
    }

    #[test]
    fn again_after_1_2_and_4_s_then_every_5() {
        let s = Duration::from_secs(1);
        assert_eq!((1..=6).map(|n| backoff(n, s).as_secs()).collect::<Vec<_>>(), [1, 2, 4, 5, 5, 5]);
        assert_eq!(no_answer(Duration::from_secs(3)), "no answer in 3 s");
        assert_eq!(no_answer(Duration::from_millis(150)), "no answer in 150 ms");
    }

    // ---- fakes

    /// A path that gives what it's handed and keeps what it's sent.
    pub(crate) struct FakePath {
        pub incoming: std::collections::VecDeque<Got>,
        pub sent: Arc<Mutex<Vec<String>>>,
    }

    impl CallPath for FakePath {
        fn send_line(&mut self, line: &str) -> Result<(), String> {
            self.sent.lock().unwrap().push(line.into());
            Ok(())
        }
        fn send(&mut self, _frame: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn receive(&mut self, wait: Duration) -> Result<Got, String> {
            match self.incoming.pop_front() {
                Some(g) => Ok(g),
                None => {
                    std::thread::sleep(wait);
                    Ok(Got::Nothing)
                }
            }
        }
        fn ping(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn close(&mut self) {}
    }

    /// What a fake place does when it's dialed.
    #[derive(Clone)]
    pub(crate) enum Does {
        /// never answers
        Hangs,
        /// can't connect, and why
        Fails(&'static str),
        /// connects, and its node says hello then turns the attach away
        Refuses,
    }

    pub(crate) struct FakeDial(pub Vec<(&'static str, Does)>);

    impl Dial for FakeDial {
        fn dial(&self, place: &Place) -> Result<Box<dyn CallPath>, DialFailed> {
            let does = self.0.iter().find(|(l, _)| *l == place.label).map(|(_, d)| d.clone()).unwrap_or(Does::Fails("nothing there"));
            match does {
                Does::Hangs => {
                    std::thread::sleep(place.within * 4);
                    Err(DialFailed::Because("too late to say".into()))
                }
                Does::Fails(why) => Err(DialFailed::Because(why.into())),
                Does::Refuses => {
                    let hello = json!({"t": "hello", "v": 1, "challenge": B64.encode(counting(16))}).to_string();
                    let no = json!({"t": "call_attached", "id": "pane_40", "proof": "AAAA"}).to_string();
                    Ok(Box::new(FakePath { incoming: [Got::Text(hello), Got::Heard, Got::Text(no)].into(), sent: Arc::default() }))
                }
            }
        }
    }

    /// Each place that didn't attach says why (VOICE-22): no answer by its deadline, not connecting, its node turning
    /// the attach away. A race that attaches says nothing.
    #[test]
    fn each_place_says_why_it_didnt_attach() {
        let dial: Arc<dyn Dial> = Arc::new(FakeDial(vec![("10.0.0.2", Does::Hangs), ("10.0.0.3", Does::Fails("refused")), ("10.0.0.4", Does::Refuses)]));
        let place = |label: &str, ms: u64| Place { label: label.into(), to: To::Ws(format!("ws://{label}:7744/call")), via: Via::Home, within: Duration::from_millis(ms), kind: &CALL };
        let mut why = vec![];
        let started = Instant::now();
        let won = first(&[place("10.0.0.2", 150), place("10.0.0.3", 2000), place("10.0.0.4", 2000)], &dial, "pane_40", &KEY, &mut why);
        assert!(won.is_none());
        assert!(started.elapsed() < Duration::from_millis(500), "the one that hangs is given up at its deadline: {:?}", started.elapsed());
        why.sort();
        assert_eq!(why, ["10.0.0.2: no answer in 150 ms", "10.0.0.3: couldn't connect: refused", "10.0.0.4: turned away at the attach"]);

        let (none, why) = race(&Direct { port: Some(7744), addrs: vec!["10.0.0.3".into()], iroh: Some("n1".into()), relay: None }, false, &dial, &CALL, "pane_40", &KEY, &PlaceTimes::default());
        assert!(none.is_none());
        assert_eq!(why, ["10.0.0.3: couldn't connect: refused", "iroh: not built in"], "and iroh, which this app can't reach yet");
    }

    /// A node on 127.0.0.1 that speaks the attach (call.md) and then hands the path to `then`.
    pub(crate) fn listener(key: [u8; 32], id: &'static str, then: impl Fn(Socket) + Send + Sync + 'static) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let then = Arc::new(then);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let then = then.clone();
                std::thread::spawn(move || {
                    let Ok(mut ws) = tungstenite::accept(stream) else { return };
                    let challenge = counting(0x40);
                    let ak = video::attach_key(&key, &CALL);
                    if ws.send(tungstenite::Message::text(json!({"t": "hello", "v": 1, "challenge": B64.encode(challenge)}).to_string())).is_err() {
                        return;
                    }
                    let Ok(tungstenite::Message::Text(t)) = ws.read() else { return };
                    let attach: Value = serde_json::from_str(&t).unwrap();
                    if attach["t"] != "call_attach" || attach["proof"].as_str() != Some(video::proof("app", &challenge, id, &ak).as_str()) {
                        let _ = ws.close(None);
                        return;
                    }
                    let theirs = B64.decode(attach["challenge"].as_str().unwrap()).unwrap();
                    let answer = json!({"t": "call_attached", "id": id, "proof": video::proof("node", &theirs, id, &ak)});
                    if ws.send(tungstenite::Message::text(answer.to_string())).is_ok() {
                        then(ws);
                    }
                });
            }
        });
        port
    }

    #[test]
    fn a_real_websocket_on_127_0_0_1_attaches_and_a_node_with_another_key_is_turned_away() {
        let port = listener(KEY, "pane_40", |mut ws| {
            let _ = ws.send(tungstenite::Message::binary(vec![1, 2, 3]));
            std::thread::sleep(Duration::from_millis(500));
        });
        let d = Direct { port: Some(port), addrs: vec![], iroh: None, relay: None };
        let dial: Arc<dyn Dial> = Arc::new(WsDial);
        let (won, why) = race(&d, false, &dial, &CALL, "pane_40", &KEY, &PlaceTimes::default());
        let (mut path, via) = won.expect("it attaches");
        assert!(why.is_empty(), "a path that attached says nothing: {why:?}");
        assert_eq!(via, Via::ThisMac, "it named no address: this Mac's listener");
        let end = Instant::now() + Duration::from_secs(5);
        let got = loop {
            match path.receive(Duration::from_millis(50)).unwrap() {
                Got::Nothing if Instant::now() < end => {}
                g => break g,
            }
        };
        assert_eq!(got, Got::Frame(vec![1, 2, 3]), "one binary message, one frame");
        path.close();

        let mut other = KEY;
        other[3] ^= 1;
        let (none, why) = race(&d, false, &dial, &CALL, "pane_40", &other, &PlaceTimes::default());
        assert!(none.is_none(), "its proof doesn't check");
        assert_eq!(why.len(), 1);
        assert!(why[0].starts_with("this Mac: closed at the attach") || why[0] == "this Mac: turned away at the attach", "{why:?}");
        let (none, why) = race(&Direct { port: Some(1), addrs: vec!["127.0.0.1".into()], ..Default::default() }, false, &dial, &CALL, "pane_40", &KEY, &PlaceTimes::default());
        assert!(none.is_none());
        assert_eq!(why, ["127.0.0.1: couldn't connect: refused"], "nothing listens on port 1");
    }
}
