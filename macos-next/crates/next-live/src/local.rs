//! This Mac's node, asked without core (MB-730; docs/dev/node-local.md; the Mac app's Support/LocalNode.swift). The
//! node's listener on 127.0.0.1 is up whenever the node is; `/local` on it is a WebSocket the app attaches to with its
//! device key, no core in the path, and then asks for the node's state (`node.watch`: the state now, then each change).
//! The state is what This Mac's row in Machines shows (`next_board::machines::with_local`), so it's right at once and
//! when core can't be reached. Read-only: nothing here asks the node to change anything.
//!
//! Attach: the node says `hello` with a challenge; the app signs a payload that names this machine, its workspace and
//! both challenges with its device key (`DeviceKey::sign`: `pointman-sig-v1\n` + payload) and says `local_attach`. The
//! connection is the session: it ends when the node says `local_closed` or drops, and the app attaches again after a
//! wait that doubles to 15 s. The node drops a session that's silent for 15 s, so the app pings every 5 s (the Mac
//! app's URLSession socket doesn't, so its sessions end and attach again; Next keeps its one).

use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::locks::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use next_board::machines::LocalFacts;
use serde_json::{Value, json};

/// What the app signs to attach begins with this, so no other signed request attaches.
pub const DOMAIN: &str = "pointman-local-attach-v1";
/// The node's direct listener, on the loopback.
pub const PORT: u16 = 7744;
/// How often the app pings: the node drops a session it hasn't heard from in 15 s.
pub const PING: Duration = Duration::from_secs(5);
/// How long a read waits before the session looks at whether it's been stopped (and pings, when it's time).
const TICK: Duration = Duration::from_millis(250);

/// One of the node's Claude Code sessions, as `node.state` lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resident {
    pub agent: String,
    pub state: String,
}

/// One of the node's extensions, as `node.state` lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalExtension {
    pub id: String,
    pub version: Option<String>,
    pub state: Option<String>,
}

/// What the node says of itself, as `node.state` gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalState {
    pub machine: String,
    pub version: String,
    /// whether the node's stream to core is up (false: the node is fine and core isn't reachable from it)
    pub core_up: bool,
    pub sessions: Vec<Resident>,
    pub extensions: Vec<LocalExtension>,
}

impl LocalState {
    /// A `state` object as the node sends it; None for one that lacks its machine.
    pub fn parse(v: &Value) -> Option<LocalState> {
        let machine = v["machine"].as_str()?.to_string();
        let sessions = v["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| Some(Resident { agent: s["agent"].as_str()?.into(), state: s["state"].as_str().unwrap_or_default().into() }))
            .collect();
        let extensions = v["extensions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let id = e["id"].as_str().or(e["name"].as_str())?.to_string();
                Some(LocalExtension { id, version: e["version"].as_str().map(Into::into), state: e["state"].as_str().map(Into::into) })
            })
            .collect();
        Some(LocalState {
            machine,
            version: v["version"].as_str().unwrap_or_default().into(),
            core_up: v["core"]["up"].as_bool().unwrap_or(false),
            sessions,
            extensions,
        })
    }

    /// What This Mac's row takes from it.
    pub fn facts(&self) -> LocalFacts {
        LocalFacts { machine: self.machine.clone(), version: self.version.clone(), core_up: self.core_up }
    }
}

// ---- the wire: what is signed, and each line. Pure, so it's tested without a socket.

/// What the app signs to attach (both challenges as the base64 they were sent in). The node's own test has the same
/// string (node/src/local.rs: the_attach_payload_names_everything_it_covers). Never JSON, so no signed request is one.
pub fn payload(machine: &str, workspace: &str, node: &str, app: &str) -> String {
    format!("{DOMAIN}\n{machine}\n{workspace}\n{node}\n{app}")
}

pub fn attach_line(device: &str, challenge: &str, signature: &str) -> String {
    json!({"challenge": challenge, "device": device, "signature": signature, "t": "local_attach"}).to_string()
}

pub fn request_line(id: u64, op: &str) -> String {
    json!({"id": id, "op": op, "t": "req"}).to_string()
}

/// One WebSocket, as a session needs it (a scripted node in the tests). `receive` gives `Ok(None)` when nothing came
/// for a moment, so a session hears that it's been stopped.
pub trait LocalSocket: Send {
    fn send(&mut self, text: &str) -> Result<(), String>;
    fn receive(&mut self) -> Result<Option<String>, String>;
    fn close(&mut self);
}

