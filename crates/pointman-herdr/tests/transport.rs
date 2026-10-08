//! The transport against the stand-in socket: ids, many requests at once, herdr going away, the
//! protocol check, and a watch that reconnects.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::{Mock, Reply};
use pointman_herdr::*;
use serde_json::{json, Value};

fn pong(version: &str, protocol: u32) -> String {
    format!(
        r#"{{"id":"{{id}}","result":{{"type":"pong","version":"{version}","protocol":{protocol},"capabilities":{{"live_handoff":true}}}}}}"#
    )
}

#[tokio::test]
async fn many_requests_in_flight_each_get_their_own_answer() {
    // Answers come back in the reverse order of the requests: request n waits (64 - n) ms.
    let mock = Mock::start(|req, _| {
        let n = req["params"]["n"].as_u64().unwrap();
        let line = json!({"id": req["id"], "result": {"type": "echo", "n": n}}).to_string();
        Reply::After(Duration::from_millis(64 - n), Box::new(Reply::Lines(vec![line])))
    });
    let client = mock.client();
    let mut set = tokio::task::JoinSet::new();
    for n in 0..64u64 {
        let c = client.clone();
        set.spawn(async move { (n, c.call("echo", json!({ "n": n })).await.unwrap()) });
    }
    let mut got = 0;
    while let Some(r) = set.join_next().await {
        let (n, result) = r.unwrap();
        assert_eq!(result["n"], n);
        got += 1;
    }
    assert_eq!(got, 64);
    assert_eq!(mock.connections.load(Ordering::SeqCst), 64, "one connection per request");
}

