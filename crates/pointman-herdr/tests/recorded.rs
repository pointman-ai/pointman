//! The typed calls against frames recorded from a real herdr 0.9.0, through the stand-in socket:
//! each helper sends what the recording sent (checked against the schema too) and decodes what
//! herdr answered.

mod common;

use std::future::Future;
use std::sync::{Arc, Mutex};

use common::{params, recorded, schema, Mock, Reply};
use pointman_herdr::*;
use serde_json::{json, Value};

/// Run `f` against a stand-in that answers with the recorded exchange `name`; return what `f`
/// returned and the params the client sent.
async fn run<F, Fut, T>(name: &str, f: F) -> (T, Value)
where
    F: FnOnce(Client) -> Fut,
    Fut: Future<Output = T>,
{
    let frames = recorded(name).frames;
    let sent = Arc::new(Mutex::new(Value::Null));
    let seen = sent.clone();
    let mock = Mock::start(move |req, _| {
        *seen.lock().unwrap() = req.clone();
        Reply::Lines(frames.clone())
    });
    let out = f(mock.client()).await;
    let req = sent.lock().unwrap().clone();
    (out, req)
}

/// The client sent the recorded method and params: every recorded key with the same value, any
/// extra key one the schema has, and every key the schema requires.
fn assert_sent(name: &str, sent: &Value) {
    let rec = recorded(name).request;
    let method = rec["method"].as_str().unwrap();
    assert_eq!(sent["method"], method, "{name}");
    assert!(sent["id"].as_str().is_some_and(|id| id.starts_with("mb-")), "{name}: id {}", sent["id"]);
    let schema = schema();
    let shape = &schema["methods"][method];
    let props: Vec<&str> = shape["properties"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    let sent_params = sent["params"].as_object().unwrap_or_else(|| panic!("{name}: params isn't an object"));
    for (k, v) in rec["params"].as_object().unwrap() {
        assert_eq!(sent_params.get(k), Some(v), "{name}: param {k}");
    }
    for k in sent_params.keys() {
        assert!(props.contains(&k.as_str()), "{name}: {k} isn't in the schema for {method}");
    }
    for k in shape["required"].as_array().unwrap() {
        assert!(sent_params.contains_key(k.as_str().unwrap()), "{name}: missing required {k}");
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap().to_string()
}

#[tokio::test]
async fn ping_and_snapshot() {
    let (pong, sent) = run("ping", |c| async move { c.ping().await }).await;
    assert_sent("ping", &sent);
    let pong = pong.unwrap();
    assert_eq!((pong.version.as_str(), pong.protocol), ("0.9.0", 22));
    let caps = pong.capabilities.unwrap();
    assert!(caps.live_handoff && caps.health_check);

    let (snap, sent) = run("session_snapshot", |c| async move { c.session_snapshot().await }).await;
    assert_sent("session_snapshot", &sent);
    let snap = snap.unwrap();
    assert_eq!(snap.protocol, 22);
    assert!(
        !snap.workspaces.is_empty() && !snap.panes.is_empty() && !snap.agents.is_empty() && !snap.layouts.is_empty()
    );
    assert!(snap.focused_pane_id.is_some());
}

#[tokio::test]
async fn workspaces_and_tabs() {
    let p = params("workspace_create");
    let create = WorkspaceCreate {
        label: Some(s(&p["label"])),
        cwd: Some(s(&p["cwd"])),
        env: [("MB_SESSION".to_string(), "fixture".to_string())].into(),
        focus: false,
    };
    let (ws, sent) = run("workspace_create", |c| async move { c.workspace_create(&create).await }).await;
    assert_sent("workspace_create", &sent);
    let ws = ws.unwrap();
    assert_eq!(ws.workspace.label, "fixture");
    assert_eq!(ws.tab.workspace_id, ws.workspace.workspace_id);
    assert_eq!(ws.root_pane.tab_id, ws.tab.tab_id);
    assert_eq!(ws.root_pane.cwd.as_deref(), Some("/private/tmp"));
    assert_eq!(ws.root_pane.agent_status, AgentStatus::Unknown);
    let wid = ws.workspace.workspace_id.clone();

    let (list, sent) = run("workspace_list", |c| async move { c.workspace_list().await }).await;
    assert_sent("workspace_list", &sent);
    assert!(list.unwrap().iter().any(|w| w.workspace_id == wid));

    let w = wid.clone();
    let (got, sent) = run("workspace_get", |c| async move { c.workspace_get(&w).await }).await;
    assert_sent("workspace_get", &sent);
    assert_eq!(got.unwrap().label, "fixture");

    let tc = TabCreate { workspace_id: Some(wid.clone()), label: Some("second".into()), ..Default::default() };
    let (tab, sent) = run("tab_create", |c| async move { c.tab_create(&tc).await }).await;
    assert_sent("tab_create", &sent);
    let tab = tab.unwrap();
    assert_eq!(tab.tab.label, "second");
    assert_eq!(tab.root_pane.tab_id, tab.tab.tab_id);

    let w = wid.clone();
    let (tabs, sent) = run("tab_list", |c| async move { c.tab_list(Some(&w)).await }).await;
    assert_sent("tab_list", &sent);
    assert_eq!(tabs.unwrap().len(), 2);

    let t = s(&params("tab_close")["tab_id"]);
    let (closed, sent) = run("tab_close", |c| async move { c.tab_close(&t).await }).await;
    assert_sent("tab_close", &sent);
    closed.unwrap();

    let (closed, sent) = run("workspace_close", |c| async move { c.workspace_close(&wid).await }).await;
    assert_sent("workspace_close", &sent);
    closed.unwrap();
}

#[tokio::test]
async fn panes() {
    let p = params("pane_split");
    let split = PaneSplit {
        target_pane_id: Some(s(&p["target_pane_id"])),
        direction: SplitDirection::Right,
        cwd: Some("/tmp".into()),
        ..Default::default()
    };
    let (pane, sent) = run("pane_split", |c| async move { c.pane_split(&split).await }).await;
    assert_sent("pane_split", &sent);
    let pane = pane.unwrap();
    assert!(pane.pane_id.starts_with(&pane.workspace_id));
    assert!(pane.scroll.is_some());

    let w = s(&params("pane_list")["workspace_id"]);
    let (list, sent) = run("pane_list", |c| async move { c.pane_list(Some(&w)).await }).await;
    assert_sent("pane_list", &sent);
    assert_eq!(list.unwrap().len(), 3, "two in the first tab, one in the second");

    let pid = s(&params("pane_get")["pane_id"]);
    let id = pid.clone();
    let (got, sent) = run("pane_get", |c| async move { c.pane_get(&id).await }).await;
    assert_sent("pane_get", &sent);
    assert_eq!(got.unwrap().pane_id, pid);

    let rp = params("pane_rename");
    let id = s(&rp["pane_id"]);
    let (renamed, sent) =
        run("pane_rename", |c| async move { c.pane_rename(&id, Some("Board agent @scene")).await }).await;
    assert_sent("pane_rename", &sent);
    assert_eq!(renamed.unwrap().label.as_deref(), Some("Board agent @scene"));

    let id = pid.clone();
    let (info, sent) = run("pane_process_info", |c| async move { c.pane_process_info(&id).await }).await;
    assert_sent("pane_process_info", &sent);
    let info = info.unwrap();
    assert!(info.shell_pid.is_some());
    assert_eq!(info.foreground_processes[0].argv0.as_deref(), Some("sh"));

    let text = s(&params("pane_send_text")["text"]);
    let id = pid.clone();
    let (r, sent) = run("pane_send_text", |c| async move { c.pane_send_text(&id, &text).await }).await;
    assert_sent("pane_send_text", &sent);
    r.unwrap();

    let id = pid.clone();
    let (r, sent) = run("pane_send_keys", |c| async move { c.pane_send_keys(&id, &["enter"]).await }).await;
    assert_sent("pane_send_keys", &sent);
    r.unwrap();

    let id = pid.clone();
    let (r, sent) = run("pane_send_input", |c| async move { c.pane_run(&id, "echo SUB_$((1+1))").await }).await;
    assert_sent("pane_send_input", &sent);
    r.unwrap();

    let wait = PaneWaitForOutput::new(pid.clone(), OutputMatch::Substring("FIXTURE_42".into()), Some(5000));
    let (m, sent) = run("pane_wait_for_output", |c| async move { c.pane_wait_for_output(&wait).await }).await;
    assert_sent("pane_wait_for_output", &sent);
    let m = m.unwrap();
    assert_eq!(m.matched_line.as_deref(), Some("FIXTURE_42"));
    assert!(m.read.text.contains("FIXTURE_42"));

    let read = PaneRead::new(pid.clone(), ReadSource::RecentUnwrapped).lines(10);
    let (r, sent) = run("pane_read", |c| async move { c.pane_read(&read).await }).await;
    assert_sent("pane_read", &sent);
    let r = r.unwrap();
    assert_eq!((r.source, r.format), (ReadSource::RecentUnwrapped, ReadFormat::Text));
    assert!(r.text.contains("FIXTURE_42") && r.truncated);

    let report = ReportAgentSession {
        pane_id: s(&params("pane_report_agent_session")["pane_id"]),
        source: "herdr:claude".into(),
        agent: "claude".into(),
        agent_session_id: Some("0b6c3f1e-1111-2222-3333-444455556666".into()),
        session_start_source: Some("startup".into()),
        ..Default::default()
    };
    let (r, sent) =
        run("pane_report_agent_session", |c| async move { c.pane_report_agent_session(&report).await }).await;
    assert_sent("pane_report_agent_session", &sent);
    r.unwrap();

    let id = s(&params("pane_close")["pane_id"]);
    let (r, sent) = run("pane_close", |c| async move { c.pane_close(&id).await }).await;
    assert_sent("pane_close", &sent);
    r.unwrap();
}

#[tokio::test]
async fn agents() {
    let target = s(&params("agent_rename")["target"]);
    let t = target.clone();
    let (a, sent) = run("agent_rename", |c| async move { c.agent_rename(&t, Some("scene")).await }).await;
    assert_sent("agent_rename", &sent);
    let a = a.unwrap();
    assert_eq!(
        (a.name.as_deref(), a.agent.as_deref(), a.agent_status),
        (Some("scene"), Some("fixture"), AgentStatus::Idle)
    );

    let (list, sent) = run("agent_list", |c| async move { c.agent_list().await }).await;
    assert_sent("agent_list", &sent);
    assert_eq!(list.unwrap()[0].name.as_deref(), Some("scene"));

    let (a, sent) = run("agent_get", |c| async move { c.agent_get("scene").await }).await;
    assert_sent("agent_get", &sent);
    assert!(a.unwrap().agent_status.is_ready());

    let read = AgentRead::new("scene", ReadSource::Recent).lines(5);
    let (r, sent) = run("agent_read", |c| async move { c.agent_read(&read).await }).await;
    assert_sent("agent_read", &sent);
    assert_eq!(r.unwrap().source, ReadSource::Recent);

    let wait =
        AgentWait { target: "scene".into(), until: vec![AgentStatus::Idle, AgentStatus::Done], timeout_ms: Some(2000) };
    let (a, sent) = run("agent_wait", |c| async move { c.agent_wait(&wait).await }).await;
    assert_sent("agent_wait", &sent);
    assert_eq!(a.unwrap().agent_status, AgentStatus::Idle);

    // A session id from an official source is kept, and shows on the pane and the agent. On
    // 0.9.0 the report (agent "claude" over the custom "fixture" occupant) also cleared the name.
    let (list, _) = run("agent_list_with_session", |c| async move { c.agent_list().await }).await;
    let a = &list.unwrap()[0];
    let sess = a.agent_session.as_ref().unwrap();
    assert_eq!(
        (sess.source.as_str(), sess.agent.as_str(), sess.kind),
        ("herdr:claude", "claude", AgentSessionRefKind::Id)
    );
    assert_eq!(sess.value, "0b6c3f1e-1111-2222-3333-444455556666");
    assert_eq!(a.name, None);
    let (p, _) = run("pane_get_with_session", |c| async move { c.pane_get("x").await }).await;
    assert_eq!(p.unwrap().agent_session.unwrap().value, sess.value);
}

#[tokio::test]
async fn herdr_errors() {
    let cases: Vec<(&str, &str)> = vec![
        ("agent_wait_timeout", "timeout"),
        ("agent_explain_error", "agent_explain_unavailable"),
        ("agent_prompt_error", "agent_not_ready"),
        ("pane_not_found", "pane_not_found"),
        ("agent_rename_invalid", "invalid_agent_name"),
        ("events_wait_unsupported", "unsupported_event_wait_match"),
        ("unknown_method", "invalid_request"),
    ];
    for (name, code) in cases {
        let rec = recorded(name).request;
        let method = rec["method"].as_str().unwrap().to_string();
        let (r, sent) = run(name, |c| async move { c.call(&method, rec["params"].clone()).await }).await;
        let err = r.expect_err(name);
        assert_eq!(err.code(), Some(code), "{name}: {err}");
        assert!(!err.is_disconnect());
        assert_eq!(err.is_timeout(), code == "timeout", "{name}");
        assert_eq!(sent["params"], recorded(name).request["params"], "{name}");
    }
    // And through the typed helpers.
    let (r, _) = run("agent_prompt_error", |c| async move {
        c.agent_prompt(&AgentPrompt { target: "scene".into(), text: "hello".into(), wait: None }).await
    })
    .await;
    assert_eq!(r.unwrap_err().code(), Some("agent_not_ready"));
    let (r, _) = run("agent_explain_error", |c| async move { c.agent_explain("scene").await }).await;
    assert_eq!(r.unwrap_err().code(), Some("agent_explain_unavailable"));
}

#[tokio::test]
async fn events_wait_answers_with_the_event() {
    let m = EventMatch::PaneAgentStatusChanged {
        pane_id: s(&params("events_wait")["match_event"]["pane_id"]),
        agent_status: AgentStatus::Blocked,
    };
    let (e, sent) = run("events_wait", |c| async move { c.events_wait(&m, Some(3000)).await }).await;
    assert_sent("events_wait", &sent);
    match e.unwrap() {
        Event::PaneAgentStatusChanged(ch) => assert_eq!(ch.agent_status, AgentStatus::Blocked),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_recorded_lifecycle_subscription() {
    let rec = recorded("subscribe_lifecycle");
    let frames = rec.frames.clone();
    let sent = Arc::new(Mutex::new(Value::Null));
    let seen = sent.clone();
    let mock = Mock::start(move |req, _| {
        *seen.lock().unwrap() = req.clone();
        Reply::Lines(frames.clone())
    });
    let subs = vec![
        Subscription::WorkspaceCreated,
        Subscription::WorkspaceClosed,
        Subscription::TabCreated,
        Subscription::TabClosed,
        Subscription::PaneCreated,
        Subscription::PaneClosed,
        Subscription::PaneUpdated,
        Subscription::PaneExited,
        Subscription::PaneAgentDetected,
        Subscription::LayoutUpdated,
    ];
    let mut stream = mock.client().subscribe(&subs).await.unwrap();
    assert_eq!(sent.lock().unwrap()["params"], rec.request["params"]);
    let mut names = vec![];
    while let Some(n) = stream.next().await {
        match n {
            Notice::Event(e) => names.push(match e {
                Event::WorkspaceCreated(w) => {
                    assert_eq!(w.label, "fixture");
                    "workspace_created"
                }
                Event::WorkspaceClosed { workspace, .. } => {
                    assert!(workspace.is_some());
                    "workspace_closed"
                }
                Event::TabCreated(_) => "tab_created",
                Event::TabClosed { .. } => "tab_closed",
                Event::PaneCreated(_) => "pane_created",
                Event::PaneUpdated(p) => {
                    assert_eq!(p.agent.as_deref(), Some("fixture"));
                    "pane_updated"
                }
                Event::PaneClosed { .. } => "pane_closed",
                Event::PaneAgentDetected(a) => {
                    assert_eq!(a.agent.as_deref(), Some("fixture"));
                    "pane_agent_detected"
                }
                Event::LayoutUpdated(l) => {
                    assert!(l["tab_id"].is_string());
                    "layout_updated"
                }
                other => panic!("untyped {other:?}"),
            }),
            Notice::Disconnected(d) => {
                assert_eq!(d, Disconnect::Closed);
                names.push("disconnected");
            }
            Notice::Subscribed { .. } => panic!("an EventStream doesn't say Subscribed"),
        }
    }
    let expected: Vec<String> = rec.frames[1..]
        .iter()
        .map(|f| serde_json::from_str::<Value>(f).unwrap()["event"].as_str().unwrap().to_string())
        .chain(["disconnected".to_string()])
        .collect();
    assert_eq!(names, expected);
    assert!(stream.next().await.is_none());
}

#[tokio::test]
async fn a_recorded_pane_subscription() {
    let rec = recorded("subscribe_output");
    let p = &rec.request["params"]["subscriptions"];
    let pane = s(&p[0]["pane_id"]);
    let subs = vec![
        Subscription::PaneOutputMatched {
            pane_id: pane.clone(),
            source: ReadSource::RecentUnwrapped,
            matcher: OutputMatch::Regex("SUB_[0-9]+".into()),
            lines: None,
            strip_ansi: None,
        },
        Subscription::PaneAgentStatusChanged { pane_id: pane.clone(), agent_status: None },
    ];
    assert_eq!(serde_json::to_value(&subs).unwrap(), *p);
    let mock = Mock::replay("subscribe_output");
    let mut stream = mock.client().subscribe(&subs).await.unwrap();
    match stream.next().await.unwrap() {
        Notice::Event(Event::PaneOutputMatched(m)) => {
            assert_eq!(m.matched_line, "SUB_2");
            assert!(m.read.text.contains("SUB_2"));
        }
        other => panic!("{other:?}"),
    }
    match stream.next().await.unwrap() {
        Notice::Event(e @ Event::PaneAgentStatusChanged(_)) => {
            assert_eq!(e.pane_id(), Some(pane.as_str()));
            let Event::PaneAgentStatusChanged(ch) = e else { unreachable!() };
            assert_eq!((ch.agent_status, ch.agent.as_deref()), (AgentStatus::Working, Some("fixture")));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(stream.next().await, Some(Notice::Disconnected(Disconnect::Closed)));
}

// Hand-written frames, from the schema, for what can't be recorded without starting an agent
// CLI or that herdr 0.9.0 doesn't send.

const AGENT: &str = r#"{"terminal_id":"term_1","name":"scene","agent":"claude","agent_status":"idle","workspace_id":"w1","tab_id":"w1:t1","pane_id":"w1:p2","focused":false,"interactive_ready":true,"launch_pending":false,"state_change_seq":4,"revision":9,"agent_session":{"source":"herdr:claude","agent":"claude","kind":"id","value":"abc"}}"#;

#[tokio::test]
async fn agent_start_and_prompt() {
    let started = format!(
        r#"{{"id":"{{id}}","result":{{"type":"agent_started","agent":{AGENT},"argv":["claude","--resume","abc"]}}}}"#
    );
    let sent = Arc::new(Mutex::new(Value::Null));
    let seen = sent.clone();
    let mock = Mock::start(move |req, _| {
        *seen.lock().unwrap() = req.clone();
        Reply::Lines(vec![started.clone()])
    });
    let start = AgentStart {
        name: "scene".into(),
        kind: "claude".into(),
        pane_id: "w1:p2".into(),
        args: vec!["--resume".into(), "abc".into()],
        timeout_ms: Some(60_000),
    };
    let r = mock.client().agent_start(&start).await.unwrap();
    assert_eq!(r.argv, ["claude", "--resume", "abc"]);
    assert!(r.agent.interactive_ready);
    assert_eq!(r.agent.agent_session.unwrap().value, "abc");
    assert_eq!(
        sent.lock().unwrap()["params"],
        json!({"name": "scene", "kind": "claude", "pane_id": "w1:p2", "args": ["--resume", "abc"], "timeout_ms": 60000})
    );

    let prompted = format!(r#"{{"id":"{{id}}","result":{{"type":"agent_prompted","agent":{AGENT}}}}}"#);
    let seen = sent.clone();
    let mock = Mock::start(move |req, _| {
        *seen.lock().unwrap() = req.clone();
        Reply::Lines(vec![prompted.clone()])
    });
    let prompt = AgentPrompt {
        target: "scene".into(),
        text: "[board] @james: hello".into(),
        wait: Some(PromptWait { until: vec![], timeout_ms: Some(120_000) }),
    };
    let a = mock.client().agent_prompt(&prompt).await.unwrap();
    assert_eq!(a.name.as_deref(), Some("scene"));
    assert_eq!(
        sent.lock().unwrap()["params"],
        json!({"target": "scene", "text": "[board] @james: hello", "wait": {"timeout_ms": 120000}})
    );

    let explain = r#"{"id":"{id}","result":{"type":"agent_explain","explain":{"final_state":"idle","matched_rule":"claude.idle"}}}"#;
    let mock = Mock::start(move |_, _| Reply::Lines(vec![explain.to_string()]));
    assert_eq!(mock.client().agent_explain("scene").await.unwrap()["final_state"], "idle");
}

#[test]
fn newer_herdr_fields_are_kept() {
    let mut v: Value = serde_json::from_str(AGENT).unwrap();
    v["agent_status"] = json!("thinking");
    v["new_field"] = json!({"x": 1});
    let a: AgentInfo = serde_json::from_value(v).unwrap();
    assert_eq!(a.agent_status, AgentStatus::Unrecognized);
    assert_eq!(a.extra["new_field"], json!({"x": 1}));

    let unknown = EventFrame { event: "pane_teleported".into(), data: json!({"pane_id": "w1:p1"}) };
    assert_eq!(Event::from_frame(unknown.clone()), Event::Other(unknown));
    // A known event whose data doesn't fit passes through raw rather than ending the stream.
    let odd = EventFrame { event: "pane_created".into(), data: json!({"pane": 3}) };
    assert_eq!(Event::from_frame(odd.clone()), Event::Other(odd));

    let moved = EventFrame {
        event: "pane_moved".into(),
        data: json!({"type": "pane_moved", "previous_pane_id": "w1:p2", "previous_workspace_id": "w1",
            "previous_tab_id": "w1:t1", "pane": serde_json::from_str::<Value>(AGENT).unwrap(), "closed_tab_id": "w1:t1"}),
    };
    match Event::from_frame(moved) {
        Event::PaneMoved(m) => {
            assert_eq!((m.previous_pane_id.as_str(), m.pane.pane_id.as_str()), ("w1:p2", "w1:p2"));
            assert_eq!(m.extra["closed_tab_id"], "w1:t1");
        }
        other => panic!("{other:?}"),
    }
    let released = EventFrame {
        event: "pane_agent_detected".into(),
        data: json!({"type": "pane_agent_detected", "pane_id": "w1:p1", "workspace_id": "w1", "agent": null,
            "final_status": "done", "released": true}),
    };
    match Event::from_frame(released) {
        Event::PaneAgentDetected(a) => {
            assert!(a.released && a.agent.is_none() && a.final_status == Some(AgentStatus::Done))
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn events_lost_ends_the_stream() {
    let mock = Mock::start(|_, _| {
        Reply::Lines(vec![
            r#"{"id":"{id}","result":{"type":"subscription_started"}}"#.into(),
            r#"{"id":"{id}","error":{"code":"events_lost","message":"subscriber fell behind"}}"#.into(),
        ])
    });
    let mut stream = mock.client().subscribe(&[Subscription::PaneCreated]).await.unwrap();
    match stream.next().await {
        Some(Notice::Disconnected(Disconnect::EventsLost(e))) => assert_eq!(e.code, "events_lost"),
        other => panic!("{other:?}"),
    }
    assert!(stream.next().await.is_none());
}

#[test]
fn params_match_the_schema() {
    let schema = schema();
    assert_eq!(schema["protocol"], PROTOCOL);
    // Every subscription serialises as one the schema has, with its required fields.
    let subs = [
        Subscription::lifecycle(),
        vec![
            Subscription::WorkspaceMetadataUpdated,
            Subscription::WorkspaceMoved,
            Subscription::WorkspaceReordered,
            Subscription::WorkspaceFocused,
            Subscription::WorktreeCreated,
            Subscription::WorktreeOpened,
            Subscription::WorktreeRemoved,
            Subscription::TabFocused,
            Subscription::TabMoved,
            Subscription::PaneFocused,
            Subscription::LayoutUpdated,
            Subscription::PaneOutputMatched {
                pane_id: "w1:p1".into(),
                source: ReadSource::Recent,
                matcher: OutputMatch::Substring("x".into()),
                lines: Some(10),
                strip_ansi: Some(true),
            },
            Subscription::PaneAgentStatusChanged { pane_id: "w1:p1".into(), agent_status: Some(AgentStatus::Blocked) },
            Subscription::PaneScrollChanged { pane_id: "w1:p1".into() },
        ],
    ]
    .concat();
    let mut seen = std::collections::BTreeSet::new();
    for sub in &subs {
        let v = serde_json::to_value(sub).unwrap();
        let ty = v["type"].as_str().unwrap();
        let shape = &schema["subscriptions"][ty];
        assert!(shape.is_object(), "{ty} isn't a subscription in the schema");
        check_shape(ty, &v, shape);
        seen.insert(ty.to_string());
    }
    assert_eq!(seen.len(), schema["subscriptions"].as_object().unwrap().len(), "every subscription type is covered");

    let matches = [
        EventMatch::PaneAgentStatusChanged { pane_id: "w1:p1".into(), agent_status: AgentStatus::Idle },
        EventMatch::PaneAgentDetected { pane_id: "w1:p1".into(), agent: Some("claude".into()) },
        EventMatch::PaneExited { pane_id: "w1:p1".into() },
        EventMatch::PaneClosed { pane_id: "w1:p1".into() },
        EventMatch::PaneOutputChanged { pane_id: "w1:p1".into(), min_revision: Some(3) },
        EventMatch::WorkspaceClosed { workspace_id: "w1".into() },
        EventMatch::TabClosed { tab_id: "w1:t1".into() },
    ];
    for m in &matches {
        let v = serde_json::to_value(m).unwrap();
        let ev = v["event"].as_str().unwrap();
        check_shape(ev, &v, &schema["event_matches"][ev]);
    }

    let methods: Vec<(&str, Value)> = vec![
        ("workspace.create", serde_json::to_value(WorkspaceCreate::default()).unwrap()),
        ("tab.create", serde_json::to_value(TabCreate::default()).unwrap()),
        ("pane.split", serde_json::to_value(PaneSplit { ratio: Some(0.5), ..Default::default() }).unwrap()),
        (
            "server.live_handoff",
            serde_json::to_value(LiveHandoff { expected_protocol: Some(22), ..Default::default() }).unwrap(),
        ),
        (
            "agent.prompt",
            serde_json::to_value(AgentPrompt {
                target: "a".into(),
                text: "t".into(),
                wait: Some(PromptWait { until: vec![AgentStatus::Done], timeout_ms: Some(1) }),
            })
            .unwrap(),
        ),
        (
            "agent.start",
            serde_json::to_value(AgentStart {
                name: "a".into(),
                kind: "codex".into(),
                pane_id: "w1:p1".into(),
                args: vec![],
                timeout_ms: None,
            })
            .unwrap(),
        ),
    ];
    for (method, v) in methods {
        check_shape(method, &v, &schema["methods"][method]);
    }

    // Our enums spell their values as the schema does.
    for (name, values) in [
        (
            "AgentStatus",
            vec![
                AgentStatus::Idle,
                AgentStatus::Working,
                AgentStatus::Blocked,
                AgentStatus::Done,
                AgentStatus::Unknown,
            ]
            .into_iter()
            .map(|v| serde_json::to_value(v).unwrap())
            .collect::<Vec<_>>(),
        ),
        (
            "ReadSource",
            [ReadSource::Visible, ReadSource::Recent, ReadSource::RecentUnwrapped, ReadSource::Detection]
                .into_iter()
                .map(|v| serde_json::to_value(v).unwrap())
                .collect(),
        ),
    ] {
        assert_eq!(Value::Array(values), schema["enums"][name], "{name}");
    }
}

fn check_shape(what: &str, v: &Value, shape: &Value) {
    let props: Vec<&str> = shape["properties"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
    for k in v.as_object().unwrap().keys() {
        assert!(props.contains(&k.as_str()), "{what}: {k} isn't in the schema");
    }
    for k in shape["required"].as_array().unwrap() {
        assert!(v.get(k.as_str().unwrap()).is_some(), "{what}: missing required {k}");
    }
}
