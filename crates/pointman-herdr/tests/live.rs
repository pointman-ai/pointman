//! Against a real herdr, in the isolated `pointman-herdr-test` session only. Ignored by default:
//!
//! ```text
//! cargo test --test live -- --ignored --nocapture
//! ```
//!
//! It starts that session's server (or uses it if it's running), does a workspace → shell pane →
//! text → wait for output → read → close round trip, watches events, measures round trips,
//! hands the server off live and checks the watch comes back and the shell survived, then stops
//! the server. No agent CLI is started.

mod common;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use common::live::{summary, wait_for, TestServer};
use pointman_herdr::*;
use serde_json::json;

const SECS: Duration = Duration::from_secs(10);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "starts the isolated pointman-herdr-test herdr server; run with --ignored"]
async fn live_round_trip_in_the_test_session() {
    let server = TestServer::start().await;
    let herdr = server.client.clone();
    let pong = herdr.server().unwrap();
    println!("herdr {} protocol {} capabilities {:?}", pong.version, pong.protocol, pong.capabilities);
    assert_eq!(pong.protocol, PROTOCOL);

    // Watch first, so nothing below is missed.
    let mut watch = herdr.watch(Subscription::lifecycle());
    assert!(matches!(watch.next().await, Notice::Subscribed { resubscribed: false, .. }));

    // A workspace, its shell pane, a command, its output.
    let cwd = std::env::temp_dir().canonicalize().unwrap().to_string_lossy().into_owned();
    let ws = herdr
        .workspace_create(&WorkspaceCreate {
            label: Some("pointman-herdr-live".into()),
            cwd: Some(cwd),
            env: BTreeMap::from([("MB_HERDR_TEST".to_string(), "yes".to_string())]),
            focus: false,
        })
        .await
        .unwrap();
    let wid = ws.workspace.workspace_id.clone();
    let pane = ws.root_pane.pane_id.clone();
    println!("workspace {wid}, tab {}, pane {pane}", ws.tab.tab_id);
    let created = wait_for(&mut watch, SECS, |n| match n {
        Notice::Event(Event::WorkspaceCreated(w)) if w.workspace_id == wid => Some(w.label.clone()),
        _ => None,
    })
    .await;
    assert_eq!(created, "pointman-herdr-live");

    // Per-pane events on a subscription of their own.
    let mut pane_events = herdr
        .subscribe(&[Subscription::PaneOutputMatched {
            pane_id: pane.clone(),
            source: ReadSource::RecentUnwrapped,
            matcher: OutputMatch::Substring("live-42 yes".into()),
            lines: None,
            strip_ansi: None,
        }])
        .await
        .unwrap();

    let t = Instant::now();
    herdr.pane_send_text(&pane, "echo live-$((40+2)) $MB_HERDR_TEST").await.unwrap();
    herdr.pane_send_keys(&pane, &["enter"]).await.unwrap();
    let matched = herdr
        .pane_wait_for_output(&PaneWaitForOutput::new(
            pane.clone(),
            OutputMatch::Regex(r"^live-\d+ yes$".into()),
            Some(5000),
        ))
        .await
        .unwrap();
    println!("send_text + send_keys + wait_for_output: {:?}", t.elapsed());
    assert_eq!(matched.matched_line.as_deref(), Some("live-42 yes"));
    let read = herdr.pane_read(&PaneRead::new(pane.clone(), ReadSource::RecentUnwrapped).lines(20)).await.unwrap();
    assert!(
        read.text.contains("echo live-$((40+2)) $MB_HERDR_TEST") && read.text.contains("live-42 yes"),
        "{}",
        read.text
    );
    match tokio::time::timeout(SECS, pane_events.next()).await.unwrap() {
        Some(Notice::Event(Event::PaneOutputMatched(m))) => assert_eq!(m.matched_line, "live-42 yes"),
        other => panic!("{other:?}"),
    }

    // The pane's process, a split, a label, a close.
    let info = herdr.pane_process_info(&pane).await.unwrap();
    let shell_pid = info.shell_pid.unwrap();
    println!("shell pid {shell_pid}: {:?}", info.foreground_processes.first().map(|p| &p.argv));
    let split = herdr
        .pane_split(&PaneSplit {
            target_pane_id: Some(pane.clone()),
            direction: SplitDirection::Down,
            ..Default::default()
        })
        .await
        .unwrap();
    let renamed = herdr.pane_rename(&split.pane_id, Some("Board agent @scene · messages arrive here")).await.unwrap();
    assert_eq!(renamed.label.as_deref(), Some("Board agent @scene · messages arrive here"));
    assert_eq!(herdr.pane_list(Some(&wid)).await.unwrap().len(), 2);
    let tabs = herdr.tab_list(Some(&wid)).await.unwrap();
    assert_eq!(tabs.len(), 1);
    herdr.pane_close(&split.pane_id).await.unwrap();
    wait_for(&mut watch, SECS, |n| match n {
        Notice::Event(Event::PaneClosed { pane_id, .. }) if *pane_id == split.pane_id => Some(()),
        _ => None,
    })
    .await;

    // Agent calls without an agent CLI: a hook-style report makes the shell pane an agent.
    herdr
        .call(
            "pane.report_agent",
            json!({"pane_id": pane, "source": "custom:pointman-herdr-test", "agent": "mbtest", "state": "idle"}),
        )
        .await
        .unwrap();
    let named = herdr.agent_rename(&pane, Some("mbtest")).await.unwrap();
    assert_eq!((named.name.as_deref(), named.agent_status), (Some("mbtest"), AgentStatus::Idle));
    assert!(herdr.agent_list().await.unwrap().iter().any(|a| a.pane_id == pane));
    let waited = herdr
        .agent_wait(&AgentWait { target: "mbtest".into(), until: vec![AgentStatus::Idle], timeout_ms: Some(2000) })
        .await
        .unwrap();
    assert_eq!(waited.pane_id, pane);
    let read = herdr.agent_read(&AgentRead::new("mbtest", ReadSource::Recent).lines(5)).await.unwrap();
    assert_eq!(read.pane_id, pane);
    let e = herdr.agent_rename(&pane, Some("scene · #649")).await.unwrap_err();
    assert_eq!(e.code(), Some("invalid_agent_name"));
    let e =
        herdr.agent_prompt(&AgentPrompt { target: "mbtest".into(), text: "hi".into(), wait: None }).await.unwrap_err();
    assert_eq!(e.code(), Some("agent_not_ready"), "herdr only prompts agents it started or recognises");
    let h = herdr.clone();
    let p = pane.clone();
    let reporter = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        h.call(
            "pane.report_agent",
            json!({"pane_id": p, "source": "custom:pointman-herdr-test", "agent": "mbtest", "state": "working"}),
        )
        .await
        .unwrap();
    });
    let event = herdr
        .events_wait(
            &EventMatch::PaneAgentStatusChanged { pane_id: pane.clone(), agent_status: AgentStatus::Working },
            Some(5000),
        )
        .await
        .unwrap();
    reporter.await.unwrap();
    assert!(
        matches!(event, Event::PaneAgentStatusChanged(ref c) if c.agent_status == AgentStatus::Working),
        "{event:?}"
    );

    // Round trips.
    let mut ping_us = vec![];
    for _ in 0..200 {
        let t = Instant::now();
        herdr.ping().await.unwrap();
        ping_us.push(t.elapsed().as_micros());
    }
    let read_params = PaneRead::new(pane.clone(), ReadSource::RecentUnwrapped).lines(50);
    let mut read_us = vec![];
    for _ in 0..200 {
        let t = Instant::now();
        herdr.pane_read(&read_params).await.unwrap();
        read_us.push(t.elapsed().as_micros());
    }
    let mut snap_us = vec![];
    for _ in 0..50 {
        let t = Instant::now();
        herdr.session_snapshot().await.unwrap();
        snap_us.push(t.elapsed().as_micros());
    }
    let t = Instant::now();
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..64 {
        let h = herdr.clone();
        set.spawn(async move { h.ping().await.unwrap() });
    }
    while let Some(r) = set.join_next().await {
        r.unwrap();
    }
    let concurrent = t.elapsed();
    println!("ping:             {}", summary(ping_us));
    println!("pane.read (50):   {}", summary(read_us));
    println!("session.snapshot: {}", summary(snap_us));
    println!("64 pings at once: {concurrent:?}");

    // A live handoff: the watch drops, comes back, and the shell is the same process.
    herdr.server_live_handoff(&LiveHandoff { expected_protocol: Some(PROTOCOL), ..Default::default() }).await.unwrap();
    let t = Instant::now();
    wait_for(&mut watch, SECS, |n| matches!(n, Notice::Disconnected(Disconnect::Closed)).then_some(())).await;
    let new_server = wait_for(&mut watch, SECS, |n| match n {
        Notice::Subscribed { server, resubscribed: true } => Some(server.clone()),
        _ => None,
    })
    .await;
    println!(
        "handoff: watch back after {:?}, new server {} {:?}",
        t.elapsed(),
        new_server.version,
        new_server.capabilities
    );
    let after = herdr.pane_process_info(&pane).await.unwrap();
    assert_eq!(after.shell_pid, Some(shell_pid), "the shell survived the handoff");
    let pane_after = herdr.pane_get(&pane).await.unwrap();
    println!("after handoff: pane {} terminal {} -> {}", pane, ws.root_pane.terminal_id, pane_after.terminal_id);
    herdr.pane_run(&pane, "echo after-handoff-$((1+1))").await.unwrap();
    herdr
        .pane_wait_for_output(&PaneWaitForOutput::new(
            pane.clone(),
            OutputMatch::Substring("after-handoff-2".into()),
            Some(5000),
        ))
        .await
        .unwrap();

    // Close, and see it closed.
    herdr.workspace_close(&wid).await.unwrap();
    wait_for(&mut watch, SECS, |n| match n {
        Notice::Event(Event::WorkspaceClosed { workspace_id, .. }) if *workspace_id == wid => Some(()),
        _ => None,
    })
    .await;
    assert!(herdr.workspace_get(&wid).await.is_err());

    // Stop the test server: the watch sees it go, and calls find nothing there.
    drop(server);
    wait_for(&mut watch, SECS, |n| matches!(n, Notice::Disconnected(Disconnect::Closed)).then_some(())).await;
    let e = herdr.ping().await.unwrap_err();
    assert!(e.is_disconnect(), "{e}");
}
