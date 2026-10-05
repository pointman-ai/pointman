//! mb-node: the Message Board node. One stream to core (docs/dev/stream.md), the jobs core sends
//! it, and a local socket that carries the machine's sessions' MCP calls up that stream.

mod behaviors;
mod bench;
mod config;
mod health;
mod jobs;
mod proto;
mod relay;
mod secrets;
mod sessions;
mod socket;
mod stream;
mod wakes;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use tokio::sync::{mpsc, watch};
use tracing::{info, warn};
use tracing_subscriber::filter::LevelFilter;

#[derive(Parser)]
#[command(name = "mb-node", version, about = "The Message Board node: one stream to core")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Connect to core and stay connected: take jobs, and carry sessions' MCP calls from the socket.
    Run(Box<RunArgs>),
    /// A stdio MCP server for one Claude Code session, relaying to the node's socket.
    Mcp(McpArgs),
    /// Time requests through the node's socket (or `mb-node mcp`'s start-up, with --startup).
    Bench(BenchArgs),
    /// Change the job kinds a running node takes, without reconnecting (core hears an `update`).
    Update(UpdateArgs),
    /// Allow resident agents in a folder (and the folders inside it): adds it to this node's allowlist.
    Allow(AllowArgs),
    /// (In a resident session's pane) run the session's command from its launch file.
    #[command(hide = true)]
    SessionExec { file: PathBuf },
}

#[derive(Args)]
struct AllowArgs {
    /// The folder to allow (a root: agents may run in it and anywhere inside it)
    #[arg(long)]
    folder: String,
    /// The allowlist [default: ~/.config/message-board/node-allow.toml]
    #[arg(long)]
    allow_file: Option<PathBuf>,
}

#[derive(Args)]
struct UpdateArgs {
    /// The job kinds the node takes from now on (comma-separated; "" for none)
    #[arg(long, value_delimiter = ',', required = true)]
    kinds: Vec<String>,
    /// The node's socket [default: ~/.local/state/message-board/node.sock]
    #[arg(long)]
    socket: Option<PathBuf>,
}

#[derive(Args)]
struct RunArgs {
    /// The node's config (server, token, name) [default: $MB_AGENT_CONFIG or ~/.config/message-board/agent.toml]
    #[arg(long)]
    config: Option<PathBuf>,
    /// Core's URL, e.g. https://board.example (replaces the config's `server`)
    #[arg(long)]
    server: Option<String>,
    /// A file holding the node's token (replaces the config's `token`)
    #[arg(long)]
    token_file: Option<PathBuf>,
    /// The node's name [default: the config's `name`, else this computer's name]
    #[arg(long)]
    name: Option<String>,
    /// The machine it runs on, as requests name it [default: the config's `name`, else this computer's name]
    #[arg(long)]
    machine: Option<String>,
    /// The job kinds this node takes from core
    #[arg(long, value_delimiter = ',', default_value = "node_ping")]
    kinds: Vec<String>,
    /// The local socket for sessions [default: ~/.local/state/message-board/node.sock]
    #[arg(long)]
    socket: Option<PathBuf>,
    /// This machine's key for secrets, shared with the Python node [default: $MB_AGENT_STATE/secret.key,
    /// else ~/Library/Application Support/message-board/agent/secret.key on a Mac]
    #[arg(long)]
    key_file: Option<PathBuf>,
    /// The herdr session resident agents live in (never herdr's default one)
    #[arg(long, default_value = sessions::DEFAULT_SESSION)]
    herdr_session: String,
    /// The herdr binary [default: $MB_HERDR_BIN, else ~/.local/bin/herdr, else herdr]
    #[arg(long)]
    herdr_bin: Option<PathBuf>,
    /// A herdr config for that session's server, when the node starts it [default: herdr's own]
    #[arg(long)]
    herdr_config: Option<PathBuf>,
    /// What core may run here: folders and clients [default: ~/.config/message-board/node-allow.toml]
    #[arg(long)]
    allow_file: Option<PathBuf>,
    /// The claude to run [default: claude on PATH, else /opt/homebrew/bin, ~/.local/bin, ...]
    #[arg(long)]
    claude_bin: Option<PathBuf>,
    /// Where agents' board tokens are looked up [default: ~/.claude.json]
    #[arg(long, hide = true)]
    claude_json: Option<PathBuf>,
    /// Agents' token files [default: ~/.config/message-board/agents]
    #[arg(long, hide = true)]
    agents_dir: Option<PathBuf>,
    /// How often resident sessions are looked at, in milliseconds
    #[arg(long, default_value_t = 500, hide = true)]
    wake_poll_ms: u64,
}