/// The device's fingerprint and its signature over a payload, or why it couldn't sign.
pub type Signed = Result<(String, String), String>;
/// What signs for the device.
pub type Sign = Arc<dyn Fn(&str) -> Signed + Send + Sync>;
/// A socket to the node's `/local` at a URL.
pub type Connect = Arc<dyn Fn(&str) -> Result<Box<dyn LocalSocket>, String> + Send + Sync>;

/// One attached session with the node: the hello, the attach, then requests.
pub struct LocalSession<'a> {
    socket: &'a mut dyn LocalSocket,
    stop: Arc<AtomicBool>,
    /// the node's machine, once attached
    pub machine: String,
    next: u64,
}

impl<'a> LocalSession<'a> {
    pub fn new(socket: &'a mut dyn LocalSocket, stop: Arc<AtomicBool>) -> LocalSession<'a> {
        LocalSession { socket, stop, machine: String::new(), next: 0 }
    }

    /// The next line, as JSON (None: one that isn't), waiting through quiet moments until stopped.
    fn line(&mut self) -> Result<Option<Value>, String> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err("stopped".into());
            }
            if let Some(text) = self.socket.receive()? {
                return Ok(serde_json::from_str::<Value>(&text).ok().filter(Value::is_object));
            }
        }
    }

    /// Attaches: `sign` makes the device's fingerprint and signature over the payload. The node's word when it refuses
    /// (`untrusted`, `bad_signature`, `busy`).
    pub fn attach(&mut self, workspace: &str, sign: &dyn Fn(&str) -> Signed, challenge: [u8; 16]) -> Result<(), String> {
        let hello = self.line()?.filter(|h| h["t"] == "hello");
        let (Some(node), Some(name)) =
            (hello.as_ref().and_then(|h| h["challenge"].as_str()), hello.as_ref().and_then(|h| h["machine"].as_str()))
        else {
            return Err("the node didn't say hello".into());
        };
        let app = B64.encode(challenge);
        let (device, signature) = sign(&payload(name, workspace, node, &app))?;
        let name = name.to_string();
        self.socket.send(&attach_line(&device, &app, &signature))?;
        let Some(answer) = self.line()? else { return Err("the node closed".into()) };
        match answer["t"].as_str() {
            Some("local_attached") => {
                self.machine = name;
                Ok(())
            }
            Some("local_refused") => Err(answer["why"].as_str().unwrap_or("refused").into()),
            other => Err(format!("the node answered {}", other.unwrap_or("nothing"))),
        }
    }

    /// Asks for an op and returns its `res`, giving `events` the states pushed in between.
    pub fn ask(&mut self, op: &str, events: &mut dyn FnMut(LocalState)) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        self.socket.send(&request_line(id, op))?;
        loop {
            let Some(got) = self.line()? else { continue };
            match got["t"].as_str() {
                Some("res") if got["id"].as_u64() == Some(id) => {
                    if got["ok"].as_bool() != Some(true) {
                        return Err(got["error"]["code"].as_str().unwrap_or("failed").into());
                    }
                    return Ok(got);
                }
                Some("event") => {
                    if let Some(s) = LocalState::parse(&got["state"]) {
                        events(s);
                    }
                }
                Some("local_closed") => return Err(got["why"].as_str().unwrap_or("closed").into()),
                _ => {}
            }
        }
    }

    /// Hears pushed states until the node closes the session, the connection drops, or it's stopped.
    pub fn listen(&mut self, events: &mut dyn FnMut(LocalState)) -> Result<(), String> {
        loop {
            let Some(got) = self.line()? else { continue };
            match got["t"].as_str() {
                Some("event") => {
                    if let Some(s) = LocalState::parse(&got["state"]) {
                        events(s);
                    }
                }
                Some("local_closed") => return Err(got["why"].as_str().unwrap_or("closed").into()),
                _ => {}
            }
        }
    }
}

// ---- the socket: tungstenite's, on the loopback

struct WsSocket {
    ws: tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>,
    pinged: Instant,
}

/// The node's `/local` at `url`, its reads waiting [`TICK`] at a time.
pub fn connect(url: &str) -> Result<Box<dyn LocalSocket>, String> {
    let (ws, _) = tungstenite::connect(url).map_err(|e| e.to_string())?;
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_ref() {
        s.set_read_timeout(Some(TICK)).map_err(|e| e.to_string())?;
    }
    Ok(Box::new(WsSocket { ws, pinged: Instant::now() }))
}