#[tokio::test]
async fn ids_are_matched() {
    // An answer for another request is refused.
    let mock = Mock::start(|_, _| Reply::Lines(vec![r#"{"id":"someone-else","result":{"type":"ok"}}"#.into()]));
    assert!(matches!(mock.client().call("ping", json!({})).await, Err(Error::Protocol(_))));
    // So is an error for another request; herdr's "" (it couldn't read the id) is ours.
    let mock = Mock::start(|_, _| Reply::Lines(vec![r#"{"id":"other","error":{"code":"x","message":"y"}}"#.into()]));
    assert!(matches!(mock.client().call("ping", json!({})).await, Err(Error::Protocol(_))));
    let mock = Mock::start(|_, _| {
        Reply::Lines(vec![r#"{"id":"","error":{"code":"invalid_request","message":"bad"}}"#.into()])
    });
    assert_eq!(mock.client().call("ping", json!({})).await.unwrap_err().code(), Some("invalid_request"));
    // Ids are unique per client.
    let seen = Arc::new(std::sync::Mutex::new(std::collections::BTreeSet::new()));
    let s = seen.clone();
    let mock = Mock::start(move |req, _| {
        assert!(s.lock().unwrap().insert(req["id"].as_str().unwrap().to_string()), "id reused");
        Reply::Lines(vec![r#"{"id":"{id}","result":{"type":"ok"}}"#.into()])
    });
    let c = mock.client();
    for _ in 0..20 {
        c.call("ping", json!({})).await.unwrap();
    }
    assert_eq!(seen.lock().unwrap().len(), 20);
}

#[tokio::test]
async fn herdr_going_away_is_a_disconnect() {
    // Nothing listening.
    let dir = std::env::temp_dir().join(format!("pointman-herdr-none-{}", std::process::id()));
    let gone = Client::unchecked(SocketTarget::Path(dir.join("h.sock")), ClientOptions::default()).unwrap();
    let e = gone.ping().await.unwrap_err();
    assert!(matches!(e, Error::Unavailable { .. }) && e.is_disconnect(), "{e}");
    // Closed before answering (a stop or handoff mid-request).
    let mock = Mock::start(|_, _| Reply::Close);
    let e = mock.client().ping().await.unwrap_err();
    assert!(matches!(e, Error::Disconnected { .. }) && e.is_disconnect(), "{e}");
    // A subscription that's dropped before it starts.
    assert!(mock.client().subscribe(&[Subscription::PaneCreated]).await.unwrap_err().is_disconnect());
}

#[tokio::test]
async fn the_client_has_its_own_deadline() {
    let mock = Mock::start(|_, _| Reply::After(Duration::from_secs(5), Box::new(Reply::Close)));
    let opts = ClientOptions { call_timeout: Some(Duration::from_millis(100)), ..Default::default() };
    let e = mock.client_with(opts.clone()).ping().await.unwrap_err();
    assert!(matches!(e, Error::Timeout { .. }) && e.is_timeout(), "{e}");
    // A wait gets herdr's timeout plus the margin, not the plain-call deadline.
    let mock = Mock::start(|_, _| {
        Reply::After(
            Duration::from_millis(300),
            Box::new(Reply::Lines(vec![r#"{"id":"{id}","error":{"code":"timeout","message":"timed out"}}"#.into()])),
        )
    });
    let opts = ClientOptions { wait_margin: Duration::from_millis(500), ..opts };
    let wait = AgentWait { target: "a".into(), until: vec![AgentStatus::Working], timeout_ms: Some(200) };
    let e = mock.client_with(opts).agent_wait(&wait).await.unwrap_err();
    assert_eq!(e.code(), Some("timeout"), "herdr's own timeout, not the client's: {e}");
}

#[tokio::test]
async fn the_protocol_is_checked_at_connect() {
    for (version, protocol, ok) in [
        ("0.9.0", 22, true),
        ("0.9.3", 22, true),
        ("0.10.0-preview.1", 22, true),
        ("0.9.0", 21, false),
        ("0.9.0", 23, false),
        ("0.8.9", 22, false),
    ] {
        let line = pong(version, protocol);
        let mock = Mock::start(move |_, _| Reply::Lines(vec![line.clone()]));
        let r = Client::connect(mock.target()).await;
        assert_eq!(r.is_ok(), ok, "{version} / {protocol}");
        if let Err(e) = r {
            assert!(matches!(e, Error::Incompatible { .. }), "{e}");
            assert!(e.to_string().contains("protocol 22"), "{e}");
        } else {
            assert_eq!(r.unwrap().server().unwrap().version, version);
        }
    }
}

#[tokio::test]
async fn connect_when_ready_waits_for_a_starting_server() {
    let dir = std::env::temp_dir().join(format!("pointman-herdr-late-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("h.sock");
    let p = path.clone();
    let server = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let listener = tokio::net::UnixListener::bind(&p).unwrap();
        loop {
            let (s, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
                let (r, mut w) = s.into_split();
                let line = BufReader::new(r).lines().next_line().await.unwrap().unwrap();
                let id = serde_json::from_str::<Value>(&line).unwrap()["id"].clone();
                let out = json!({"id": id, "result": {"type": "pong", "version": "0.9.0", "protocol": 22}});
                w.write_all(format!("{out}\n").as_bytes()).await.unwrap();
            });
        }
    });
    let c = Client::connect_when_ready(SocketTarget::Path(path), ClientOptions::default(), Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(c.server().unwrap().protocol, 22);
    server.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stand-in that answers pings, and serves each subscription with one event and then closes,
/// as herdr does on a restart or handoff. From the `incompatible_from`th ping on it speaks
/// protocol 23.
fn restarting_herdr(incompatible_from: usize) -> Mock {
    let pings = Arc::new(AtomicUsize::new(0));
    let subs = Arc::new(AtomicUsize::new(0));
    Mock::start(move |req, _| match req["method"].as_str().unwrap() {
        "ping" => {
            let n = pings.fetch_add(1, Ordering::SeqCst);
            Reply::Lines(vec![pong("0.9.0", if n >= incompatible_from { 23 } else { 22 })])
        }
        "events.subscribe" => {
            let n = subs.fetch_add(1, Ordering::SeqCst);
            let event = json!({"event": "pane_exited", "data": {"type": "pane_exited", "pane_id": format!("w1:p{n}"), "workspace_id": "w1"}});
            Reply::Lines(vec![r#"{"id":"{id}","result":{"type":"subscription_started"}}"#.into(), event.to_string()])
        }
        other => panic!("unexpected {other}"),
    })
}

#[tokio::test]
async fn a_watch_reconnects_and_says_so() {
    let mock = restarting_herdr(usize::MAX);
    let mut watch = mock.client().watch(vec![Subscription::PaneExited]);
    let mut seen = vec![];
    for _ in 0..9 {
        let n = tokio::time::timeout(Duration::from_secs(5), watch.next()).await.expect("watch stalled");
        seen.push(match n {
            Notice::Subscribed { server, resubscribed } => {
                assert_eq!(server.protocol, 22);
                format!("subscribed resubscribed={resubscribed}")
            }
            Notice::Event(e) => format!("event {}", e.pane_id().unwrap()),
            Notice::Disconnected(d) => {
                assert_eq!(d, Disconnect::Closed);
                "disconnected".into()
            }
        });
    }
    assert_eq!(
        seen,
        [
            "subscribed resubscribed=false",
            "event w1:p0",
            "disconnected",
            "subscribed resubscribed=true",
            "event w1:p1",
            "disconnected",
            "subscribed resubscribed=true",
            "event w1:p2",
            "disconnected",
        ]
    );
}

#[tokio::test]
async fn a_watch_says_once_when_herdr_comes_back_incompatible() {
    let mock = restarting_herdr(1);
    let mut watch = mock.client().watch(vec![Subscription::PaneExited]);
    assert!(matches!(watch.next().await, Notice::Subscribed { resubscribed: false, .. }));
    assert!(matches!(watch.next().await, Notice::Event(_)));
    assert_eq!(watch.next().await, Notice::Disconnected(Disconnect::Closed));
    match watch.next().await {
        Notice::Disconnected(Disconnect::Incompatible(why)) => assert!(why.contains("protocol 23"), "{why}"),
        other => panic!("{other:?}"),
    }
    // It keeps trying, quietly.
    assert!(tokio::time::timeout(Duration::from_millis(300), watch.next()).await.is_err());
}

#[tokio::test]
async fn a_watch_says_once_when_herdr_refuses_to_resubscribe() {
    // The first subscription works and then drops; after that herdr refuses it (as it does when a
    // pane named in it is gone).
    let subs = Arc::new(AtomicUsize::new(0));
    let mock = Mock::start(move |req, _| match req["method"].as_str().unwrap() {
        "ping" => Reply::Lines(vec![pong("0.9.0", 22)]),
        _ if subs.fetch_add(1, Ordering::SeqCst) == 0 => {
            Reply::Lines(vec![r#"{"id":"{id}","result":{"type":"subscription_started"}}"#.into()])
        }
        _ => Reply::Lines(vec![
            r#"{"id":"{id}","error":{"code":"pane_not_found","message":"pane w1:p9 not found"}}"#.into()
        ]),
    });
    let sub = Subscription::PaneAgentStatusChanged { pane_id: "w1:p9".into(), agent_status: None };
    let mut watch = mock.client().watch(vec![sub]);
    assert!(matches!(watch.next().await, Notice::Subscribed { resubscribed: false, .. }));
    assert_eq!(watch.next().await, Notice::Disconnected(Disconnect::Closed));
    match watch.next().await {
        Notice::Disconnected(Disconnect::Error(e)) => assert_eq!(e.code, "pane_not_found"),
        other => panic!("{other:?}"),
    }
    assert!(tokio::time::timeout(Duration::from_millis(300), watch.next()).await.is_err());
}
