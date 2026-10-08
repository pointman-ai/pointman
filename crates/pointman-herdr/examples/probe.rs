//! Look at a herdr session through pointman-herdr, and optionally try a round trip in it.
//!
//! ```text
//! cargo run --example probe -- --session pointman-herdr-test
//! cargo run --example probe -- --session pointman-herdr-test --roundtrip --bench 500
//! ```
//!
//! `--session` is required (the probe never guesses from the environment, so it can't land in
//! the session your terminal is in). Without `--roundtrip` it only reads: version and protocol,
//! workspaces, tabs, panes and agents. With `--roundtrip` it creates a workspace (unfocused)
//! with a shell pane, types a command, waits for its output, reads it and closes the workspace,
//! printing the events it saw; `--bench N` also times N `ping`s and N `pane.read`s of that pane.
//! Use `--roundtrip` only in a session that's yours to change.

use std::time::{Duration, Instant};

use pointman_herdr::*;

struct Args {
    session: String,
    roundtrip: bool,
    bench: usize,
}

fn args() -> Result<Args, String> {
    let mut session = None;
    let mut roundtrip = false;
    let mut bench = 0;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--session" => session = it.next(),
            "--roundtrip" => roundtrip = true,
            "--bench" => {
                bench = it.next().and_then(|n| n.parse().ok()).ok_or("--bench takes a count")?;
                roundtrip = true;
            }
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let session = session.ok_or("--session <name> is required")?;
    Ok(Args { session, roundtrip, bench })
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args = match args() {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("{e}");
            }
            eprintln!("usage: probe --session <name> [--roundtrip] [--bench <n>]");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(args).await {
        eprintln!("probe: {e}");
        std::process::exit(1);
    }
}

async fn run(args: Args) -> Result<()> {
    let target = SocketTarget::session(&args.session)?;
    let t = Instant::now();
    let herdr = Client::connect(target.clone()).await?;
    let pong = herdr.server().expect("connect pings");
    println!("{target}: {}", herdr.socket_path().display());
    println!("herdr {} protocol {} (connect + ping + check: {:?})", pong.version, pong.protocol, t.elapsed());
    if let Some(c) = &pong.capabilities {
        println!(
            "capabilities: live_handoff={} detached_server_daemon={} health_check={} endpoint_generation={:?}",
            c.live_handoff, c.detached_server_daemon, c.health_check, c.endpoint_protocol_generation
        );
    }

    let workspaces = herdr.workspace_list().await?;
    println!("\nworkspaces ({}):", workspaces.len());
    for w in &workspaces {
        println!(
            "  {} #{} {:?} tabs={} panes={} {:?}",
            w.workspace_id, w.number, w.label, w.tab_count, w.pane_count, w.agent_status
        );
    }
    let tabs = herdr.tab_list(None).await?;
    println!("tabs ({}):", tabs.len());
    for t in &tabs {
        println!("  {} {:?} panes={} {:?}", t.tab_id, t.label, t.pane_count, t.agent_status);
    }
    let panes = herdr.pane_list(None).await?;
    println!("panes ({}):", panes.len());
    for p in &panes {
        println!(
            "  {} {} label={:?} agent={:?} {:?} cwd={:?}",
            p.pane_id, p.terminal_id, p.label, p.agent, p.agent_status, p.cwd
        );
    }
    let agents = herdr.agent_list().await?;
    println!("agents ({}):", agents.len());
    for a in &agents {
        let session = a.agent_session.as_ref().map(|s| format!("{} {}", s.source, s.value));
        println!("  {} name={:?} agent={:?} {:?} session={:?}", a.pane_id, a.name, a.agent, a.agent_status, session);
    }

    if args.roundtrip {
        roundtrip(&herdr, args.bench).await?;
    }
    Ok(())
}