impl LocalSocket for WsSocket {
    fn send(&mut self, text: &str) -> Result<(), String> {
        self.ws.send(tungstenite::Message::text(text)).map_err(|e| e.to_string())
    }

    fn receive(&mut self) -> Result<Option<String>, String> {
        use tungstenite::{Error, Message};
        if self.pinged.elapsed() >= PING {
            self.pinged = Instant::now();
            self.ws.send(Message::Ping(Default::default())).map_err(|e| e.to_string())?;
        }
        match self.ws.read() {
            Ok(Message::Text(t)) => Ok(Some(t.to_string())),
            Ok(Message::Binary(b)) => Ok(Some(String::from_utf8_lossy(&b).into_owned())),
            Ok(Message::Close(_)) => Err("the node closed".into()),
            Ok(_) => Ok(None),
            Err(Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn close(&mut self) {
        let _ = self.ws.close(None);
        let _ = self.ws.flush();
    }
}

// ---- the node as the app keeps it

/// What `LocalNode` keeps: the state while attached, and why the last attach failed. `session` counts the sessions
/// started and stopped: a session that isn't the current one any more changes nothing.
#[derive(Default)]
struct Kept {
    state: Option<LocalState>,
    last_error: Option<String>,
    session: u64,
}

/// This Mac's node, as the app keeps it: attached while the app runs and the node is there, its state kept current.
pub struct LocalNode {
    kept: Arc<Mutex<Kept>>,
    /// the session running now, its workspace and its stop
    running: Option<(String, Arc<AtomicBool>)>,
    pub connect: Connect,
    pub sign: Sign,
    /// shortest and longest wait before attaching again
    pub waits: (Duration, Duration),
    pub port: u16,
    /// told on each change of the state
    pub on_change: Arc<dyn Fn(Option<LocalState>) + Send + Sync>,
}

impl LocalNode {
    pub fn new(sign: Sign, on_change: Arc<dyn Fn(Option<LocalState>) + Send + Sync>) -> LocalNode {
        LocalNode {
            kept: Arc::default(),
            running: None,
            connect: Arc::new(connect),
            sign,
            waits: (Duration::from_secs(1), Duration::from_secs(15)),
            port: PORT,
            on_change,
        }
    }

    /// the node's state, None while the app isn't attached (never attached, or the node is away)
    pub fn state(&self) -> Option<LocalState> {
        self.kept.lock().unwrap().state.clone()
    }

    /// why the last attach failed: kept for the log, never shown as it is
    pub fn last_error(&self) -> Option<String> {
        self.kept.lock().unwrap().last_error.clone()
    }

    /// Attaches to the node on this Mac and keeps its state, until `stop()`. `workspace` is the id the node pins its
    /// devices with. The same workspace again does nothing; another ends the session and attaches as that one.
    pub fn start(&mut self, workspace: &str) {
        if let Some((ws, _)) = &self.running {
            if ws == workspace {
                return;
            }
            self.stop();
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.running = Some((workspace.to_string(), stop.clone()));
        let mine = {
            let mut k = self.kept.lock().unwrap();
            k.session += 1;
            k.session
        };
        let (kept, connect, sign, waits, on_change) = (self.kept.clone(), self.connect.clone(), self.sign.clone(), self.waits, self.on_change.clone());
        let (url, workspace) = (format!("ws://127.0.0.1:{}/local", self.port), workspace.to_string());
        std::thread::Builder::new()
            .name("local-node".into())
            .spawn(move || {
                let take = |s: Option<LocalState>| {
                    let mut k = kept.lock().unwrap();
                    if k.session == mine && k.state != s {
                        k.state = s.clone();
                        drop(k);
                        on_change(s);
                    }
                };
                let mut wait = waits.0;
                while !stop.load(Ordering::Relaxed) {
                    let went = match connect(&url) {
                        Ok(mut socket) => {
                            let mut session = LocalSession::new(&mut *socket, stop.clone());
                            let mut challenge = [0u8; 16];
                            rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut challenge);
                            let went = session.attach(&workspace, &*sign, challenge).and_then(|_| {
                                wait = waits.0;
                                let first = session.ask("node.watch", &mut |s| take(Some(s)))?;
                                if let Some(s) = LocalState::parse(&first["state"]) {
                                    take(Some(s));
                                }
                                if kept.lock().unwrap().session == mine {
                                    kept.lock().unwrap().last_error = None;
                                }
                                session.listen(&mut |s| take(Some(s)))
                            });
                            socket.close();
                            went
                        }
                        Err(why) => Err(why),
                    };
                    if stop.load(Ordering::Relaxed) {
                        return; // stopped or replaced: the next session owns the state now
                    }
                    if let Err(why) = went {
                        eprintln!("pointman-next: not attached to this Mac's node: {why}");
                        let mut k = kept.lock().unwrap();
                        if k.session == mine {
                            k.last_error = Some(why);
                        }
                    }
                    take(None);
                    let until = Instant::now() + wait;
                    while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(10).min(wait));
                    }
                    wait = (wait * 2).min(waits.1);
                }
            })
            .expect("a thread for this Mac's node");
    }

    /// Ends the session: the state goes, at once.
    pub fn stop(&mut self) {
        if let Some((_, stop)) = self.running.take() {
            stop.store(true, Ordering::Relaxed);
        }
        let had = {
            let mut k = self.kept.lock().unwrap();
            k.session += 1;
            k.state.take().is_some()
        };
        if had {
            (self.on_change)(None);
        }
    }
}

impl Drop for LocalNode {
    fn drop(&mut self) {
        if let Some((_, stop)) = self.running.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    //! LocalNodeTests.swift's checks: what's signed, the attach, the state, and the session kept, dropped and replaced. A
    //! scripted node stands in for the socket; one check talks to a real WebSocket on the loopback. No Keychain.
    use super::*;
    use std::sync::mpsc::{Receiver, Sender, channel};

    /// A node's side of the socket: what it says is queued; what the app sent is kept.
    struct Scripted {
        lines: Receiver<String>,
        sent: Arc<Mutex<Vec<String>>>,
        closed: Arc<AtomicBool>,
    }

    /// The test's end of a scripted node: `say` queues a line; dropping it hangs up.
    #[derive(Clone)]
    struct Node {
        say: Sender<String>,
        sent: Arc<Mutex<Vec<String>>>,
        closed: Arc<AtomicBool>,
    }

    impl Node {
        fn say(&self, v: Value) {
            let _ = self.say.send(v.to_string());
        }
        fn heard(&self) -> Vec<Value> {
            self.sent.lock().unwrap().iter().filter_map(|t| serde_json::from_str(t).ok()).collect()
        }
        fn closed(&self) -> bool {
            self.closed.load(Ordering::Relaxed)
        }
    }

    fn scripted() -> (Scripted, Node) {
        let (tx, rx) = channel();
        let (sent, closed) = (Arc::new(Mutex::new(vec![])), Arc::new(AtomicBool::new(false)));
        (Scripted { lines: rx, sent: sent.clone(), closed: closed.clone() }, Node { say: tx, sent, closed })
    }

    impl LocalSocket for Scripted {
        fn send(&mut self, text: &str) -> Result<(), String> {
            self.sent.lock().unwrap().push(text.to_string());
            Ok(())
        }
        fn receive(&mut self) -> Result<Option<String>, String> {
            use std::sync::mpsc::RecvTimeoutError;
            match self.lines.recv_timeout(Duration::from_millis(10)) {
                Ok(t) => Ok(Some(t)),
                Err(RecvTimeoutError::Timeout) => Ok(None),
                Err(RecvTimeoutError::Disconnected) => Err("dropped".into()),
            }
        }
        fn close(&mut self) {
            self.closed.store(true, Ordering::Relaxed);
        }
    }

    fn state() -> Value {
        json!({"machine": "studio", "version": "0.4.4", "core": {"up": true},
               "sessions": [{"agent": "loupe", "state": "working"}],
               "extensions": [{"id": "github", "version": "0.10.0", "state": "running"}]})
    }

    fn hello_and_attached(n: &Node) {
        n.say(json!({"t": "hello", "v": 1, "machine": "studio", "challenge": "Tm9kZQ=="}));
        n.say(json!({"t": "local_attached", "machine": "studio", "version": "0.4.4", "device": "the Mac"}));
    }

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn what_is_signed_names_everything_it_covers() {
        // the node's own test has the same string (node/src/local.rs: the_attach_payload_names_everything_it_covers)
        let p = payload("studio", "ws_1", "Tm9kZQ==", "QXBw");
        assert_eq!(p, "pointman-local-attach-v1\nstudio\nws_1\nTm9kZQ==\nQXBw");
        assert!(!p.starts_with('{'), "never JSON, so no signed request is one");
    }

    #[test]
    fn it_attaches_by_signing_what_the_node_said() {
        let (mut socket, node) = scripted();
        hello_and_attached(&node);
        let signed = Mutex::new(vec![]);
        let sign = |p: &str| {
            signed.lock().unwrap().push(p.to_string());
            Ok(("AAAA-BBBB-CCCC-DDDD".to_string(), "c2ln".to_string()))
        };
        let mut session = LocalSession::new(&mut socket, Arc::default());
        session.attach("ws_1", &sign, [7; 16]).unwrap();
        let app = B64.encode([7u8; 16]);
        assert_eq!(*signed.lock().unwrap(), [format!("pointman-local-attach-v1\nstudio\nws_1\nTm9kZQ==\n{app}")]);
        assert_eq!(session.machine, "studio");
        let line = &node.heard()[0];
        assert_eq!(line["t"], "local_attach");
        assert_eq!(line["device"], "AAAA-BBBB-CCCC-DDDD");
        assert_eq!(line["challenge"], app.as_str());
        assert_eq!(line["signature"], "c2ln");
    }

    #[test]
    fn a_refusal_is_the_nodes_word() {
        let (mut socket, node) = scripted();
        node.say(json!({"t": "hello", "v": 1, "machine": "studio", "challenge": "Tm9kZQ=="}));
        node.say(json!({"t": "local_refused", "why": "untrusted"}));
        let mut session = LocalSession::new(&mut socket, Arc::default());
        assert_eq!(session.attach("ws_1", &|_| Ok(("x".into(), "y".into())), [0; 16]), Err("untrusted".to_string()));
        // a node that says something else first
        let (mut socket, node) = scripted();
        node.say(json!({"t": "event"}));
        let mut session = LocalSession::new(&mut socket, Arc::default());
        assert_eq!(session.attach("ws_1", &|_| Ok(("x".into(), "y".into())), [0; 16]), Err("the node didn't say hello".to_string()));
    }

    #[test]
    fn the_state_is_read() {
        let s = LocalState::parse(&state()).unwrap();
        assert_eq!((s.machine.as_str(), s.version.as_str(), s.core_up), ("studio", "0.4.4", true));
        assert_eq!(s.sessions, [Resident { agent: "loupe".into(), state: "working".into() }]);
        assert_eq!(s.extensions, [LocalExtension { id: "github".into(), version: Some("0.10.0".into()), state: Some("running".into()) }]);
        assert_eq!(LocalState::parse(&json!({"version": "1"})), None, "no machine, no state");
        let mut down = state();
        down["core"] = json!({"up": false});
        assert!(!LocalState::parse(&down).unwrap().core_up);
        assert_eq!(s.facts(), LocalFacts { machine: "studio".into(), version: "0.4.4".into(), core_up: true });
    }

    /// A LocalNode whose sockets are scripted nodes that hello, attach and answer the watch with `state()`; `nodes` has
    /// each one made, `seen` each change told.
    type Seen = Arc<Mutex<Vec<Option<LocalState>>>>;

    fn kept_node(signed: Arc<Mutex<Vec<String>>>) -> (LocalNode, Arc<Mutex<Vec<Node>>>, Seen) {
        let (nodes, seen) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
        let s = seen.clone();
        let mut n = LocalNode::new(
            Arc::new(move |p: &str| {
                signed.lock().unwrap().push(p.to_string());
                Ok(("AAAA-BBBB-CCCC-DDDD".into(), "c2ln".into()))
            }),
            Arc::new(move |st| s.lock().unwrap().push(st)),
        );
        let made = nodes.clone();
        n.connect = Arc::new(move |url: &str| {
            assert_eq!(url, "ws://127.0.0.1:7744/local");
            let (socket, node) = scripted();
            hello_and_attached(&node);
            node.say(json!({"t": "res", "id": 1, "ok": true, "state": state()}));
            made.lock().unwrap().push(node);
            Ok(Box::new(socket) as Box<dyn LocalSocket>)
        });
        n.waits = (Duration::from_millis(20), Duration::from_millis(40));
        (n, nodes, seen)
    }

    #[test]
    fn it_keeps_the_state_and_goes_back_when_the_node_drops() {
        let (mut n, nodes, seen) = kept_node(Arc::default());
        n.start("ws_1");
        until("the state", || n.state().is_some());
        assert!(n.state().unwrap().core_up);
        assert_eq!(nodes.lock().unwrap()[0].heard()[1], json!({"t": "req", "id": 1, "op": "node.watch"}));
        // a change is pushed
        let mut changed = state();
        changed["core"] = json!({"up": false});
        nodes.lock().unwrap()[0].say(json!({"t": "event", "op": "node.state", "state": changed}));
        until("the change", || n.state().is_some_and(|s| !s.core_up));
        // the node drops: none, then attached again
        let first = nodes.lock().unwrap().remove(0);
        drop(first);
        until("attached again", || !nodes.lock().unwrap().is_empty() && n.state().is_some_and(|s| s.core_up));
        assert!(seen.lock().unwrap().iter().any(Option::is_none), "the drop was shown");
        n.stop();
        assert_eq!(n.state(), None);
        assert_eq!(seen.lock().unwrap().last(), Some(&None));
    }

    #[test]
    fn a_workspace_change_attaches_again_and_the_same_one_does_not() {
        let signed = Arc::new(Mutex::new(vec![]));
        let (mut n, nodes, _) = kept_node(signed.clone());
        n.start("ws_1");
        until("the state", || n.state().is_some());
        n.start("ws_1");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(nodes.lock().unwrap().len(), 1, "the same workspace does nothing");
        n.start("ws_2");
        until("the new session", || nodes.lock().unwrap().len() == 2 && n.state().is_some());
        until("the old one closed", || nodes.lock().unwrap()[0].closed());
        assert!(signed.lock().unwrap().last().unwrap().contains("\nws_2\n"), "attached as the new workspace");
        n.stop();
        assert_eq!(n.state(), None, "signing out detaches");
        until("the new one closed", || nodes.lock().unwrap()[1].closed());
    }

    #[test]
    fn the_nodes_word_that_it_closed_ends_the_session() {
        let (mut n, nodes, _) = kept_node(Arc::default());
        n.waits = (Duration::from_millis(500), Duration::from_millis(500));
        let said = nodes.clone();
        n.start("ws_1");
        until("the state", || n.state().is_some());
        said.lock().unwrap()[0].say(json!({"t": "local_closed", "why": "this device is no longer trusted here"}));
        until("why", || n.last_error().is_some());
        assert_eq!(n.last_error().as_deref(), Some("this device is no longer trusted here"));
        assert_eq!(n.state(), None);
        n.stop();
    }

    /// The real socket: a node on the loopback that says hello, takes the attach, answers the watch and pushes a change;
    /// the app's pings reach it (every 5 s, so this waits for one).
    #[test]
    fn over_a_real_socket_it_attaches_reads_the_state_and_pings() {
        use tungstenite::Message;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (heard_tx, heard) = channel::<String>();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            ws.send(Message::text(json!({"t": "hello", "v": 1, "machine": "studio", "challenge": "Tm9kZQ=="}).to_string())).unwrap();
            loop {
                match ws.read() {
                    Ok(Message::Text(t)) => {
                        let v: Value = serde_json::from_str(&t).unwrap();
                        heard_tx.send(v["t"].as_str().unwrap_or_default().to_string()).unwrap();
                        match v["t"].as_str() {
                            Some("local_attach") => ws.send(Message::text(json!({"t": "local_attached", "machine": "studio"}).to_string())).unwrap(),
                            Some("req") => {
                                ws.send(Message::text(json!({"t": "res", "id": v["id"], "ok": true, "state": state()}).to_string())).unwrap();
                                let mut down = state();
                                down["core"] = json!({"up": false});
                                ws.send(Message::text(json!({"t": "event", "op": "node.state", "state": down}).to_string())).unwrap();
                            }
                            _ => {}
                        }
                    }
                    Ok(Message::Ping(_)) => heard_tx.send("ping".into()).unwrap(),
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
        });
        let seen = Arc::new(Mutex::new(vec![]));
        let s = seen.clone();
        let mut n = LocalNode::new(Arc::new(|_: &str| Ok(("AAAA-BBBB-CCCC-DDDD".into(), "c2ln".into()))), Arc::new(move |st| s.lock().unwrap().push(st)));
        n.port = port;
        n.start("ws_1");
        until("the pushed change", || n.state().is_some_and(|s| !s.core_up));
        assert!(seen.lock().unwrap().iter().any(|s| s.as_ref().is_some_and(|s| s.core_up)), "the watch's state first");
        let got: Vec<String> = heard.iter().take(3).collect();
        assert_eq!(got, ["local_attach", "req", "ping"], "attached, watched, then pinged");
        n.stop();
    }
}