#[derive(Args)]
struct McpArgs {
    /// The node's socket [default: ~/.local/state/message-board/node.sock]
    #[arg(long)]
    socket: Option<PathBuf>,
    /// Seconds to wait for the node's socket when it isn't there
    #[arg(long, default_value_t = 30.0)]
    wait: f64,
    /// Seconds without core's answer to initialize or tools/list before the session gets core's last
    /// ones from the cache ($MB_CACHE, else ~/.cache/message-board, shared with `mb mcp`)
    #[arg(long, default_value_t = 3.0)]
    cache_after: f64,
}

#[derive(Args)]
struct BenchArgs {
    /// The node's socket [default: ~/.local/state/message-board/node.sock]
    #[arg(long)]
    socket: Option<PathBuf>,
    /// How many requests (or launches)
    #[arg(long, default_value_t = 50)]
    n: usize,
    /// The JSON-RPC method to send (tools/list, ping, initialize)
    #[arg(long, default_value = "tools/list")]
    method: String,
    /// Time `mb-node mcp` from launch to answering initialize, instead
    #[arg(long)]
    startup: bool,
}

/// Logs go to stderr. The level is `$MB_NODE_LOG` (error, warn, info, debug, trace), else `default`.
fn logging(default: LevelFilter) {
    let level = std::env::var("MB_NODE_LOG").ok().and_then(|l| l.parse().ok()).unwrap_or(default);
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_ansi(false).with_max_level(level).init();
}

fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Run(a) => {
            logging(LevelFilter::INFO);
            runtime()?.block_on(run(*a))
        }
        Cmd::Mcp(a) => {
            logging(LevelFilter::WARN);
            let socket = a.socket.map(|p| config::expand(&p)).unwrap_or_else(config::default_socket);
            let (wait, after) =
                (Duration::from_secs_f64(a.wait.max(0.0)), Duration::from_secs_f64(a.cache_after.max(0.0)));
            runtime()?.block_on(relay::run(socket, wait, after))
        }
        Cmd::Update(a) => {
            logging(LevelFilter::WARN);
            let socket = a.socket.map(|p| config::expand(&p)).unwrap_or_else(config::default_socket);
            runtime()?.block_on(update(socket, a.kinds))
        }
        Cmd::SessionExec { file } => std::process::exit(sessions::exec_launch(&file)),
        Cmd::Allow(a) => {
            let file = a.allow_file.map(|p| config::expand(&p)).unwrap_or_else(wakes::default_allow_file);
            let folders = wakes::allow_folder(&file, &a.folder).map_err(anyhow::Error::msg)?;
            println!("{} allows resident agents in:", file.display());
            for f in folders {
                println!("  {f}");
            }
            Ok(())
        }
        Cmd::Bench(a) => {
            logging(LevelFilter::WARN);
            let socket = a.socket.map(|p| config::expand(&p)).unwrap_or_else(config::default_socket);
            runtime()?.block_on(bench::run(socket, a.n, a.method, a.startup))
        }
    }
}