async fn roundtrip(herdr: &Client, bench: usize) -> Result<()> {
    println!("\nround trip:");
    let mut events = herdr.subscribe(&Subscription::lifecycle()).await?;
    let t = Instant::now();
    let ws = herdr
        .workspace_create(&WorkspaceCreate {
            label: Some("pointman-herdr-probe".into()),
            cwd: Some("/tmp".into()),
            ..Default::default()
        })
        .await?;
    let pane = ws.root_pane.pane_id.clone();
    println!("  workspace.create: {} with pane {pane} ({:?})", ws.workspace.workspace_id, t.elapsed());

    let result = async {
        let t = Instant::now();
        herdr.pane_send_text(&pane, "echo pointman-herdr-probe $((20+22))").await?;
        herdr.pane_send_keys(&pane, &["enter"]).await?;
        println!("  pane.send_text + pane.send_keys: {:?}", t.elapsed());
        let t = Instant::now();
        let m = herdr
            .pane_wait_for_output(&PaneWaitForOutput::new(
                pane.clone(),
                OutputMatch::Regex(r"^pointman-herdr-probe \d+$".into()),
                Some(5000),
            ))
            .await?;
        println!("  pane.wait_for_output: matched {:?} ({:?})", m.matched_line, t.elapsed());
        let read = herdr.pane_read(&PaneRead::new(pane.clone(), ReadSource::RecentUnwrapped).lines(10)).await?;
        println!("  pane.read:\n    {}", read.text.replace('\n', "\n    "));
        if bench > 0 {
            bench_calls(herdr, &pane, bench).await?;
        }
        Ok::<_, Error>(())
    }
    .await;

    let t = Instant::now();
    herdr.workspace_close(&ws.workspace.workspace_id).await?;
    println!("  workspace.close: {:?}", t.elapsed());
    result?;

    // What the subscription saw, until it's quiet for a moment.
    println!("  events:");
    while let Ok(Some(n)) = tokio::time::timeout(Duration::from_millis(300), events.next()).await {
        match n {
            Notice::Event(e) => println!("    {}", describe(&e)),
            other => println!("    {other:?}"),
        }
    }
    Ok(())
}

async fn bench_calls(herdr: &Client, pane: &str, n: usize) -> Result<()> {
    let mut ping = Vec::with_capacity(n);
    for _ in 0..n {
        let t = Instant::now();
        herdr.ping().await?;
        ping.push(t.elapsed().as_micros());
    }
    let params = PaneRead::new(pane, ReadSource::RecentUnwrapped).lines(50);
    let mut read = Vec::with_capacity(n);
    for _ in 0..n {
        let t = Instant::now();
        herdr.pane_read(&params).await?;
        read.push(t.elapsed().as_micros());
    }
    println!("  ping x{n}:      {}", summary(ping));
    println!("  pane.read x{n}: {}", summary(read));
    Ok(())
}

fn summary(mut us: Vec<u128>) -> String {
    us.sort_unstable();
    let at = |q: f64| us[((us.len() as f64 - 1.0) * q).round() as usize];
    let slow = us.iter().filter(|&&u| u > 10_000).count();
    format!("p50={}µs p90={}µs p99={}µs max={}µs (over 10 ms: {slow})", at(0.5), at(0.9), at(0.99), us[us.len() - 1])
}

fn describe(e: &Event) -> String {
    match e {
        Event::WorkspaceCreated(w) => format!("workspace_created {} {:?}", w.workspace_id, w.label),
        Event::WorkspaceClosed { workspace_id, .. } => format!("workspace_closed {workspace_id}"),
        Event::TabCreated(t) => format!("tab_created {}", t.tab_id),
        Event::TabClosed { tab_id, .. } => format!("tab_closed {tab_id}"),
        Event::PaneCreated(p) => format!("pane_created {}", p.pane_id),
        Event::PaneUpdated(p) => format!("pane_updated {} agent={:?}", p.pane_id, p.agent),
        Event::PaneClosed { pane_id, .. } => format!("pane_closed {pane_id}"),
        Event::PaneExited { pane_id, .. } => format!("pane_exited {pane_id}"),
        Event::Other(f) => format!("{} (untyped)", f.event),
        other => format!("{other:?}"),
    }
}
