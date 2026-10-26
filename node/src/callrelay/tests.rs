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

    fn say(&self, live: i64, text: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.did.lock().unwrap().push(format!("say {live} {text}"));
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
                format!("{} {:?}", n.name, n.state.as_known().unwrap()),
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
        thread: 21260,
        call: Some("call_2".into()),
        instructions: Some("You're in a call in #pm-voice.".into()),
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
        json!({"t": "call_relay", "call": "call_2", "agent": "irohnix", "op": "join",
               "instructions": "You're in a call in #pm-voice.", "effort": "low"})
    );
    relay
        .clone()
        .take(from_core(json!({"op": "joined", "live": "run_812", "voice": "am_michael", "voice_speed": 1.1})));
    let joined = joining.await.unwrap().unwrap();
    assert_eq!(
        (joined.live.value.as_str(), joined.voice.as_deref(), joined.voice_speed),
        ("run_812", Some("am_michael"), Some(1.1))
    );
    assert!(local.did().is_empty(), "nothing ran here: {:?}", local.did());

    relay.say(812, "What did the build say?".into()).await.unwrap();
    relay.interrupt(812).await.unwrap();
    for f in [
        json!({"op": "text", "seq": 0, "text": "It passed, "}),
        json!({"op": "tool", "seq": 1, "name": "get_run", "state": "start"}),
        json!({"op": "tool", "seq": 2, "name": "get_run", "state": "end"}),
        json!({"op": "turn", "seq": 3, "text": "It passed, all 32.", "interrupted": true}),
    ] {
        relay.clone().take(from_core(f));
    }
    relay.leave(812, "the engine took it out".into()).await.unwrap();
    relay.clone().take(from_core(json!({"op": "left", "seq": 4, "reason": "left"})));
    let ops: Vec<Value> = core.sent().iter().skip(1).map(|f| f["op"].clone()).collect();
    assert_eq!(ops, ["say", "interrupt", "leave"]);
    assert_eq!(core.sent()[1]["text"], "What did the build say?");
    assert_eq!(
        heard.lock().unwrap().clone(),
        [
            ("text".into(), 812, 0, "It passed, ".into()),
            ("tool".into(), 812, 1, "get_run STATE_START".into()),
            ("tool".into(), 812, 2, "get_run STATE_END".into()),
            ("turn".into(), 812, 3, "It passed, all 32. true".into()),
            ("left".into(), 812, 4, "REASON_LEFT ".into()),
        ]
    );
    // gone: what's said to it now is this machine's to refuse, and its words go nowhere
    relay.say(812, "still there?".into()).await.unwrap();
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
    assert_eq!(joined.live.value, "run_900");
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
    assert_eq!((sent[3]["op"].clone(), sent[3]["interrupted"].clone()), (json!("turn"), json!(false)));
    assert_eq!(
        sent[4],
        json!({"t": "call_relay", "call": "call_2", "agent": "irohnix", "op": "left", "seq": 3, "reason": "stopped"})
    );
    // gone: a say for it starts nothing
    relay.clone().take(from_core(json!({"op": "say", "text": "Hello?"})));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(local.did().len(), 4);

    let local = Arc::new(Local0 { refuse: Some("@irohnix's client can't join a call".into()), ..Default::default() });
    let core = Core0::new(true);
    let relay = Relay::new(core.clone(), local.clone());
    relay.clone().take(from_core(json!({"op": "join"})));
    until("left sent", || !core.sent().is_empty()).await;
    assert_eq!(
        core.sent()[0],
        json!({"t": "call_relay", "call": "call_2", "agent": "irohnix", "op": "left", "seq": 0, "reason": "refused",
               "error": "@irohnix's client can't join a call"})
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
    joined.agent = "nixbot".into();
    relay.clone().take(joined);
    joining.await.unwrap().unwrap();
    let mut text = from_core(json!({"op": "text", "seq": 4, "text": "Yes"}));
    text.agent = "nixbot".into();
    relay.clone().take(text);
    let mut here = from_core(json!({"op": "join"}));
    here.call = pb::CallId { value: "call_9".into(), ..Default::default() }.into();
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
