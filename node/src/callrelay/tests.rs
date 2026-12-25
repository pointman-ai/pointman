//! The relay's two halves with a stand-in for core's stream and for this machine's live sessions.

use super::*;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

/// Core's stream: the frames sent up it, and whether an agent is this machine's.
struct Core0 {
    sent: Mutex<Vec<pb::CallRelayFrame>>,
    here: bool,
    up: AtomicBool,
}

impl Core0 {
    fn new(here: bool) -> Arc<Core0> {
        Arc::new(Core0 { sent: Mutex::default(), here, up: AtomicBool::new(true) })
    }

    /// What went up, as today's frames.
    fn sent(&self) -> Vec<Value> {
        self.sent.lock().unwrap().iter().map(|f| crate::frames::call_relay_out(f).unwrap()).collect()
    }
}

impl Wire for Core0 {
    fn send(&self, f: pb::CallRelayFrame) -> bool {
        if !self.up.load(Ordering::SeqCst) {
            return false;
        }
        self.sent.lock().unwrap().push(f);
        true
    }

    fn is_here<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move { Ok(self.here) })
    }
}

/// This machine's live sessions: what was asked of them, and each session's way out.
#[derive(Default)]
struct Local0 {
    did: Mutex<Vec<String>>,
    outs: Mutex<HashMap<i64, LiveOut>>,
    refuse: Option<String>,
    next: AtomicI64,
}

impl Local0 {
    fn did(&self) -> Vec<String> {
        self.did.lock().unwrap().clone()
    }

    fn out(&self, live: i64) -> LiveOut {
        self.outs.lock().unwrap().get(&live).cloned().unwrap()
    }
}

impl LiveCalls for Local0 {
    fn join(&self, j: LiveJoin, out: LiveOut) -> BoxFuture<'_, Result<AgentsJoinResponse, String>> {
        Box::pin(async move {
            self.did.lock().unwrap().push(format!("join @{} pane {:?} call {:?}", j.agent, j.pane, j.call));
            if let Some(why) = &self.refuse {
                return Err(why.clone());
            }
            let live = 900 + self.next.fetch_add(1, Ordering::SeqCst);
            self.outs.lock().unwrap().insert(live, out);
            Ok(AgentsJoinResponse {
                live: wire::run_id(live).into(),
                voice: Some("af_heart".into()),
                ..Default::default()
            })
        })
    }

    fn say(&self, live: i64, text: String, shown: Vec<cr::Shown>) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let mut did = format!("say {live} {text}");
            for s in shown {
                did.push_str(&format!(" | {}{}", s.caption, if s.jpeg.is_some() { " +jpeg" } else { "" }));
            }
            self.did.lock().unwrap().push(did);
            Ok(())
        })
    }

    fn interrupt(&self, live: i64) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.did.lock().unwrap().push(format!("interrupt {live}"));
            Ok(())
        })
    }

    fn leave(&self, live: i64, why: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.did.lock().unwrap().push(format!("leave {live}: {why}"));
            Ok(())
        })
    }
}

/// What the engine heard: each note as (kind, live, seq, detail).
type Heard = Arc<Mutex<Vec<(String, i64, i64, String)>>>;

fn engine() -> (LiveOut, Heard) {
    let heard: Heard = Arc::default();
    let h = heard.clone();
    let out: LiveOut = Arc::new(move |n: LiveNote| {
        let row = match n {
            LiveNote::Text(n) => ("text", wire::run_number(&n.live).unwrap(), n.seq, n.text),
            LiveNote::Tool(n) => (
                "tool",
                wire::run_number(&n.live).unwrap(),
                n.seq,
                format!("{} {:?} {} {}", n.name, n.state.as_known().unwrap(), n.id, n.text).trim_end().to_string(),
            ),
            LiveNote::Turn(n) => {
                ("turn", wire::run_number(&n.live).unwrap(), n.seq, format!("{} {}", n.text, n.interrupted))
            }
            LiveNote::Left(n) => (
                "left",
                wire::run_number(&n.live).unwrap(),
                n.seq,
                format!("{:?} {}", n.reason.as_known().unwrap(), n.error.unwrap_or_default()),
            ),
        };
        h.lock().unwrap().push((row.0.to_string(), row.1, row.2, row.3));
        true
    });
    (out, heard)
}

/// A frame from core, as today's object.
fn from_core(v: Value) -> pb::CallRelayFrame {
    let mut v = v;
    v["t"] = "call_relay".into();
    v["call"] = "call_2".into();
    v["agent"] = "irohnix".into();
    crate::frames::call_relay(&v).unwrap_or_else(|| panic!("{v} isn't a call_relay"))
}