async fn run(a: RunArgs) -> Result<()> {
    let extensions_dir = config::extensions_dir(a.config.as_deref());
    let cfg = config::load(&config::Overrides {
        config: a.config,
        server: a.server,
        token_file: a.token_file,
        name: a.name,
        machine: a.machine,
    })?;
    let offer = proto::Offer { kinds: stream::clean_kinds(a.kinds), extensions: vec![] };
    let url = config::stream_url(&cfg.server)?;
    let tls = if url.starts_with("wss://") { Some(stream::tls_config()?) } else { None };
    let link = stream::Link { url, tls, token: cfg.token, name: cfg.name.clone(), machine: cfg.machine };
    let socket_path = a.socket.map(|p| config::expand(&p)).unwrap_or_else(config::default_socket);
    let listener = socket::bind(&socket_path)?;
    info!("mb-node {} as {} on {}, taking {:?}", proto::VERSION, link.name, link.machine, offer.kinds);

    let takes_secrets = offer.kinds.iter().any(|k| secrets::is_secret_kind(k));
    let key_file = a.key_file.map(|p| config::expand(&p)).unwrap_or_else(secrets::default_key_file);
    let vault = secrets::Vault::new(key_file, link.machine.clone(), config::home());
    if takes_secrets {
        // a key that can't be read stops the node now, not at its first secret
        vault.key().map_err(|e| anyhow::anyhow!("this machine's key for secrets: {e}"))?;
    }

    let state_dir = socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home);
    let sessions = sessions::Sessions::new(sessions::Options {
        session: a.herdr_session,
        herdr_bin: a.herdr_bin.map(|p| config::expand(&p)).unwrap_or_else(sessions::default_herdr_bin),
        herdr_config: a.herdr_config.map(|p| config::expand(&p)),
        state_dir,
        exe: std::env::current_exe()?,
        settle: Duration::from_secs(15),
    })
    .map_err(anyhow::Error::msg)?;

    let stream = stream::Stream::new(offer);
    let (shutdown_tx, shutdown) = watch::channel(false);
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let machine = link.machine.clone();
    let machine_name = link.machine.clone();
    let connection = tokio::spawn(stream.clone().run(link, cmd_tx, shutdown));
    let waker = wakes::Waker::new(
        wakes::Options {
            allow_file: a.allow_file.map(|p| config::expand(&p)).unwrap_or_else(wakes::default_allow_file),
            claude: a.claude_bin.map(|p| config::expand(&p)),
            board: {
                let mut b = wakes::Board::default_sources();
                if let Some(p) = a.claude_json {
                    b.claude_json = config::expand(&p);
                }
                if let Some(p) = a.agents_dir {
                    b.agents_dir = config::expand(&p);
                }
                b
            },
            relay: wakes::Relay { exe: std::env::current_exe()?, socket: socket_path.clone(), machine },
            state_dir: socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home),
            extensions_dir,
            poll: Duration::from_millis(a.wake_poll_ms.max(50)),
        },
        sessions.clone(),
        stream.clone(),
    );
    tokio::spawn(waker.clone().monitor());
    let ctx = jobs::Ctx { name: cfg.name.into(), stream: stream.clone(), vault: vault.clone(), waker: Some(waker) };
    tokio::spawn(jobs::run(ctx, cmd_rx));
    if takes_secrets {
        vault.announce(stream.clone());
    }
    {
        // a restarted node finds the sessions it left running
        let sessions = sessions.clone();
        tokio::spawn(async move { sessions.rebuild().await });
    }
    let ctx = std::sync::Arc::new(socket::Ctx { stream, vault, sessions, machine: machine_name });
    tokio::spawn(socket::serve(listener, socket_path.clone(), ctx));

    stopped().await;
    info!("stopping");
    shutdown_tx.send_replace(true);
    let _ = tokio::time::timeout(Duration::from_secs(2), connection).await;
    if let Err(e) = std::fs::remove_file(&socket_path) {
        warn!("removing {}: {e}", socket_path.display());
    }
    Ok(())
}

/// `mb-node update`: tells the running node, through its socket, what it takes now.
async fn update(socket: PathBuf, kinds: Vec<String>) -> Result<()> {
    use anyhow::Context;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let s = tokio::net::UnixStream::connect(&socket)
        .await
        .with_context(|| format!("no node on {} (is `mb-node run` running?)", socket.display()))?;
    let (r, mut w) = s.into_split();
    let change = proto::OfferChange { kinds: Some(stream::clean_kinds(kinds)), extensions: None };
    let line = serde_json::json!({"id": 1, "update": change}).to_string() + "\n";
    w.write_all(line.as_bytes()).await?;
    let answer = BufReader::new(r).lines().next_line().await?.context("the node said nothing")?;
    let v: serde_json::Value = serde_json::from_str(&answer)?;
    let body = &v["body"];
    let when = if body["sent"] == true { "core has been told" } else { "core hears when the stream is back" };
    println!("the node takes {} now; {when}", body["kinds"]);
    Ok(())
}

/// SIGINT or SIGTERM.
async fn stopped() {
    use tokio::signal::unix::{signal, SignalKind};
    match (signal(SignalKind::interrupt()), signal(SignalKind::terminate())) {
        (Ok(mut i), Ok(mut t)) => {
            tokio::select! {
                _ = i.recv() => {}
                _ = t.recv() => {}
            }
        }
        _ => std::future::pending().await,
    }
}
