//! **Starts a real agent CLI** (Claude Code, Codex, ...) in the isolated `pointman-herdr-test` session:
//! `agent.start` → `agent.wait` → `agent.prompt` (with its wait) → `agent.read` → `agent.explain`.
//! Not run by `cargo test`, and not by `--ignored` alone either: it also needs the agent kind, so
//! it only runs when someone means it, under supervision.
//!
//! ```text
//! MB_HERDR_AGENT_KIND=claude cargo test --test agent_live -- --ignored --nocapture
//! # optional: MB_HERDR_AGENT_ARGS="--model haiku"   MB_HERDR_AGENT_TIMEOUT_MS=60000
//! ```
//!
//! The agent runs in the test session's `/bin/sh` pane with the server's clean environment, in a
//! fresh temporary folder, and is asked only to reply with one word. The session's server is
//! stopped at the end, which ends the agent.

mod common;

use std::time::Duration;

use common::live::TestServer;
use pointman_herdr::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "starts an agent CLI; needs MB_HERDR_AGENT_KIND and supervision"]
async fn agent_start_prompt_and_wait_in_the_test_session() {
    let Ok(kind) = std::env::var("MB_HERDR_AGENT_KIND") else {
        eprintln!("skipped: set MB_HERDR_AGENT_KIND (claude, codex, ...) to start an agent CLI in pointman-herdr-test");
        return;
    };
    let args: Vec<String> =
        std::env::var("MB_HERDR_AGENT_ARGS").unwrap_or_default().split_whitespace().map(str::to_string).collect();
    let timeout_ms: u64 =
        std::env::var("MB_HERDR_AGENT_TIMEOUT_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(60_000);

    let server = TestServer::start().await;
    let herdr = server.client.clone();
    let dir = std::env::temp_dir().join(format!("pointman-herdr-agent-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ws = herdr
        .workspace_create(&WorkspaceCreate {
            label: Some("pointman-herdr-agent".into()),
            cwd: Some(dir.canonicalize().unwrap().to_string_lossy().into_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    let pane = ws.root_pane.pane_id.clone();
    // agent.start wants the shell at its prompt.
    herdr
        .pane_wait_for_output(&PaneWaitForOutput::new(pane.clone(), OutputMatch::Regex(r"\$\s*$".into()), Some(5000)))
        .await
        .unwrap();

    let mut status = herdr
        .subscribe(&[Subscription::PaneAgentStatusChanged { pane_id: pane.clone(), agent_status: None }])
        .await
        .unwrap();
    let start = AgentStart {
        name: "mbtest".into(),
        kind: kind.clone(),
        pane_id: pane.clone(),
        args,
        timeout_ms: Some(timeout_ms),
    };
    match herdr.agent_start(&start).await {
        Ok(started) => println!("started {kind}: argv {:?}, status {:?}", started.argv, started.agent.agent_status),
        Err(e) if e.code() == Some("agent_not_ready") => {
            // Blocked at start (a trust or channel dialog): show it and stop; a person decides.
            let screen = herdr.agent_read(&AgentRead::new("mbtest", ReadSource::Visible)).await.map(|r| r.text);
            panic!("{kind} is blocked at start; its screen:\n{}", screen.unwrap_or_default());
        }
        Err(e) => panic!("agent.start: {e}"),
    }
    let ready = herdr
        .agent_wait(&AgentWait {
            target: "mbtest".into(),
            until: vec![AgentStatus::Idle, AgentStatus::Done],
            timeout_ms: Some(timeout_ms),
        })
        .await
        .unwrap();
    println!("ready: {:?} interactive_ready={}", ready.agent_status, ready.interactive_ready);

    let prompted = herdr
        .agent_prompt(&AgentPrompt {
            target: "mbtest".into(),
            text: "Reply with exactly the one word PONG and nothing else. Don't use any tools.".into(),
            wait: Some(PromptWait { until: vec![], timeout_ms: Some(120_000) }),
        })
        .await
        .unwrap();
    println!("after the prompt: {:?}", prompted.agent_status);
    let read = herdr.agent_read(&AgentRead::new("mbtest", ReadSource::RecentUnwrapped).lines(60)).await.unwrap();
    println!("screen:\n{}", read.text);
    assert!(read.text.contains("PONG"), "no PONG on screen");

    let agent = herdr.agent_get("mbtest").await.unwrap();
    println!("agent: {:?} session {:?}", agent.agent, agent.agent_session);
    match herdr.agent_explain("mbtest").await {
        Ok(explain) => println!("explain: {explain}"),
        Err(e) => println!("explain: {e}"),
    }
    let mut seen = vec![];
    while let Ok(Some(Notice::Event(Event::PaneAgentStatusChanged(c)))) =
        tokio::time::timeout(Duration::from_millis(200), status.next()).await
    {
        seen.push(c.agent_status);
    }
    println!("status changes seen: {seen:?}");
    assert!(seen.contains(&AgentStatus::Working), "saw the agent working");

    herdr.workspace_close(&ws.workspace.workspace_id).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