async fn until(what: &str, ok: impl Fn() -> bool) {
    let t = std::time::Instant::now();
    while !ok() {
        assert!(t.elapsed() < Duration::from_secs(5), "{what}: not within 5 s");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn host_join(agent: &str) -> LiveJoin {
    LiveJoin {
        agent: agent.into(),
        pane: "pane_7".into(),
        channel: 21260,
        call: Some("call_2".into()),
        instructions: Some("You're in a call in “Voice”.".into()),
        effort: Some("low".into()),
    }
}

/// The call's node: an agent on another machine joins through core, its words come back in order as the engine's
/// notifications, the host's say, interrupt and leave go to it, and its own left ends it.
#[tokio::test]
async fn an_agent_on_another_machine_joins_and_talks_through_core() {
    let (core, local) = (Core0::new(false), Arc::new(Local0::default()));
    let relay = Relay::new(core.clone(), local.clone());
    let (out, heard) = engine();
    let joining = {
        let relay = relay.clone();
        tokio::spawn(async move { relay.join(host_join("@IrohNix"), out).await })
    };
    until("join sent", || !core.sent().is_empty()).await;
    assert_eq!(
        core.sent()[0],
        json!({"t": "call_relay", "call": "call_2", "agent": "irohnix", "op": "join", "n": 1,
               "instructions": "You're in a call in “Voice”.", "effort": "low"})
    );
    relay
        .clone()
        .take(from_core(json!({"op": "joined", "live": "run_812", "voice": "am_michael", "voice_speed": 1.1})));
    let joined = joining.await.unwrap().unwrap();
    assert_eq!(
        (joined.live.id.as_str(), joined.voice.as_deref(), joined.voice_speed),
        ("run_812", Some("am_michael"), Some(1.1))
    );
    assert!(local.did().is_empty(), "nothing ran here: {:?}", local.did());

    relay.say(812, "What did the build say?".into(), vec![]).await.unwrap();
    relay.interrupt(812).await.unwrap();
    for f in [
        json!({"op": "text", "seq": 0, "text": "It passed, "}),
        json!({"op": "tool", "seq": 1, "name": "get_run", "state": "start", "id": "t1", "text": "Used get_run"}),
        json!({"op": "tool", "seq": 2, "name": "get_run", "state": "end"}),
        json!({"op": "turn", "seq": 3, "text": "It passed, all 32.", "interrupted": true}),
    ] {
        relay.clone().take(from_core(f));
    }
    relay.leave(812, "the engine took it out".into()).await.unwrap();
    relay.clone().take(from_core(json!({"op": "left", "seq": 4, "reason": "left"})));
    let ops: Vec<Value> = core.sent().iter().skip(1).map(|f| f["op"].clone()).collect();
    assert_eq!(ops, ["say", "interrupt", "leave"]);
    // each numbered, from the join's 1 (VOICE-28)
    let ns: Vec<Value> = core.sent().iter().map(|f| f["n"].clone()).collect();
    assert_eq!(ns, [1, 2, 3, 4]);
    assert_eq!(core.sent()[1]["text"], "What did the build say?");
    assert_eq!(
        heard.lock().unwrap().clone(),
        [
            ("text".into(), 812, 0, "It passed, ".into()),
            ("tool".into(), 812, 1, "get_run STATE_START t1 Used get_run".into()),
            ("tool".into(), 812, 2, "get_run STATE_END".into()),
            ("turn".into(), 812, 3, "It passed, all 32. true".into()),
            ("left".into(), 812, 4, "REASON_LEFT ".into()),
        ]
    );
    // gone: what's said to it now is this machine's to refuse, and its words go nowhere
    relay.say(812, "still there?".into(), vec![]).await.unwrap();
    assert_eq!(local.did(), ["say 812 still there?"]);
    relay.clone().take(from_core(json!({"op": "text", "seq": 5, "text": "late"})));
    assert_eq!(heard.lock().unwrap().len(), 5);
}

/// One of this machine's agents joins here, never through core; one whose machine turns it down is refused with why.
#[tokio::test]
async fn a_local_agent_joins_here_and_a_refused_one_says_why() {
    let (core, local) = (Core0::new(true), Arc::new(Local0::default()));
    let relay = Relay::new(core.clone(), local.clone());
    let joined = relay.join(host_join("scene"), engine().0).await.unwrap();
    assert_eq!(joined.live.id, "run_900");
    assert_eq!(local.did(), [r#"join @scene pane "pane_7" call Some("call_2")"#]);
    assert!(core.sent().is_empty());

    let (core, local) = (Core0::new(false), Arc::new(Local0::default()));
    let relay = Relay::new(core.clone(), local.clone());
    let joining = {
        let relay = relay.clone();
        tokio::spawn(async move { relay.join(host_join("irohnix"), engine().0).await })
    };
    until("join sent", || !core.sent().is_empty()).await;
    relay
        .clone()
        .take(from_core(json!({"op": "left", "seq": 0, "reason": "refused", "error": "@irohnix has run 7 going"})));
    let e = joining.await.unwrap().unwrap_err();
    assert_eq!(e, "@irohnix couldn't join from its machine: refused: @irohnix has run 7 going");

    // with core not reached, it says so at once
    core.up.store(false, Ordering::SeqCst);
    let e = relay.join(host_join("irohnix"), engine().0).await.unwrap_err();
    assert!(e.contains("isn't connected to core"), "{e}");
}

/// The agent's node: core's join starts the session here for the call (no pane), answers joined, relays its words
/// with their seq, takes say, interrupt and leave, and its own end (Stop) goes back as left stopped. One it can't
/// start goes back as left refused.
#[tokio::test]
async fn the_agent_s_node_runs_the_session_and_relays_it() {
    let (core, local) = (Core0::new(true), Arc::new(Local0::default()));
    let relay = Relay::new(core.clone(), local.clone());
    relay.clone().take(from_core(json!({"op": "join", "instructions": "Be brief.", "effort": "high"})));
    until("joined sent", || !core.sent().is_empty()).await;
    assert_eq!(local.did(), [r#"join @irohnix pane "" call Some("call_2")"#]);
    assert_eq!(
        core.sent()[0],
        json!({"t": "call_relay", "call": "call_2", "agent": "irohnix", "op": "joined", "live": "run_900", "voice": "af_heart"})
    );
    // a second join while it's in starts nothing
    relay.clone().take(from_core(json!({"op": "join"})));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(local.did().len(), 1);

    relay.clone().take(from_core(json!({"op": "say", "text": "And the deploy?"})));
    relay.clone().take(from_core(json!({"op": "interrupt"})));
    until("said and interrupted", || local.did().len() == 3).await;
    assert_eq!(local.did()[1..], ["say 900 And the deploy?", "interrupt 900"]);

    let out = local.out(900);
    use agents_left_request::Reason;
    out(LiveNote::Text(AgentsTextRequest {
        live: wire::run_id(900).into(),
        seq: 0,
        text: "On it.".into(),
        ..Default::default()
    }));
    out(LiveNote::Tool(AgentsToolRequest {
        live: wire::run_id(900).into(),
        seq: 1,
        name: "get_run".into(),
        state: agents_tool_request::State::STATE_END.into(),
        id: "toolu_1".into(),
        text: "Used get_run".into(),
        ..Default::default()
    }));
    out(LiveNote::Turn(AgentsTurnRequest {
        live: wire::run_id(900).into(),
        seq: 2,
        text: "On it.".into(),
        ..Default::default()
    }));
    relay.clone().take(from_core(json!({"op": "leave"})));
    until("left asked", || local.did().len() == 4).await;
    assert_eq!(local.did()[3], "leave 900: its call took it out");
    out(LiveNote::Left(AgentsLeftRequest {
        live: wire::run_id(900).into(),
        seq: 3,
        reason: Reason::REASON_STOPPED.into(),
        ..Default::default()
    }));
    let sent = core.sent();
    assert_eq!(
        sent[1],
        json!({"t": "call_relay", "call": "call_2", "agent": "irohnix", "op": "text", "seq": 0, "text": "On it."})
    );
    assert_eq!(sent[2]["state"], "end");
    assert_eq!((&sent[2]["id"], &sent[2]["text"]), (&json!("toolu_1"), &json!("Used get_run")));
    assert_eq!((sent[3]["op"].clone(), sent[3]["interrupted"].clone()), (json!("turn"), json!(false)));
    assert_eq!(
        sent[4],
        json!({"t": "call_relay", "call": "call_2", "agent": "irohnix", "op": "left", "seq": 3, "reason": "stopped"})
    );
    // gone: a say for it starts nothing
    relay.clone().take(from_core(json!({"op": "say", "text": "Hello?"})));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(local.did().len(), 4);

    let local = Arc::new(Local0 { refuse: Some("@irohnix's harness can't join a call".into()), ..Default::default() });
    let core = Core0::new(true);
    let relay = Relay::new(core.clone(), local.clone());
    relay.clone().take(from_core(json!({"op": "join"})));
    until("left sent", || !core.sent().is_empty()).await;
    assert_eq!(
        core.sent()[0],
        json!({"t": "call_relay", "call": "call_2", "agent": "irohnix", "op": "left", "seq": 0, "reason": "refused",
               "error": "@irohnix's harness can't join a call"})
    );
}

/// The other node going away (core's left unreachable, which knows no seq) and the stream dropping both end a
/// relayed session after everything it said; the drop also stops the sessions here for calls elsewhere.
#[tokio::test]
async fn a_node_going_away_or_the_stream_dropping_ends_relayed_sessions() {
    let (core, local) = (Core0::new(false), Arc::new(Local0::default()));
    let relay = Relay::new(core.clone(), local.clone());
    let (out, heard) = engine();
    let joining = {
        let relay = relay.clone();
        tokio::spawn(async move { relay.join(host_join("irohnix"), out).await })
    };
    until("join sent", || !core.sent().is_empty()).await;
    relay.clone().take(from_core(json!({"op": "joined", "live": "run_812"})));
    joining.await.unwrap().unwrap();
    relay.clone().take(from_core(json!({"op": "text", "seq": 0, "text": "Hm"})));
    relay.clone().take(from_core(json!({"op": "text", "seq": 1, "text": "m."})));
    relay.clone().take(from_core(
        json!({"op": "left", "seq": 0, "reason": "unreachable", "error": "nixos's node isn't on the stream"}),
    ));
    assert_eq!(
        heard.lock().unwrap().last().unwrap().clone(),
        ("left".into(), 812, 2, "REASON_ERROR unreachable: nixos's node isn't on the stream".into())
    );

    // the stream drops with one session relayed from elsewhere and one here for a call elsewhere
    let (out, heard) = engine();
    let joining = {
        let relay = relay.clone();
        tokio::spawn(async move { relay.join(host_join("nixbot"), out).await })
    };
    until("second join sent", || core.sent().len() == 2).await;
    let mut joined = from_core(json!({"op": "joined", "live": "run_813"}));
    joined.agent = pb::MemberRef { name: "nixbot".into(), ..Default::default() }.into();
    relay.clone().take(joined);
    joining.await.unwrap().unwrap();
    let mut text = from_core(json!({"op": "text", "seq": 4, "text": "Yes"}));
    text.agent = pb::MemberRef { name: "nixbot".into(), ..Default::default() }.into();
    relay.clone().take(text);
    let mut here = from_core(json!({"op": "join"}));
    here.call = pb::CallRef { id: "call_9".into(), ..Default::default() }.into();
    relay.clone().take(here);
    until("joined here", || local.did().len() == 1).await;
    until("joined sent", || core.sent().len() == 3).await;

    core.up.store(false, Ordering::SeqCst);
    relay.dropped("core's stream dropped");
    assert_eq!(
        heard.lock().unwrap().last().unwrap().clone(),
        ("left".into(), 813, 5, "REASON_ERROR unreachable: core's stream dropped".into())
    );
    until("left here", || local.did().len() == 2).await;
    assert_eq!(local.did()[1], "leave 900: the call's relay went away (core's stream dropped)");
    // none survives the reconnect: a word for it is for nobody
    relay.clone().take(from_core(json!({"op": "text", "seq": 6, "text": "late"})));
    assert_eq!(heard.lock().unwrap().len(), 2);
}

// ---------------------------------------------------------------------- the direct path (VOICE-28)

/// Core between test nodes, and the direct path between them in memory. Core takes each node's frames to the other's
/// in order, as its stream does: a host's to the agent's node, the agent's node's to the call's host. A direct stream
/// is two forwarders a test can cut, losing what's in them. Both log what they carry.
#[derive(Default)]
struct Net {
    inboxes: Mutex<HashMap<String, mpsc::UnboundedSender<pb::CallRelayFrame>>>,
    relays: Mutex<HashMap<String, std::sync::Weak<Relay>>>,
    /// Each agent's node, and each call's.
    agents: Mutex<HashMap<String, String>>,
    hosts: Mutex<HashMap<String, String>>,
    /// What went where: (core or direct, the sending node, the frame as today's object).
    log: Mutex<Vec<(&'static str, String, Value)>>,
    forwarders: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Net {
    fn new(agents: &[(&str, &str)], hosts: &[(&str, &str)]) -> Arc<Net> {
        let net = Arc::new(Net::default());
        let own = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        *net.agents.lock().unwrap() = own(agents);
        *net.hosts.lock().unwrap() = own(hosts);
        net
    }

    fn note(&self, path: &'static str, from: &str, f: &pb::CallRelayFrame) {
        self.log.lock().unwrap().push((path, from.into(), crate::frames::call_relay_out(f).unwrap()));
    }

    /// What went on `path`, as (sending node, op, agent, n).
    fn went(&self, path: &str) -> Vec<(String, String, String, u64)> {
        let log = self.log.lock().unwrap();
        log.iter()
            .filter(|(p, _, _)| *p == path)
            .map(|(_, from, v)| {
                let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                (from.clone(), s("op"), s("agent"), v["n"].as_u64().unwrap_or(0))
            })
            .collect()
    }

    fn core_frame(&self, op: &str) -> Value {
        let log = self.log.lock().unwrap();
        log.iter().find(|(p, _, v)| *p == "core" && v["op"] == op).map(|(_, _, v)| v.clone()).unwrap()
    }

    /// Every direct stream drops, losing what's in it.
    fn cut(&self) {
        for f in self.forwarders.lock().unwrap().drain(..) {
            f.abort();
        }
    }

    /// Whether `agent`'s session is direct: the host has acked its hello.
    fn direct_for(&self, agent: &str) -> bool {
        self.went("direct").iter().any(|(_, op, a, _)| op == "ack" && a == agent)
    }
}

struct NetWire {
    net: Arc<Net>,
    me: String,
}

impl Wire for NetWire {
    fn send(&self, f: pb::CallRelayFrame) -> bool {
        let hosts = matches!(f.op, Some(cr::Op::Join(_) | cr::Op::Say(_) | cr::Op::Interrupt(_) | cr::Op::Leave(_)));
        let to = if hosts {
            self.net.agents.lock().unwrap().get(&f.agent.name).cloned()
        } else {
            self.net.hosts.lock().unwrap().get(&f.call.id).cloned()
        };
        self.net.note("core", &self.me, &f);
        let inbox = to.and_then(|to| self.net.inboxes.lock().unwrap().get(&to).cloned());
        inbox.is_some_and(|i| i.send(f).is_ok())
    }

    fn is_here<'a>(&'a self, handle: &'a str) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move { Ok(self.net.agents.lock().unwrap().get(handle) == Some(&self.me)) })
    }
}

struct NetDirect {
    net: Arc<Net>,
    me: String,
}

fn forward(
    net: Arc<Net>,
    from: String,
    mut rx: mpsc::UnboundedReceiver<pb::CallRelayFrame>,
    tx: mpsc::UnboundedSender<pb::CallRelayFrame>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(f) = rx.recv().await {
            net.note("direct", &from, &f);
            if tx.send(f).is_err() {
                return;
            }
        }
    })
}

impl Direct for NetDirect {
    fn path(&self) -> BoxFuture<'_, Option<pb::DirectPath>> {
        Box::pin(async move { Some(pb::DirectPath { iroh: Some(self.me.clone()), ..Default::default() }) })
    }

    fn dial<'a>(&'a self, to: &'a pb::DirectPath) -> BoxFuture<'a, Result<Pipe, String>> {
        Box::pin(async move {
            let host = to.iroh.clone().unwrap();
            let relay = self.net.relays.lock().unwrap().get(&host).and_then(|r| r.upgrade()).ok_or("no such node")?;
            let (mine, from_me) = mpsc::unbounded_channel();
            let (theirs, from_them) = mpsc::unbounded_channel();
            let (to_host, host_in) = mpsc::unbounded_channel();
            let (to_me, my_in) = mpsc::unbounded_channel();
            let mut fw = self.net.forwarders.lock().unwrap();
            fw.push(forward(self.net.clone(), self.me.clone(), from_me, to_host));
            fw.push(forward(self.net.clone(), host, from_them, to_me));
            drop(fw);
            relay.accept(Pipe { tx: theirs, rx: host_in });
            Ok(Pipe { tx: mine, rx: my_in })
        })
    }
}

/// A node on the net: its relay, taking core's frames in order, with (or without) the direct path.
fn node(net: &Arc<Net>, name: &str, local: Arc<Local0>, direct: bool) -> Arc<Relay> {
    let relay = Relay::new(Arc::new(NetWire { net: net.clone(), me: name.into() }), local);
    if direct {
        relay.set_direct(Arc::new(NetDirect { net: net.clone(), me: name.into() }));
    }
    let (tx, mut rx) = mpsc::unbounded_channel::<pb::CallRelayFrame>();
    net.inboxes.lock().unwrap().insert(name.into(), tx);
    net.relays.lock().unwrap().insert(name.into(), Arc::downgrade(&relay));
    let r = relay.clone();
    tokio::spawn(async move {
        while let Some(f) = rx.recv().await {
            r.clone().take(f);
        }
    });
    relay
}

fn note_text(live: i64, seq: i64, text: &str) -> LiveNote {
    LiveNote::Text(AgentsTextRequest { live: wire::run_id(live).into(), seq, text: text.into(), ..Default::default() })
}

/// The engine's texts, in the order it heard them.
fn texts(heard: &Heard) -> Vec<(i64, String)> {
    heard.lock().unwrap().iter().filter(|(k, ..)| k == "text").map(|(_, _, seq, t)| (*seq, t.clone())).collect()
}

/// A session goes direct once it's joined: the join brings the host's path and a 32-byte secret through core, the
/// agent's node says hello on a stream to it, the host acks, and from then on the session's words go on the stream,
/// never through core. hello and ack never go through core.
#[tokio::test]
async fn a_session_goes_direct_once_joined() {
    let net = Net::new(&[("irohnix", "nixos")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), true);
    let local = Arc::new(Local0::default());
    let _agent = node(&net, "nixos", local.clone(), true);
    let (out, heard) = engine();
    let joined = host.join(host_join("irohnix"), out).await.unwrap();
    assert_eq!(joined.live.id, "run_900");
    let join = net.core_frame("join");
    assert_eq!((join["n"].clone(), join["direct"].clone()), (json!(1), json!({"iroh": "mac"})));
    let secret = match crate::frames::call_relay(&join).unwrap().op {
        Some(cr::Op::Join(j)) => j.secret.clone(),
        _ => None,
    };
    assert_eq!(secret.map(|s| s.len()), Some(32), "a 32-byte secret");
    assert_eq!(net.core_frame("joined")["n"], 1);
    until("direct", || net.direct_for("irohnix")).await;

    host.say(900, "And the tests?".into(), vec![]).await.unwrap();
    until("said", || local.did().len() == 2).await;
    assert_eq!(local.did()[1], "say 900 And the tests?");
    let out = local.out(900);
    out(note_text(900, 0, "All "));
    out(note_text(900, 1, "green."));
    until("heard", || texts(&heard).len() == 2).await;
    assert_eq!(texts(&heard), [(0i64, "All ".to_string()), (1, "green.".to_string())]);

    let core: Vec<String> = net.went("core").into_iter().map(|(_, op, ..)| op).collect();
    assert_eq!(core, ["join", "joined"], "only the join and its answer went through core");
    let direct = net.went("direct");
    let ops: Vec<&str> = direct.iter().filter(|(_, op, ..)| op != "ack").map(|(_, op, ..)| op.as_str()).collect();
    assert_eq!(ops, ["hello", "say", "text", "text"]);
    let numbered: Vec<(String, u64)> =
        direct.iter().filter(|(_, op, ..)| op != "ack" && op != "hello").map(|(f, _, _, n)| (f.clone(), *n)).collect();
    let want: Vec<(String, u64)> = vec![("mac".into(), 2), ("nixos".into(), 2), ("nixos".into(), 3)];
    assert_eq!(numbered, want, "each side counts on");
}

/// The direct stream drops mid-turn, losing what was in it: each side sends what it hadn't had acked through core and
/// carries on there, and every word arrives once, in order, on both sides.
#[tokio::test]
async fn a_dropped_stream_falls_back_to_core_with_nothing_lost_or_doubled() {
    let net = Net::new(&[("irohnix", "nixos")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), true);
    let local = Arc::new(Local0::default());
    let _agent = node(&net, "nixos", local.clone(), true);
    let (out, heard) = engine();
    host.join(host_join("irohnix"), out).await.unwrap();
    until("direct", || net.direct_for("irohnix")).await;
    let say = local.out(900);
    for seq in 0..5 {
        say(note_text(900, seq, &format!("w{seq} ")));
    }
    host.say(900, "One".into(), vec![]).await.unwrap();
    // the stream drops with those still in it
    net.cut();
    for seq in 5..10 {
        say(note_text(900, seq, &format!("w{seq} ")));
        tokio::task::yield_now().await;
    }
    host.say(900, "Two".into(), vec![]).await.unwrap();
    until("all heard", || texts(&heard).len() >= 10).await;
    until("both said", || local.did().len() >= 3).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let want: Vec<(i64, String)> = (0..10).map(|s| (s, format!("w{s} "))).collect();
    assert_eq!(texts(&heard), want, "each word once, in order");
    assert_eq!(local.did()[1..], ["say 900 One", "say 900 Two"]);
    let after: Vec<(String, String)> = net.went("core").into_iter().skip(2).map(|(from, op, ..)| (from, op)).collect();
    assert!(
        after.iter().any(|(f, op)| f == "nixos" && op == "text"),
        "the agent's words went on through core: {after:?}"
    );
    assert!(after.iter().any(|(f, op)| f == "mac" && op == "say"), "and the host's: {after:?}");
}

/// A stream whose hello has the wrong secret, or is for no session here, is closed without an ack, and the session
/// carries on through core.
#[tokio::test]
async fn a_hello_with_the_wrong_secret_is_refused() {
    let net = Net::new(&[("irohnix", "nixos")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), true);
    let local = Arc::new(Local0::default());
    // this agent's node never dials: the stream below is the only one
    let _agent = node(&net, "nixos", local.clone(), false);
    let (out, heard) = engine();
    host.join(host_join("irohnix"), out).await.unwrap();
    let key: Key = ("call_2".into(), "irohnix".into());
    for (who, secret) in [(key.clone(), vec![7u8; 32]), (("call_2".into(), "nobody".into()), vec![7u8; 32])] {
        let (tx, host_in) = mpsc::unbounded_channel();
        let (theirs, mut back) = mpsc::unbounded_channel();
        host.accept(Pipe { tx: theirs, rx: host_in });
        tx.send(frame(&who, cr::Hello { secret, ..Default::default() })).unwrap();
        let answer = tokio::time::timeout(Duration::from_secs(1), back.recv()).await.expect("closed at once");
        assert!(answer.is_none(), "no ack for {who:?}: {answer:?}");
    }
    host.say(900, "Still there?".into(), vec![]).await.unwrap();
    until("said through core", || local.did().len() == 2).await;
    local.out(900)(note_text(900, 0, "Yes."));
    until("heard through core", || texts(&heard).len() == 1).await;
    assert!(net.went("direct").is_empty());
}

/// Agents on two machines in one call: each session has its own stream to the host, and each one's words go to its
/// own engine session, and the host's to its own machine.
#[tokio::test]
async fn agents_on_two_machines_go_direct_at_once() {
    let net = Net::new(&[("irohnix", "nixos"), ("nixbot", "air")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), true);
    let nixos = Arc::new(Local0::default());
    let air = Arc::new(Local0 { next: AtomicI64::new(10), ..Default::default() });
    let _a = node(&net, "nixos", nixos.clone(), true);
    let _b = node(&net, "air", air.clone(), true);
    let ((out_a, heard_a), (out_b, heard_b)) = (engine(), engine());
    let (a, b) = tokio::join!(host.join(host_join("irohnix"), out_a), host.join(host_join("nixbot"), out_b));
    assert_eq!((a.unwrap().live.id.clone(), b.unwrap().live.id.clone()), ("run_900".into(), "run_910".into()));
    until("both direct", || net.direct_for("irohnix") && net.direct_for("nixbot")).await;
    host.say(900, "To nixos".into(), vec![]).await.unwrap();
    host.say(910, "To the Air".into(), vec![]).await.unwrap();
    until("each said", || nixos.did().len() == 2 && air.did().len() == 2).await;
    assert_eq!((nixos.did()[1].as_str(), air.did()[1].as_str()), ("say 900 To nixos", "say 910 To the Air"));
    nixos.out(900)(note_text(900, 0, "From nixos"));
    air.out(910)(note_text(910, 0, "From the Air"));
    until("each heard", || texts(&heard_a).len() == 1 && texts(&heard_b).len() == 1).await;
    assert_eq!((texts(&heard_a)[0].1.as_str(), texts(&heard_b)[0].1.as_str()), ("From nixos", "From the Air"));
    let core: Vec<String> = net.went("core").into_iter().map(|(_, op, ..)| op).collect();
    assert_eq!(core.iter().filter(|op| *op == "say" || *op == "text").count(), 0, "none of it through core: {core:?}");
}

/// The stream over real iroh endpoints on this machine: the host's ALPN takes an agent's node's connection, frames go
/// length-prefixed both ways, the session's hello is acked, the host's say comes on it, and a word sent back on it
/// reaches the engine and is acked.
#[tokio::test(flavor = "multi_thread")]
async fn the_direct_stream_works_over_iroh() {
    use crate::irohpaths::{Iroh, Mode};
    let net = Net::new(&[("irohnix", "nixos")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), true);
    // the agent's node dials by hand below, over iroh
    let _agent = node(&net, "nixos", Arc::new(Local0::default()), false);
    let (out, heard) = engine();
    host.join(host_join("irohnix"), out).await.unwrap();
    let secret = match crate::frames::call_relay(&net.core_frame("join")).unwrap().op {
        Some(cr::Op::Join(j)) => j.secret.clone().unwrap(),
        other => panic!("{other:?}"),
    };
    let start = |also: Vec<crate::irohpaths::Also>| async move {
        let local = Mode::Local(std::net::SocketAddr::from(([127, 0, 0, 1], 0)));
        let on: Arc<dyn Fn(crate::direct::Wire, String, crate::direct::Conn, crate::direct::Proto) + Send + Sync> =
            Arc::new(|_, _, _, _| {});
        Iroh::start(&local, ::iroh::SecretKey::generate(), Arc::default(), on, Arc::new(|| {}), also).await.unwrap()
    };
    let h = start(vec![super::iroh::also(Arc::downgrade(&host))]).await;
    let a = start(vec![]).await;
    let addr = ::iroh::EndpointAddr::new(h.endpoint.id()).with_ip_addr(h.endpoint.bound_sockets()[0]);
    let conn = a.endpoint.connect(addr, ALPN).await.unwrap();
    let (send, recv) = conn.open_bi().await.unwrap();
    let mut pipe = super::iroh::pipe(send, recv);
    let key: Key = ("call_2".into(), "irohnix".into());
    pipe.tx.send(frame(&key, cr::Hello { secret, ..Default::default() })).unwrap();
    let within = Duration::from_secs(5);
    let ack = tokio::time::timeout(within, pipe.rx.recv()).await.unwrap().unwrap();
    assert!(matches!(ack.op, Some(cr::Op::Ack(_))), "{ack:?}");

    host.say(900, "Over iroh?".into(), vec![]).await.unwrap();
    let say = tokio::time::timeout(within, pipe.rx.recv()).await.unwrap().unwrap();
    assert_eq!(
        crate::frames::call_relay_out(&say).unwrap(),
        json!({"t": "call_relay", "call": "call_2", "agent": "irohnix", "n": 2, "op": "say", "text": "Over iroh?"})
    );
    // the agent's node's joined was its 1, through core: its next goes on the stream
    let mut text = frame(&key, cr::Text { seq: 0, text: "Yes.".into(), ..Default::default() });
    text.n = 2;
    pipe.tx.send(text).unwrap();
    until("heard over iroh", || texts(&heard).len() == 1).await;
    assert_eq!(texts(&heard)[0].1, "Yes.");
    let acked = loop {
        let f = tokio::time::timeout(within, pipe.rx.recv()).await.unwrap().unwrap();
        if let Some(cr::Op::Ack(a)) = f.op {
            if a.n == 2 {
                break a.n;
            }
        }
    };
    assert_eq!(acked, 2, "the host acks what it took");
}

/// A frame for a session the node no longer has is dropped and never answered, on both sides: a late joined, word or
/// left at the host, a late say or leave at the agent's node.
#[tokio::test]
async fn a_frame_for_a_session_that_is_over_is_dropped_never_answered() {
    let net = Net::new(&[("irohnix", "nixos")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), false);
    let local = Arc::new(Local0::default());
    let agent = node(&net, "nixos", local.clone(), false);
    let (out, heard) = engine();
    host.join(host_join("irohnix"), out).await.unwrap();
    // it ends: the host takes it out, and the agent's node leaves and says so
    host.leave(900, "done".into()).await.unwrap();
    until("leave taken", || local.did().len() == 2).await;
    local.out(900)(LiveNote::Left(AgentsLeftRequest {
        live: wire::run_id(900).into(),
        seq: 0,
        reason: agents_left_request::Reason::REASON_LEFT.into(),
        ..Default::default()
    }));
    until("left heard", || heard.lock().unwrap().iter().any(|(k, ..)| k == "left")).await;
    let (sent, did, heard_n) = (net.went("core").len(), local.did().len(), heard.lock().unwrap().len());

    let late = |op: Value, n: u64| {
        let mut f = from_core(op);
        f.n = n;
        f
    };
    host.clone().take(late(json!({"op": "joined", "live": "run_900"}), 1));
    host.clone().take(late(json!({"op": "text", "seq": 9, "text": "late"}), 7));
    host.clone().take(late(json!({"op": "left", "seq": 10, "reason": "left"}), 8));
    agent.clone().take(late(json!({"op": "say", "text": "late"}), 5));
    agent.clone().take(late(json!({"op": "leave"}), 6));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(net.went("core").len(), sent, "nothing answered");
    assert_eq!(local.did().len(), did, "the agent's node did nothing");
    assert_eq!(heard.lock().unwrap().len(), heard_n, "the engine heard nothing");
}

// ------------------------------------------------------------------ what's shared (VOICE-33)

/// A call's one share, a screen, with one small frame.
struct OneShare(Vec<call_sight::Live>, tokio_tungstenite::tungstenite::Bytes);

impl call_sight::Shares for OneShare {
    fn live(&self) -> Vec<call_sight::Live> {
        self.0.clone()
    }
    fn at_or_before(&self, share: &str, _: i64) -> Option<call_sight::Frame> {
        self.newest(share)
    }
    fn newest(&self, _: &str) -> Option<call_sight::Frame> {
        Some(call_sight::Frame { ms: 1000, jpeg: self.1.clone() })
    }
}

/// What agents see on the call's node, with `call`'s one share.
fn sight_for(call: &str) -> Arc<Sight> {
    let pic = call_sight::Picture { w: 64, h: 36, rgb: vec![128; 64 * 36 * 3] };
    let live = call_sight::Live {
        id: "share_1".into(),
        handle: "james".into(),
        kind: call_sight::Kind::Screen,
        title: "Display 1".into(),
        changed_ms: Some(1000),
    };
    let store: Arc<dyn call_sight::Shares> = Arc::new(OneShare(vec![live], pic.jpeg(90).unwrap().into()));
    let (sight, call) = (Sight::new(), call.to_string());
    sight.set_stores(Arc::new(move |c: &str| (c == call).then(|| store.clone())));
    sight
}

const CAPTION: &str = "[james's screen, \"Display 1\" (share_1), as they spoke at 12:03:05]";

fn shown() -> Vec<cr::Shown> {
    vec![cr::Shown { caption: CAPTION.into(), jpeg: Some(vec![0xff, 0xd8, 0xff, 0xd9]), ..Default::default() }]
}

/// Whether a frame through core carried anything of what's shared.
fn core_shows(net: &Net) -> Vec<Value> {
    let log = net.log.lock().unwrap();
    log.iter()
        .filter(|(p, _, v)| *p == "core" && (v.get("shown").is_some() || v["op"] == "look" || v["op"] == "looked"))
        .map(|(_, _, v)| v.clone())
        .collect()
}

/// A say's frames go to an agent on another machine on the direct stream, and never through core.
#[tokio::test]
async fn a_say_s_frames_go_on_the_direct_stream_only() {
    let net = Net::new(&[("irohnix", "nixos")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), true);
    let local = Arc::new(Local0::default());
    let _agent = node(&net, "nixos", local.clone(), true);
    let (out, _heard) = engine();
    host.join(host_join("irohnix"), out).await.unwrap();
    until("direct", || net.direct_for("irohnix")).await;
    assert!(host.sees(900));
    host.say(900, "james: what's this?".into(), shown()).await.unwrap();
    until("said", || local.did().len() == 2).await;
    assert_eq!(local.did()[1], format!("say 900 james: what's this? | {CAPTION} +jpeg"));
    let core: Vec<String> = net.went("core").into_iter().map(|(_, op, ..)| op).collect();
    assert_eq!(core, ["join", "joined"]);
}

/// With no direct stream, a say goes through core without its frames: the line that they can't reach the agent comes
/// before its words.
#[tokio::test]
async fn through_core_a_say_s_frames_become_a_line() {
    let net = Net::new(&[("irohnix", "nixos")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), true);
    let local = Arc::new(Local0::default());
    let _agent = node(&net, "nixos", local.clone(), false);
    let (out, _heard) = engine();
    host.join(host_join("irohnix"), out).await.unwrap();
    assert!(!host.sees(900), "no direct stream: frames can't reach it");
    host.say(900, "james: what's this?".into(), shown()).await.unwrap();
    until("said", || local.did().len() == 2).await;
    let line = "[james is sharing their screen, but it can't reach you right now]";
    assert_eq!(local.did()[1], format!("say 900 {line}\njames: what's this?"));
    assert_eq!(core_shows(&net), Vec::<Value>::new());
}

/// A stream that drops with a say and its frame in it: the resend through core carries the words with the line, never
/// the frame, and the agent takes the say once.
#[tokio::test]
async fn a_dropped_stream_s_resend_carries_no_frames() {
    let net = Net::new(&[("irohnix", "nixos")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), true);
    let local = Arc::new(Local0::default());
    let _agent = node(&net, "nixos", local.clone(), true);
    let (out, _heard) = engine();
    host.join(host_join("irohnix"), out).await.unwrap();
    until("direct", || net.direct_for("irohnix")).await;
    host.say(900, "james: what's this?".into(), shown()).await.unwrap();
    net.cut();
    host.say(900, "james: and now?".into(), shown()).await.unwrap();
    until("both said", || local.did().len() >= 3).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let did = local.did();
    assert_eq!(did.len(), 3, "each once: {did:?}");
    assert!(did[1].starts_with("say 900 ") && did[1].contains("james: what's this?"), "{did:?}");
    assert_eq!(did[2], "say 900 [james is sharing their screen, but it can't reach you right now]\njames: and now?");
    assert_eq!(core_shows(&net), Vec::<Value>::new());
    assert!(!host.sees(900), "on core from now on");
}

/// An agent on another machine looks on the direct stream: the call's node answers from the call's shares, both
/// unnumbered, and neither goes through core; a second look inside 2 s is too soon.
#[tokio::test]
async fn a_relayed_agent_looks_on_the_direct_stream() {
    let net = Net::new(&[("irohnix", "nixos")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), true);
    host.set_sight(sight_for("call_2"));
    let agent = node(&net, "nixos", Arc::new(Local0::default()), true);
    let (out, _heard) = engine();
    host.join(host_join("irohnix"), out).await.unwrap();
    until("direct", || net.direct_for("irohnix")).await;
    let away: &dyn call_sight::Away = &*agent;
    assert!(away.look(901, cr::Look::default()).is_none(), "no such session here");
    let got = away.look(900, cr::Look::default()).unwrap().await.unwrap();
    assert_eq!(got.len(), 1);
    assert!(got[0].caption.starts_with("[james's screen, \"Display 1\" (share_1), at "), "{}", got[0].caption);
    let pic = call_sight::Picture::decode(got[0].jpeg.as_ref().unwrap()).unwrap();
    assert_eq!((pic.w, pic.h), (64, 36));
    let again = away.look(900, cr::Look::default()).unwrap().await;
    assert_eq!(again.map(|s| s.len()), Err(call_sight::TOO_SOON.to_string()));
    let looks: Vec<(String, String, u64)> = net
        .went("direct")
        .into_iter()
        .filter(|(_, op, ..)| op.starts_with("look"))
        .map(|(from, op, _, n)| (from, op, n))
        .collect();
    let want: Vec<(String, String, u64)> = [("nixos", "look"), ("mac", "looked")]
        .repeat(2)
        .into_iter()
        .map(|(f, op)| (f.to_string(), op.to_string(), 0))
        .collect();
    assert_eq!(looks, want);
    assert_eq!(core_shows(&net), Vec::<Value>::new());
}

/// With no direct stream, a look is answered at once that what's shared can't reach it, and nothing goes through core.
#[tokio::test]
async fn a_look_with_no_direct_stream_can_t_reach() {
    let net = Net::new(&[("irohnix", "nixos")], &[("call_2", "mac")]);
    let host = node(&net, "mac", Arc::new(Local0::default()), true);
    host.set_sight(sight_for("call_2"));
    let agent = node(&net, "nixos", Arc::new(Local0::default()), false);
    let (out, _heard) = engine();
    host.join(host_join("irohnix"), out).await.unwrap();
    let away: &dyn call_sight::Away = &*agent;
    let got = away.look(900, cr::Look::default()).unwrap().await;
    assert!(got.unwrap_err().contains("can't reach you"));
    assert_eq!(core_shows(&net), Vec::<Value>::new());
}
