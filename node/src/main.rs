//! pointman: Pointman on a machine (MB-114; James, thread 2255 [2919]). It's the node, grown from
//! pointman-node: one stream to core (docs/dev/stream.md), the jobs core sends it, and a local socket that
//! carries the machine's sessions' MCP calls up that stream. And it's the command line: commands
//! that act on the board call core's /v1 (`cli`). Core's own run where core is.
//! pointman-node's own names (`pointman-node run`, `pointman-node mcp`, …) still work, so installs needn't change.

// Windows is partial (MB-358): what only the Unix halves use is imported, or left, for nothing there. Linux and macOS
// still warn of every unused import and dead function.
#![cfg_attr(windows, allow(unused_imports, dead_code))]

mod appconfig;
mod approvals;
mod asker; // PT-5: who asked for a read card
mod awake;
mod behaviors;
mod bench;
mod call;
mod local; // MB-730: what an app on this machine asks of its node without core
mod call_shares; // VOICE-33: a hosted call's shares and their recent frames, for its agents
mod call_sight; // VOICE-33: what agents in calls see of what's shared
mod callrelay; // VOICE-23: agents' live sessions in calls across machines, through core
mod calls; // VOICE-16: the calls this node hosts
mod claude;
mod claude_logs;
mod cli;
mod harnesses;
mod harnessmanifest;
mod harnessstream;
mod harnessspec;
mod signin_share; // AGC-93: a harness's sign-in, shared by every machine it's on, through the vault
mod compat; // MB-359: what differs between Unix and Windows
mod config;
mod codex;
mod connectors;
mod deliveries;
mod direct;
mod docs_publish;
mod drafts; // MB-1206: agents' posts as they write them
mod extensions;
mod fetch;
mod fileoffer;
mod files;
mod footprint;
mod frames; // TYPES-6: the stream's frames as stream.proto's Frame, and back
mod gc;
mod gemini;
mod guarded;
mod health;
mod hooks;
mod ipc; // MB-359: the local socket, as the node reaches it
mod irohpaths;
mod joined;
mod journal; // MB-730: what the node did without core, told afterwards
use pointman_types::jobparams; // TYPES-6: each job kind's params and result typed, from and to today's JSON
mod jobs;
mod limits;
mod logs;
mod lookups;
mod mcp_bridge;
mod mcp_records;
mod members; // TYPES-20: agents' member ids and this machine's, for answers that give both halves
mod media;
mod moveoffer;
mod moves;
mod needlink;
mod needs;
mod agent_tools; // EXT-108: the [[tools]] of the extensions running here, as every agent's MCP tools
mod node_tools; // TYPES-14: the node's own MCP tools, from node_tools.proto
mod nodesettings;
mod nodetoml; // MB-746: node.toml, this machine's own settings
mod osc7501;
mod pinned; // MB-1012: a board on your Wi-Fi, trusted by its key's pin
mod otlp;
mod permissions;
mod profiles;
mod proto;
mod questions;
mod register;
mod relay;
mod relays;
mod reports;
mod restarts;
mod reveal;
mod runs;
mod secret_posts;
mod secrets;
mod sessions;
mod settings_doc;
mod signed;
mod socket;
mod socketwire; // TYPES-10: the socket's lines as the generated messages
mod spawns;
mod status;
mod stream;
mod terminals;
#[cfg(unix)]
mod termkeep;
#[cfg(windows)]
#[path = "termkeep_windows.rs"]
mod termkeep; // MB-359: terminals aren't on Windows yet
mod themes;
mod traces; // MB-669: each run's events to core as it works, its log at its end, and backfill
mod types; // TYPES-4: core's API as Rust types, from proto/
mod usage;
mod vault_cache; // MB-730: the seals of the vault this node keeps, used without asking core
mod uv;
mod video;
mod wakes;
#[cfg(unix)]
mod workflow_run; // FLOW-37: a workflow's `run` step
#[cfg(windows)]
#[path = "workflow_run_windows.rs"]
mod workflow_run; // MB-359: a step's process group isn't on Windows yet

// MB-1248: the static Linux build's allocator, in place of musl's. Other builds keep the system's.
#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use tokio::sync::{mpsc, watch};
use tracing::{info, warn};
use tracing_subscriber::filter::LevelFilter;

#[derive(Parser)]
#[command(name = "pointman", version, about = "Pointman: this machine's node, and the board from the command line")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// This machine's node: its background service
    Node(NodeArgs),
    /// Post a message: to a channel (ch_N) or '@handle', the text or stdin
    Post(PostArgs),
    /// The vault: add a secret, sealed here, or share one's chip in a channel (as you); agents run one without seeing it
    #[command(name = "secrets")]
    Vault(VaultArgs),
    /// Computers agent sessions run on (the name beside their posts), and their keys for secrets
    Machine(MachineArgs),
    /// People and agents on the board
    Member(MemberArgs),
    /// A stdio MCP server for one Claude Code session, relaying to the node's socket (Claude Code runs it, so it's
    /// hidden: MCP servers for people are `add --url`, thread 10562 [10850])
    #[command(hide = true)]
    Mcp(McpArgs),
    /// Claude Code's hooks, which say what each session is doing (blocked, a usage limit …): install | remove |
    /// status in ~/.claude/settings.json for your own sessions (the node's have them). Claude Code runs `hook <Event>`
    Hook {
        /// install, remove or status; or, as Claude Code runs it, the event (SessionStart, Stop, …)
        what: String,
        /// The node's socket [default: ~/.local/state/message-board/node.sock]
        #[arg(long)]
        socket: Option<PathBuf>,
    },
    /// Time requests through the node's socket (or `pointman mcp`'s start-up, with --startup).
    #[command(hide = true)]
    Bench(BenchArgs),
    /// A delivery's bytes between two machines with no core (docs/dev/deliveries.md): `offer <file>` here,
    /// `fetch '<what offer printed>'` there, timed.
    #[command(hide = true, name = "xfer-bench")]
    XferBench(XferBenchArgs),
    /// Change the job kinds a running node takes, without reconnecting (core hears an `update`).
    #[command(hide = true)]
    Update(UpdateArgs),
    /// What this machine's node allows: agents' questions to the apps, and what needs a device's signature
    Allow(AllowArgs),
    /// Claude Code permission rules in ~/.claude/settings.json: add one (approved in the app), remove one
    Permissions(cli::permissions::PermissionsArgs),
    /// Your settings: list every one (--docs, --default), edit app.toml (--on: a group's or a device's); this
    /// machine's node.* settings: set, unset
    Config(cli::settings::ConfigArgs),
    /// Themes: make one of yours from another, check a file
    Themes(cli::themes::ThemesArgs),
    /// Your devices and machines, in or waiting: list them, let one in from here (sudo), unpin one
    Devices(cli::devices::DevicesArgs),
    /// A terminal the Pointman app opened, here in your own terminal app (the app runs this: Settings › Terminals)
    #[command(hide = true)]
    Attach(cli::attach::AttachArgs),
    /// (In a resident session's pane) run the session's command from its launch file.
    #[command(hide = true)]
    SessionExec { file: PathBuf },
    /// (The node's) hold one run's input and output, so the run outlives a node restart.
    #[command(hide = true, name = "run-keep")]
    RunKeep {
        #[arg(long)]
        logs: PathBuf,
        #[arg(long)]
        run: i64,
        /// Its harness, whose spec keeps it (harnessspec.rs).
        #[arg(long)]
        harness: String,
        /// The extensions folder, for a harness that's an extension (harnessmanifest.rs).
        #[arg(long)]
        extensions: Option<PathBuf>,
        #[arg(last = true)]
        argv: Vec<String>,
    },
    /// (The node's) hold one shell terminal's PTY, so the shell outlives a node restart (termkeep.rs).
    #[command(hide = true, name = "term-keep")]
    TermKeep {
        #[arg(long)]
        dir: PathBuf,
        #[arg(long)]
        id: String,
        /// None: an app's session terminal's keeper, which only holds
        #[arg(long)]
        shell: Option<PathBuf>,
        /// A line the shell runs and becomes (an agent's resident session)
        #[arg(long, requires = "shell")]
        command: Option<String>,
        #[arg(long)]
        folder: PathBuf,
        #[arg(long)]
        cols: u16,
        #[arg(long)]
        rows: u16,
        /// (Tests') how long it waits for a node, in seconds
        #[arg(long = "alone-secs", hide = true, default_value_t = termkeep::ALONE.as_secs())]
        alone_secs: u64,
        /// The path the node runs from, whose file (as it is then) a node must be run from to talk to it
        /// (Linux) [default: this program]
        #[arg(long = "node-exe")]
        node_exe: Option<PathBuf>,
        /// (Tests' only, never the node's, and only in debug builds) whoever connects, not only this program
        #[cfg(debug_assertions)]
        #[arg(long = "any-peer", hide = true)]
        any_peer: bool,
    },
    // P2 (MB-331): setup and sessions, native (cli/setup.rs)
    /// A new node on this machine: writes agent.toml and starts the Rust node as its background service (at login, and
    /// again if it stops)
    Init(InitArgs),
    /// A board on this machine alone, beside its node: unpacks the local core's bundle, starts the board as its own
    /// background service, and sets this machine's node up on it. Run again, it does what's missing
    Up(UpArgs),
    /// Stops this machine's local board and removes its service. Its data stays
    Down,
    /// On a board `pointman up` made: pair a phone (a QR) or, with --machine, another machine (`pointman join`) at
    /// home, with sudo; you type the number it shows. Opens the board's door to the Wi-Fi first; --close shuts it
    Pair {
        /// Another machine, not a phone: prints the link for `pointman join` there
        #[arg(long)]
        machine: bool,
        /// Shut the board's door to the Wi-Fi (no sudo needed)
        #[arg(long, conflicts_with = "machine")]
        close: bool,
    },
    /// Join a board on your Wi-Fi with this machine's node, from the link `sudo pointman pair --machine` shows on
    /// the board's machine: type the number this prints there
    Join {
        /// The `pointman://pair?…` link, quoted
        link: String,
        /// This node's name [default: this computer's]
        #[arg(long)]
        node: Option<String>,
        /// The folder whose new work this machine publishes (asked when not given)
        #[arg(long)]
        root: Option<String>,
        /// Move this machine's node from the board it's on now
        #[arg(long)]
        force: bool,
    },
    /// The node, in the foreground (its background service runs this)
    Run(Box<RunArgs>),
    /// Runs' traces in core (MB-669): `backfill` sends the run logs already on this machine
    Traces(TracesArgs),
    /// Collect what agents left behind now, as the node does every 6 hours: a gone session's processes and
    /// scratch folder, builds untouched for a day (in scratch folders, /tmp, agents' worktrees and beside them),
    /// despawned agents' worktrees, builds and simulators, and `uv cache prune`
    Gc {
        /// Say what would be collected per kind, how big each is and why, and the worktrees kept, changing nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Connect this node to another core with the same token: once that core takes it, agent.toml names it and the
    /// node starts again there (as it does by itself when its core says the board moved)
    Connect {
        /// The core's address: https, or http on this machine
        url: String,
    },
    /// Restart this node (its service starts it again); woken runs carry on
    Restart {
        #[command(flatten)]
        nodes: cli::nodes::NodesArg,
    },
    /// Same as /spawn: a new agent, or a despawned one brought back; one on this node opens here (was node open)
    Spawn {
        name: String,
        /// A new agent's harness (one brought back keeps its own); which node [default: this one]; where it works,
        /// starting with ~ or / [default: ~/agents/<name>]
        #[arg(value_name = "[harness] [node] [~/folder]")]
        rest: Vec<String>,
        /// The agent profile it's made from: its harness and model, unless the harness and model are given
        #[arg(long, value_name = "PROFILE")]
        profile: Option<String>,
        /// Which node, as a flag
        #[arg(long)]
        node: Option<String>,
        /// Only spawn it
        #[arg(long)]
        no_open: bool,
        /// The channel its spawn card goes in (ch_N): needed unless it runs on this node already
        #[arg(long)]
        channel: Option<String>,
    },
    /// Same as /despawn: no more sessions; its posts stay
    Despawn { name: String },
    /// On a board `pointman up` made: approve a card that acts as you here, with sudo (this machine's own key signs
    /// it). The waiting command offers it; a phone is still the strong way
    Approve {
        approval: String,
        /// The agent.toml to read (sudo drops POINTMAN_AGENT_CONFIG); its server must be on this machine
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Same as /agent: what an agent has, or add|remove an extension or MCP server (or a claude.ai connector), set
    /// its notes, or the profile it's from (as you)
    Agent {
        /// Its name on the board
        name: String,
        #[arg(value_parser = ["add", "remove", "notes", "profile"])]
        verb: Option<String>,
        /// add|remove: the extension; notes: the text (none clears them); profile: its id, or none
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<String>,
    },
    /// Agents: restart this node's sessions, export one; this node's wake.toml: add, remove
    Agents(AgentsArgs),
    /// One screen of the view plain `pm` opens, live and alone in this terminal: `pointman view runs`
    View {
        #[arg(value_enum)]
        screen: cli::view::Screen,
    },
    /// This node: connected?, its agents and runs, the queue (--nodes: others', or all)
    Status {
        #[command(flatten)]
        nodes: cli::nodes::NodesArg,
    },
    // (end of P2)
    // P3 (MB-332): the board and file verbs (cli/board.rs)
    /// Publish files or folders now; --watch keeps one published into a channel
    Push(cli::board::PushArgs),
    /// Projects as TOML files: export, apply, check (docs/dev/projects.md)
    Projects(cli::board::ProjectsArgs),
    /// Workflows: edit one's file here (docs/dev/workflows.md)
    Workflows(cli::workflows::WorkflowsArgs),
    /// The board as a Claude Code channel (Claude Code starts it; see README)
    Channel(cli::board::ChannelArgs),
    /// Same as /pin: a link pinned to a channel's title bar, which agents see in get_channel (as you)
    Pin {
        /// https://… or pointman://…
        link: String,
        /// What to call it [default: from the link]
        title: Vec<String>,
        /// The channel's id (ch_N)
        #[arg(long)]
        channel: String,
    },
    /// Same as /unpin: a pinned link taken off a channel (as you)
    Unpin {
        /// The pinned link, or its title
        #[arg(required = true)]
        pin: Vec<String>,
        /// The channel's id (ch_N)
        #[arg(long)]
        channel: String,
    },
    /// GitHub: the github extension's own verbs (`github add`), beside the API's (`github get`; a PR's CI watched from a
    /// channel is `github-watches create`)
    Github(GithubArgs),
    // end P3
    // P1 (MB-330): extensions, cli/extensions.rs
    /// Add an extension, on every node or each --nodes names: `pointman add codex` is all agents need to run on
    /// Codex CLI (claude, codex and gemini are harnesses, from their makers). One that runs in core (GitHub) signs in. Not in
    /// the workspace's catalogue yet: an owner's add brings it in. With --url or --command, an MCP server (added
    /// again: changed)
    Add(cli::extensions::AddArgs),
    /// Move extensions to the newest version within their range (the old one runs until the new one has
    /// started), and harnesses `pointman add` installed to their newest, then the node to the build core runs, and
    /// restart agents' sessions an earlier build of it started, each when it's next idle
    Upgrade(cli::extensions::UpgradeArgs),
    /// Stop an extension, or remove a harness `pointman add` installed, on every node or each --nodes names (the
    /// catalogue keeps it; a harness you installed yourself stays); an MCP server goes everywhere
    Remove(cli::extensions::RemoveArgs),
    /// The workspace's extensions, harnesses and MCP servers, with the nodes that have each (--nodes: those nodes')
    List(cli::extensions::ListArgs),
    /// Sign in to an MCP server (OAuth) or an extension that runs in core, once for you, for every node or --nodes'
    SignIn {
        name: String,
        #[command(flatten)]
        nodes: cli::nodes::NodesArg,
    },
    /// Bring in your Claude Code MCP servers (~/.claude.json's own, not a project's) once, as MCP servers of the
    /// workspace's, leaving the board's own
    #[command(name = "import-mcp")]
    ImportMcp {
        /// Say what it would add and store, changing nothing
        #[arg(long)]
        dry_run: bool,
    },
    // end P1
    /// The server, for its admins: tokens and the catalogue of extensions, as you (serve, backups: where core is)
    Core(cli::core::CoreArgs), // MB-379
    /// (tests/cli_mirror.rs) each command and its verbs, as JSON, to check against the slash commands
    #[command(hide = true, name = "cli-tree")]
    CliTree,
    /// (The tests' stand-in core, node/tests/mock) frames on stdin, one a line, written the other way: `typed` reads
    /// today's `{"t": …}` objects and writes stream.proto's Frames, `today` the reverse; `null` for one that isn't one.
    #[command(hide = true)]
    Frames {
        #[arg(value_parser = ["typed", "today"])]
        way: String,
    },
    #[command(external_subcommand)]
    Other(Vec<String>),
}

// P2 (MB-331): `init`'s and `agents`' arguments, as the Python CLI's
#[derive(Args)]
struct InitArgs {
    /// Its name: letters, digits, - and _ [default: this machine's hostname]
    #[arg(long)]
    node: Option<String>,
    #[arg(long)]
    server: Option<String>,
    /// This node's token, or - to read it from stdin, out of `ps` (the Pointman app passes it there)
    #[arg(long)]
    token: Option<String>,
    /// The folder whose new work this machine publishes (asked for if left out)
    #[arg(long)]
    root: Option<String>,
    /// Replace this machine's agent.toml
    #[arg(long)]
    force: bool,
    /// Only write agent.toml
    #[arg(long)]
    no_service: bool,
    /// Pin your network's first device here without asking (its fingerprint is under Settings › This device
    /// on it). Your other devices are trusted through it
    #[arg(long, value_name = "FINGERPRINT")]
    trust_device: Vec<String>,
}

// MB-1011: `pointman up`'s arguments (cli/up.rs)
#[derive(Args)]
struct UpArgs {
    /// The local core's bundle (pointman-local-<platform>-<sha>.tar.gz), its .sha256 beside it [default: the one
    /// unpacked, else this version's, fetched and checked against the sha256 this build pins]
    #[arg(long)]
    bundle: Option<PathBuf>,
    /// A checkout of Pointman: Python's core runs from it beside the Rust core [default: the bundle's]
    #[arg(long)]
    python: Option<PathBuf>,
    /// The board owner's handle [default: the first word of your account's full name]
    #[arg(long)]
    owner: Option<String>,
    /// Postgres 16's bin folder, where the bundle has none (NixOS)
    #[arg(long)]
    postgres_bin: Option<PathBuf>,
    /// This machine's name [default: agent.toml's, else its hostname]
    #[arg(long)]
    node: Option<String>,
    /// The folder whose new work this machine publishes (asked for if left out)
    #[arg(long)]
    root: Option<String>,
    /// The first port tried for the board (the Rust core takes the next free one)
    #[arg(long, default_value_t = 8787)]
    port: u16,
}

#[derive(Args)]
struct AgentsArgs {
    #[command(subcommand)]
    cmd: AgentsCmd,
}

#[derive(Subcommand)]
enum AgentsCmd {
    /// Agents' sessions in this node restarted, each when it's next idle (never mid-turn): ended in its pane
    /// with /exit and its conversation resumed there, with the node's settings as they are now (a session keeps
    /// those it started with). Every one, or those named
    Restart {
        /// Their names on the board [default: every session in the node]
        names: Vec<String>,
        /// Only those an earlier build of the node started (what `pointman upgrade` restarts)
        #[arg(long)]
        outdated: bool,
        /// Say which would restart, changing nothing
        #[arg(long)]
        dry_run: bool,
        /// How each went since the node started
        #[arg(long, conflicts_with_all = ["outdated", "dry_run", "cancel"])]
        status: bool,
        /// Stop restarting those still waiting to be idle
        #[arg(long, conflicts_with_all = ["outdated", "dry_run"])]
        cancel: bool,
        /// The node's socket [default: this machine's node's]
        #[arg(long, hide = true)]
        socket: Option<PathBuf>,
    },
    /// Into this node's wake.toml: HANDLE --dir FOLDER [--model M]
    Add {
        handle: Option<String>,
        /// Folder the agent's sessions run in
        #[arg(long)]
        dir: Option<String>,
        /// Model for this agent's sessions [default: Claude Code's]
        #[arg(long)]
        model: Option<String>,
    },
    /// Out of this node's wake.toml
    Remove { handle: Option<String> },
    /// An agent as an agent profile's repo, to write its persona and release (MB-400): extension.toml from its
    /// settings (read as you), its face, AGENT.md, README and licence
    Export {
        /// Its name on the board
        name: String,
        /// A new or empty folder [default: ./pointman-<id>]
        folder: Option<PathBuf>,
        /// The GitHub account that publishes it [default: one to fill in]
        #[arg(long)]
        publisher: Option<String>,
        /// The profile's id [default: its name, a `-` as `_`]
        #[arg(long)]
        id: Option<String>,
    },
}
// (end of P2)

#[derive(Args)]
struct NodeArgs {
    #[command(subcommand)]
    cmd: NodeCmd,
}

#[derive(Subcommand)]
enum NodeCmd {
    // P2 (MB-331)
    /// install | remove: the Rust node as this machine's background service, which starts it at login and again if it
    /// stops (launchd on a Mac, systemd on Linux)
    Service {
        #[arg(value_parser = ["install", "remove"], default_value = "install")]
        action: String,
    },
    // (end of P2)
}

#[derive(Args)]
struct PostArgs {
    /// The channel: its id (ch_2800), or @handle for your DM with them
    channel: String,
    /// The message [default: stdin]
    text: Vec<String>,
    /// A reply in this post's thread (post_33052, or 33052)
    #[arg(long, value_name = "POST")]
    in_thread: Option<String>,
    /// The project task it's about: its ref (PFE-12) or id, as create_post's task
    #[arg(long)]
    task: Option<String>,
    /// Blocks drawn under the text (stats, tables, charts…), as create_post's blocks: a JSON file of them
    #[arg(long, value_name = "FILE")]
    blocks: Option<PathBuf>,
    /// Post as this token's member, not this machine
    #[arg(long)]
    token: Option<String>,
}

#[derive(Args)]
struct MemberArgs {
    #[command(subcommand)]
    cmd: MemberCmd,
}

#[derive(Subcommand)]
enum MemberCmd {
    /// Everyone in the workspace: kind, role, when last seen
    List,
}

#[derive(Args)]
struct GithubArgs {
    #[command(subcommand)]
    cmd: GithubCmd,
}

#[derive(Subcommand)]
enum GithubCmd {
    /// The github extension's own verbs (`/github add`), from core's table
    #[command(external_subcommand)]
    Other(Vec<String>),
}

#[derive(Args)]
struct MachineArgs {
    #[command(subcommand)]
    cmd: MachineCmd,
}

#[derive(Subcommand)]
enum MachineCmd {
    /// Each machine: whether its node is online, its key's state
    List,
    /// Approve a machine's key for secrets (compare its fingerprint first)
    Approve {
        machine: String,
        /// Only if the key is this one (what the machine shows)
        #[arg(long)]
        fingerprint: Option<String>,
    },
    /// Turn down the key a machine sent
    Reject { machine: String },
    /// Same as /machine rename: what its sessions are called from now on (its node then reports under the new
    /// name: its agent.toml's `name`), as you
    Rename { old: String, new: String },
    /// This machine's key, to compare with what the apps show before approving it
    Fingerprint {
        /// This machine's key for secrets [default: the node's]
        #[arg(long, hide = true)]
        key_file: Option<PathBuf>,
    },
    /// Make this machine's signing key (sudo; root's alone) and register it, to be let in like a device
    Key,
}

#[derive(Args)]
struct TracesArgs {
    #[command(subcommand)]
    cmd: TracesCmd,
}

#[derive(Subcommand)]
enum TracesCmd {
    /// Send the run logs already on this machine to core, oldest first: each run's events, masked, then its log.
    /// Paced, and resumable: runs core has already are skipped
    Backfill {
        /// Only runs whose logs changed on or after this day (YYYY-MM-DD, UTC)
        #[arg(long)]
        since: Option<String>,
        /// Milliseconds between batches
        #[arg(long, default_value_t = 200)]
        pause_ms: u64,
    },
}

#[derive(Args)]
struct VaultArgs {
    #[command(subcommand)]
    cmd: VaultCmd,
}

#[derive(Subcommand)]
enum VaultCmd {
    // P4 (MB-333): the vault as you, in cli/secrets.rs
    /// Store a secret, sealed here: pointman secrets add NAME "$VALUE" (no value: it asks, or reads a pipe)
    Add(cli::secrets::AddArgs),
    /// Same as /secrets share: one that's stored already, its chip posted in a channel as you, to reveal and copy in
    /// the apps (never its value)
    Share {
        name: String,
        /// The channel's id (ch_N)
        #[arg(long)]
        channel: String,
    },
    // end P4
    /// For agents: run one command with a secret: pointman secrets run TICKET -- cmd …
    Run {
        /// From the use_secret tool (one use, 5 minutes)
        ticket: String,
        /// For a whole-file secret: the variable that holds its temporary path
        #[arg(long, default_value = "MB_SECRET_FILE")]
        file_var: String,
        /// This machine's key for secrets [default: the node's]
        #[arg(long, hide = true)]
        key_file: Option<PathBuf>,
        /// -- then the command and its arguments
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
}

#[derive(Args)]
#[command(group = clap::ArgGroup::new("what").required(true).multiple(true).args(["questions", "require_signed"]))]
struct AllowArgs {
    /// Whether agents' questions here go to the apps as cards, and their answers come back: on or off
    #[arg(long, value_parser = ["on", "off"])]
    questions: Option<String>,
    /// What needs a trusted device's signature: shell, session, keys, answer, or default (shell, keys and
    /// answer once a device is trusted here: pointman init)
    #[arg(long, value_delimiter = ',')]
    require_signed: Option<Vec<String>>,
    /// The allowlist [default: ~/.config/pointman/node-allow.toml]
    #[arg(long)]
    allow_file: Option<PathBuf>,
}

#[derive(Args)]
struct UpdateArgs {
    /// The node's own job kinds from now on, in place of `run --kinds` (comma-separated; "" for none; `all` for
    /// every kind). Its extensions' kinds and `--reports`' stay
    #[arg(long, value_delimiter = ',', required = true)]
    kinds: Vec<String>,
    /// The node's socket [default: ~/.local/state/message-board/node.sock]
    #[arg(long)]
    socket: Option<PathBuf>,
}

#[derive(Args)]
struct RunArgs {
    /// The node's config (server, token, name) [default: $POINTMAN_AGENT_CONFIG or ~/.config/pointman/agent.toml]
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
    /// The job kinds this node takes from core (`all`: every kind this build takes)
    #[arg(long, value_delimiter = ',', default_value = "node_ping")]
    kinds: Vec<String>,
    /// Run this machine's extensions (rota, opendesign, …) and take their jobs: the Python node's
    /// extensions, moved here (MB-191). Off while the Python node still runs them.
    #[arg(long)]
    extensions: bool,
    /// The local socket for sessions [default: ~/.local/state/message-board/node.sock]
    #[arg(long)]
    socket: Option<PathBuf>,
    /// This machine's key for secrets, shared with the Python node [default: $POINTMAN_AGENT_STATE/secret.key,
    /// else ~/Library/Application Support/message-board/agent/secret.key on a Mac]
    #[arg(long)]
    key_file: Option<PathBuf>,
    /// What core may run here: folders, terminals and more [default: ~/.config/pointman/node-allow.toml]
    #[arg(long)]
    allow_file: Option<PathBuf>,
    /// The claude to run [default: claude on PATH, else /opt/homebrew/bin, ~/.local/bin, ...]
    #[arg(long)]
    claude_bin: Option<PathBuf>,
    /// Where agents' board tokens are looked up [default: ~/.claude.json]
    #[arg(long, hide = true)]
    claude_json: Option<PathBuf>,
    /// Agents' token files [default: ~/.config/pointman/agents]
    #[arg(long, hide = true)]
    agents_dir: Option<PathBuf>,
    /// How often resident sessions are looked at, in milliseconds
    #[arg(long, default_value_t = 500, hide = true)]
    wake_poll_ms: u64,
    /// The shell terminals open, and resident sessions start in [default: the person's login shell]
    #[arg(long, hide = true)]
    shell: Option<PathBuf>,
    /// Seconds a resident session's shell has to start its program before the session is put away (MB-801)
    #[arg(long, default_value_t = sessions::STARTS_WITHIN.as_secs(), hide = true)]
    session_start_secs: u64,
    /// How long starting a resident session waits for it to get past starting up, in milliseconds
    #[arg(long, default_value_t = 15_000, hide = true)]
    session_settle_ms: u64,
    /// Seconds without a frame before a terminal is closed
    #[arg(long, default_value_t = terminals::IDLE.as_secs(), hide = true)]
    terminal_idle_secs: u64,
    /// Seconds a video pane stays open with no path attached
    #[arg(long, default_value_t = video::NO_VIEWER.as_secs(), hide = true)]
    video_no_viewer_secs: u64,
    /// Terminals' direct listener only on this address, e.g. 127.0.0.1:0, or off for none [default: every interface, on
    /// agent.toml's `[terminals] direct_port`]
    #[arg(long, hide = true)]
    direct_listen: Option<String>,
    /// The node's iroh endpoint: off, relays (our relays, core's list), or only on an address with no relay (tests)
    /// [default: relays, unless agent.toml's `[terminals] iroh` is false]
    #[arg(long, hide = true)]
    iroh: Option<String>,
    /// Send the machine's heartbeat, its open Claude Code sessions and its metrics, as the Python node
    /// did (reports.rs): on once this is the machine's only node
    #[arg(long)]
    reports: bool,
    /// Where node health, wakes and spawns find claude, codex, gemini, brew and npm, and nowhere else (tests)
    #[arg(long, hide = true)]
    health_tools: Option<PathBuf>,
    /// Run as the Pointman app's node, its Login Items job (macos/Node): it logs to
    /// ~/Library/Logs/message-board-node.log and takes over from a node `pointman init` set up here
    #[arg(long, hide = true)]
    from_app: bool,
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
    /// One of the node's MCP servers (an extension's: spacesheep) instead of the board, for the session's
    /// person; --socket is then the node's mcp.sock [default: in its state folder]
    #[arg(long)]
    server: Option<String>,
    /// Every workspace MCP server the session's agent is given, through list_tools and call_tool (EXT-174);
    /// --socket is the node's mcp.sock, as for --server
    #[arg(long, conflicts_with = "server")]
    gateway: bool,
    /// Seconds between a session's looks at whether its person has signed in (--server)
    #[arg(long, default_value_t = 20.0, hide = true)]
    watch_every: f64,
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
    /// Time `pointman-node mcp` from launch to answering initialize, instead
    #[arg(long)]
    startup: bool,
}

#[derive(Args)]
struct XferBenchArgs {
    /// offer, fetch, or id (the endpoint ID --key gives, to be let through a relay)
    #[arg(value_parser = ["offer", "fetch", "id"])]
    what: String,
    /// offer: the file; fetch: the JSON line offer printed
    #[arg(default_value = "")]
    given: String,
    /// The endpoint's key, made if it isn't there [default: a new one each time]
    #[arg(long)]
    key: Option<PathBuf>,
    /// A relay to go through (repeat for more) [default: none: direct paths only]
    #[arg(long)]
    relay: Vec<String>,
    /// fetch: where it goes
    #[arg(long, default_value = ".")]
    into: PathBuf,
    /// Only this address, no relay (127.0.0.1:0 for two on one machine) [default: the --relay list, as the node takes core's]
    #[arg(long)]
    local: Option<std::net::SocketAddr>,
    /// fetch: connections at once
    #[arg(long, default_value_t = deliveries::LANES)]
    lanes: usize,
    /// fetch: streams on each
    #[arg(long, default_value_t = deliveries::EACH)]
    each: usize,
    /// fetch: the chunk, in MiB
    #[arg(long, default_value_t = deliveries::CHUNK >> 20)]
    chunk_mb: u64,
    /// fetch: take a relay too, when there's no direct path (the jobs go by the board instead)
    #[arg(long)]
    any_path: bool,
}

/// Logs go to stderr. The level is `$MB_NODE_LOG` (error, warn, info, debug, trace), else `default`.
fn logging(default: LevelFilter) {
    let level = std::env::var("MB_NODE_LOG").ok().and_then(|l| l.parse().ok()).unwrap_or(default);
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_ansi(false).with_max_level(level).init();
}

/// A running node's logging: the console as above, and its lines kept for Grafana too (logs.rs).
fn node_logging(default: LevelFilter) {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::Layer as _;
    let level = std::env::var("MB_NODE_LOG").ok().and_then(|l| l.parse().ok()).unwrap_or(default);
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr).with_ansi(false).with_filter(level))
        .with(logs::Keep)
        .init();
}

/// Several threads, so one task stuck in a system call (a file macOS makes wait, thread 5179 [5323]) can't
/// stop the stream, the other jobs and the panes with it.
fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()
}

/// `pointman traces backfill`: this machine's run logs to core, as its node (its token), printing each run as it goes.
fn backfill_here(since: Option<String>, pause_ms: u64) -> Result<()> {
    let since = match since.as_deref() {
        Some(day) => {
            let secs = usage::when(&format!("{day}T00:00:00Z")).with_context(|| format!("--since {day}: YYYY-MM-DD"))?;
            Some((secs * 1000.0) as i64)
        }
        None => None,
    };
    let board = cli::board()?;
    let state_dir = config::default_socket().parent().map(PathBuf::from).unwrap_or_else(config::home);
    let logs = wakes::run_logs(&state_dir);
    let files = files::Files::over_https(board.token.clone(), board.server.clone(), 4, files::PART_SIZE);
    let rt = runtime()?;
    let say = |line: &str| println!("{line}");
    let done = rt.block_on(traces::backfill(
        files.as_ref(),
        &logs,
        since,
        std::time::Duration::from_millis(pause_ms),
        &say,
    ));
    println!(
        "{} runs sent ({} events), {} skipped (sent before, going on, or not Claude Code's), {} not sent",
        done.runs, done.events, done.skipped, done.failed
    );
    if done.failed > 0 {
        bail!("{} runs weren't sent: run it again to try them again", done.failed);
    }
    Ok(())
}

fn main() -> Result<()> {
    types::install_registry(); // TYPES-6: an Any (a Custom block's value) reads and writes in the standard JSON
    // PT-4: plain `pm` on a terminal opens the view (cli/view.rs); anywhere else it prints help, as before
    if cli::view::here() {
        return cli::view::run(None);
    }
    // P2 (MB-331): `run --node` names this machine's node (cli/setup.rs)
    let here = || cli::setup::node_here(&config::default_config_path());
    // TYPES-4, TYPES-8: beside clap's own, the commands read from the .proto files (`pointman tasks list`, cli/typed.rs),
    // read only when the first word isn't clap's alone, so `pointman mcp` and hooks start as fast as before
    let argv = cli::setup::argv(std::env::args_os().collect(), &here)?;
    let own = <Cli as clap::CommandFactory>::command();
    let mine = argv
        .get(1)
        .and_then(|w| w.to_str())
        .is_some_and(|w| own.find_subcommand(w).is_some() && !cli::typed::SHARED.contains(&w));
    let mut tree = if mine { own } else { cli::typed::with_commands(own) };
    let matches = tree.try_get_matches_from_mut(argv).unwrap_or_else(|e| e.exit());
    if let Some((door, args)) = cli::typed::matched(&matches) {
        return cli::typed::run(door, args);
    }
    let cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap_or_else(|e| e.format(&mut tree).exit());
    match cli.cmd {
        Cmd::Run(a) => {
            if a.from_app {
                cli::setup::from_app_here()?;
            }
            node_logging(LevelFilter::INFO);
            let rt = runtime()?;
            let ran = rt.block_on(run(*a));
            // a read that macOS holds (a folder waiting on a privacy prompt) is on a blocking thread: the node
            // ends without waiting for it
            rt.shutdown_timeout(std::time::Duration::from_secs(2));
            ran
        }
        Cmd::Allow(a) => allow(a),
        Cmd::Post(a) => {
            let board = cli::board()?;
            cli::post::run(
                &board.core(a.token.as_deref())?,
                &a.channel,
                &a.text,
                a.in_thread.as_deref(),
                a.task.as_deref(),
                a.blocks.as_deref(),
            )
        }
        Cmd::Vault(VaultArgs { cmd: VaultCmd::Run { ticket, file_var, key_file, command } }) => {
            let board = cli::board()?;
            let key = key_file.map(|p| config::expand(&p)).unwrap_or_else(secrets::default_key_file);
            let code = cli::vault::run(&board.core(None)?, &board.name, &key, &ticket, &file_var, &command)?;
            std::process::exit(code)
        }
        // P4 (MB-333): secrets add | share, as you
        Cmd::Vault(VaultArgs { cmd: VaultCmd::Add(a) }) => cli::secrets::add(&cli::board()?, a),
        Cmd::Vault(VaultArgs { cmd: VaultCmd::Share { name, channel } }) => {
            cli::slash::run_here(cli::slash::secrets_share(&name, &channel))
        }
        // end P4
        Cmd::Machine(MachineArgs { cmd }) => match cmd {
            MachineCmd::Fingerprint { key_file } => cli::machine::fingerprint(
                &key_file.map(|p| config::expand(&p)).unwrap_or_else(secrets::default_key_file),
            ),
            MachineCmd::Key => cli::machine::key(&cli::machine::sign_key_path()),
            MachineCmd::List => cli::machine::list(&cli::board()?),
            MachineCmd::Approve { machine, fingerprint } => cli::machine::approve(&machine, fingerprint.as_deref()),
            MachineCmd::Reject { machine } => cli::machine::reject(&machine),
            MachineCmd::Rename { old, new } => cli::slash::run_here(cli::slash::machine_rename(&old, &new)),
        },
        Cmd::Member(MemberArgs { cmd: MemberCmd::List }) => cli::member::list(&cli::board()?.core(None)?),
        // thread 7431 [13755]: the slash commands, in the same words, through core's run as you (/member add|remove,
        // /token and /pair make a token or a pairing, so they're the apps' alone: James, [13870])
        Cmd::Agent { name, verb, rest } => cli::slash::run_here(cli::slash::agent(&name, verb.as_deref(), &rest)),
        Cmd::Pin { link, title, channel } => cli::slash::run_here(cli::slash::pin(&link, &title, &channel)),
        Cmd::Unpin { pin, channel } => cli::slash::run_here(cli::slash::unpin(&pin, &channel)),
        Cmd::Github(GithubArgs { cmd: GithubCmd::Other(args) }) => {
            cli::slash::extension_here(&[vec!["github".to_string()], args].concat())
        }
        Cmd::CliTree => {
            println!("{}", cli::tree::of(&cli::typed::with_commands(<Cli as clap::CommandFactory>::command())));
            Ok(())
        }
        Cmd::Frames { way } => frames::convert(way == "typed"),
        // P2 (MB-331): setup and sessions (cli/setup.rs)
        Cmd::Init(a) => {
            let token = match a.token.as_deref() {
                Some("-") => Some(cli::setup::token_from(&mut std::io::stdin().lock())?),
                _ => a.token.clone(),
            };
            let init = cli::setup::Init {
                node: a.node.as_deref(),
                server: a.server.as_deref(),
                token: token.as_deref(),
                root: a.root.as_deref(),
                force: a.force,
                no_service: a.no_service,
                trust_device: &a.trust_device,
                pin: None,
            };
            // each device trusted is pinned as `pointman devices list` lists them
            cli::setup::init_here(&init, &mut |fp| {
                cli::devices::pin(&wakes::default_allow_file(), fp)
                    .map(|said| println!("{said}"))
                    .map_err(|e| eprintln!("Error: {e:#}"))
                    .is_ok()
            })
        }
        #[cfg(unix)]
        Cmd::Up(a) => cli::up::up_here(&cli::up::Up {
            bundle: a.bundle.as_deref(),
            python: a.python.as_deref(),
            owner: a.owner.as_deref(),
            postgres_bin: a.postgres_bin.as_deref(),
            node: a.node.as_deref(),
            root: a.root.as_deref(),
            port: a.port,
            releases: cli::up::releases(),
            pin: cli::up::PIN,
        }),
        #[cfg(unix)]
        Cmd::Down => cli::up::down_here(),
        #[cfg(unix)]
        Cmd::Pair { machine, close } => cli::pair::run(machine, close),
        #[cfg(unix)]
        Cmd::Join { link, node, root, force } => {
            cli::join::run(&link, node.as_deref(), root.as_deref(), force, &mut |fp| {
                cli::devices::pin(&wakes::default_allow_file(), fp)
                    .map(|said| println!("{said}"))
                    .map_err(|e| eprintln!("Error: {e:#}"))
                    .is_ok()
            })
        }
        #[cfg(not(unix))]
        Cmd::Up(_) | Cmd::Down | Cmd::Pair { .. } | Cmd::Join { .. } => {
            anyhow::bail!("{}", crate::compat::not_yet("a local board"))
        }
        Cmd::Node(NodeArgs { cmd: NodeCmd::Service { action } }) => cli::setup::service_here(&action),
        Cmd::Gc { dry_run } => cli::agents::gc_here(dry_run),
        Cmd::Traces(TracesArgs { cmd: TracesCmd::Backfill { since, pause_ms } }) => backfill_here(since, pause_ms),
        Cmd::Connect { url } => cli::setup::connect_here(&url),
        Cmd::Restart { nodes } => cli::setup::restart_here(&nodes.nodes),
        Cmd::View { screen } => cli::view::run(Some(screen)),
        Cmd::Status { nodes } => cli::setup::status_here(&nodes.nodes),
        Cmd::Agents(AgentsArgs { cmd: AgentsCmd::Export { name, folder, publisher, id } }) => {
            cli::profile::export(&name, folder.as_deref(), publisher.as_deref(), id.as_deref())
        }
        Cmd::Agents(AgentsArgs { cmd: AgentsCmd::Restart { names, outdated, dry_run, status, cancel, socket } }) => {
            cli::agents::restart_here(
                &cli::agents::Restart { names: &names, dry_run, status, cancel, outdated },
                socket.as_deref(),
            )
        }
        Cmd::Agents(AgentsArgs { cmd }) => {
            let (action, handle, dir, model) = match &cmd {
                AgentsCmd::Add { handle, dir, model } => ("add", handle.as_deref(), dir.as_deref(), model.as_deref()),
                AgentsCmd::Remove { handle } => ("remove", handle.as_deref(), None, None),
                AgentsCmd::Restart { .. } | AgentsCmd::Export { .. } => unreachable!("matched above"),
            };
            cli::setup::agents_here(&cli::setup::Agents { action, handle, dir, model })
        }
        Cmd::Spawn { name, rest, profile, node, no_open, channel } => cli::setup::spawn_here(&cli::setup::Spawn {
            name: &name,
            rest: &rest,
            profile: profile.as_deref(),
            node: node.as_deref(),
            no_open,
            channel: channel.as_deref(),
        }),
        Cmd::Despawn { name } => cli::setup::despawn_here(&name),
        Cmd::Approve { approval, config } => {
            cli::approve::run(&approval, config.as_deref()).map(|said| println!("{said}"))
        }
        // (end of P2)
        // P3 (MB-332)
        Cmd::Permissions(a) => cli::permissions::run(a),
        Cmd::Config(a) => cli::settings::run(a),
        Cmd::Themes(a) => cli::themes::run(a),
        Cmd::Devices(a) => cli::devices::run(a),
        Cmd::Attach(a) => cli::attach::run(a), // P9 (MB-346)
        Cmd::Push(a) => cli::board::push(a),
        Cmd::Projects(a) => cli::board::projects(a),
        Cmd::Workflows(a) => cli::workflows::run(a),
        Cmd::Channel(a) => cli::board::channel(a),
        // end P3
        Cmd::Other(args) => cli::other(&args),
        // P1 (MB-330): extensions
        Cmd::Add(a) => cli::extensions::add(a),
        Cmd::Upgrade(a) => cli::extensions::upgrade(a),
        Cmd::Remove(a) => cli::extensions::remove(a),
        Cmd::List(a) => cli::extensions::list(a),
        Cmd::SignIn { name, nodes } => cli::extensions::sign_in(&name, &nodes.nodes),
        // end P1
        Cmd::Core(a) => cli::core::run(a), // MB-379
        Cmd::ImportMcp { dry_run } => {
            let file = config::home().join(".claude.json");
            if cli::mcp_servers::import(&cli::board()?, &file, dry_run)? > 0 {
                std::process::exit(1);
            }
            Ok(())
        }
        Cmd::Mcp(a) => {
            logging(LevelFilter::WARN);
            let server = if a.gateway { Some(crate::extensions::mcp::GATEWAY.to_string()) } else { a.server };
            if let Some(server) = server {
                let socket = a.socket.map(|p| config::expand(&p)).unwrap_or_else(mcp_bridge::default_socket);
                let every = Duration::from_secs_f64(a.watch_every.max(1.0));
                return runtime()?.block_on(mcp_bridge::run(server, socket, every));
            }
            let socket = a.socket.map(|p| config::expand(&p)).unwrap_or_else(config::default_socket);
            let (wait, after) =
                (Duration::from_secs_f64(a.wait.max(0.0)), Duration::from_secs_f64(a.cache_after.max(0.0)));
            runtime()?.block_on(relay::run(socket, wait, after))
        }
        Cmd::Update(a) => {
            logging(LevelFilter::WARN);
            let socket = a.socket.map(|p| config::expand(&p)).unwrap_or_else(config::default_socket);
            runtime()?.block_on(update(socket, cli::setup::expand_kinds(a.kinds)))
        }
        Cmd::SessionExec { file } => std::process::exit(sessions::exec_launch(&file)),
        Cmd::Hook { what, socket } => {
            let socket = socket.map(|p| config::expand(&p)).unwrap_or_else(config::default_socket);
            match what.as_str() {
                "install" | "remove" | "status" => hooks::cli(&what, &permissions::settings_file(), &socket),
                // what Claude Code runs: always 0, at once, nothing on stdout
                event => std::process::exit(hooks::run(event, &socket)),
            }
        }
        Cmd::RunKeep { logs, run, harness, extensions, argv } => {
            std::process::exit(runs::keep(&logs, run, &harness, extensions.as_deref(), &argv))
        }
        Cmd::TermKeep {
            dir,
            id,
            shell,
            command,
            folder,
            cols,
            rows,
            alone_secs,
            node_exe,
            #[cfg(debug_assertions)]
            any_peer,
        } => {
            let alone = Duration::from_secs(alone_secs);
            let node_exe = node_exe.or_else(|| std::env::current_exe().ok()).unwrap_or_default();
            let spec = termkeep::Spec { dir, id, shell, command, folder, cols, rows, alone, node_exe };
            #[cfg(debug_assertions)]
            if any_peer {
                std::process::exit(termkeep::keep_for_any_peer(spec))
            }
            std::process::exit(termkeep::keep(spec))
        }
        Cmd::XferBench(a) => {
            logging(LevelFilter::INFO);
            let listed = a.relay.iter().map(|u| relays::Relay { url: u.clone(), quic_port: Some(7842) }).collect();
            let mode = a.local.map(irohpaths::Mode::Local).unwrap_or(irohpaths::Mode::Relays(relays::Relays::new(listed)));
            let tuning = deliveries::Tuning {
                lanes: a.lanes.max(1),
                each: a.each.max(1),
                chunk: (a.chunk_mb.max(1)) << 20,
                direct_within: (!a.any_path).then_some(deliveries::DIRECT_WITHIN),
                ..Default::default()
            };
            runtime()?.block_on(deliveries::bench(&a.what, &a.given, &a.into, mode, tuning, a.key.as_deref()))
        }
        Cmd::Bench(a) => {
            logging(LevelFilter::WARN);
            let socket = a.socket.map(|p| config::expand(&p)).unwrap_or_else(config::default_socket);
            runtime()?.block_on(bench::run(socket, a.n, a.method, a.startup))
        }
    }
}

fn allow(a: AllowArgs) -> Result<()> {
    let file = a.allow_file.map(|p| config::expand(&p)).unwrap_or_else(wakes::default_allow_file);
    if let Some(q) = &a.questions {
        let on = wakes::allow_questions(&file, q == "on").map_err(anyhow::Error::msg)?;
        let how = if on { "sends agents' questions to the apps as cards" } else { "keeps agents' questions here" };
        println!("{} {how}", file.display());
    }
    if let Some(what) = &a.require_signed {
        match wakes::set_require_signed(&file, what).map_err(anyhow::Error::msg)? {
            Some(list) => println!("{} needs a signature for: {}", file.display(), list.join(", ")),
            None => println!("{} needs a signature for shell, keys and answer once a device is trusted", file.display()),
        }
    }
    Ok(())
}

async fn run(a: RunArgs) -> Result<()> {
    match compat::more_open_files() {
        Some((was, now)) if now > was => info!("open files: this node may hold {now} at once (it had {was})"),
        Some((was, _)) => info!("open files: this node may hold {was} at once"),
        None => {}
    }
    // MB-117: ~/.config/message-board into ~/.config/pointman, once; only for the node that runs from its
    // own agent.toml, so a test's node (its own config, server or token) never moves the real folder
    let own_config =
        a.config.is_none() && a.server.is_none() && a.token_file.is_none() && config::env("AGENT_CONFIG").is_none();
    if own_config {
        for line in config::move_old_config(&config::home(), &config::config_dir()) {
            info!("config: {line}");
        }
    }
    let extensions_dir = config::extensions_dir(a.config.as_deref());
    harnessmanifest::set_dir(&extensions_dir); // the harnesses installed there as extensions
    // --direct-listen (tests) replaces agent.toml's port: an address, or off
    let trust_offline = config::trust_offline(a.config.as_deref());
    let (direct_listen, direct_port) = match a.direct_listen.as_deref() {
        Some("off") => (None, 0),
        Some(addr) => (Some(anyhow::Context::with_context(addr.parse(), || format!("--direct-listen {addr}"))?), 0),
        None => (None, config::direct_port(a.config.as_deref())),
    };
    // our relays, as core lists them, taken up by the node's iroh endpoint as they change (relays.rs)
    let relay_list = relays::Relays::new(Vec::new());
    let iroh_mode = match a.iroh.as_deref() {
        Some("off") => irohpaths::Mode::Off,
        Some("relays") => irohpaths::Mode::Relays(relay_list.clone()),
        Some(addr) => irohpaths::Mode::Local(anyhow::Context::with_context(addr.parse(), || format!("--iroh {addr}"))?),
        None if config::iroh(a.config.as_deref()) => irohpaths::Mode::Relays(relay_list.clone()),
        None => irohpaths::Mode::Off,
    };
    let agent_config = a.config.as_ref().map(|p| config::expand(p)).unwrap_or_else(config::default_config_path);
    let deliveries_config = config::deliveries(a.config.as_deref());
    let cfg = config::load(&config::Overrides {
        config: a.config,
        server: a.server,
        token_file: a.token_file,
        name: a.name,
        machine: a.machine,
    })?;
    // the machine's node health is this node's to report, so its checks and fixes are too (MB-350)
    // and its own settings, node.toml, changed from the apps (nodesettings.rs, MB-782)
    let added_kinds: Vec<String> = if a.reports {
        health::report::KINDS.into_iter().chain([nodesettings::KIND]).map(String::from).collect()
    } else {
        vec![]
    };
    let mut kinds = cli::setup::expand_kinds(a.kinds);
    if kinds.iter().any(|k| k.trim() == "spawn") {
        // it runs agent profiles (AP1, MB-399), and says so: core spawns from one only on a node that does
        kinds.push(profiles::KIND.into());
    }
    if kinds.iter().any(|k| matches!(k.trim(), "spawn" | "agent.wake")) {
        // A spawn or wake can install the harness it needs.
        kinds.push(harnesses::INSTALL_KIND.into());
    }
    let (server, token, dir) = (cfg.server.clone(), cfg.token.clone(), extensions_dir.clone());
    let startup_upgrades = tokio::task::spawn_blocking(move || {
        if let Err(e) = harnesses::move_program_directory(&config::home()) {
            warn!("moving the node's harness programs: {e}");
        }
        cli::extensions::upgrade_refused_extensions(&server, &token, &dir, &extensions::default_state_dir())
    })
    .await?;
    let base_kinds = stream::clean_kinds(kinds.into_iter().chain(added_kinds.clone()));
    // the coding harnesses installed here, in the hello: core refuses a spawn or wake for one that isn't (harnesses.rs);
    // wakes and spawns find them the same way
    let given_claude = a.claude_bin.as_ref().map(|p| config::expand(p));
    let harness_search = match &a.health_tools {
        Some(t) => harnesses::Search::only(config::expand(t), given_claude),
        None => harnesses::Search::here(given_claude),
    };
    let offer =
        proto::Offer { kinds: base_kinds.clone(), harnesses: harnesses::installed(&harness_search), ..Default::default() };
    let url = config::stream_url(&cfg.server)?;
    // a board on your Wi-Fi: agent.toml's pin (`pointman join`), its host trusting that key alone
    let pin = cfg.file.as_deref().map(pinned::Pin::in_file).transpose()?.flatten();
    let tls = if url.starts_with("wss://") { Some(stream::tls_config_for(pin.as_ref())?) } else { None };
    let (token, server) = (cfg.token.clone(), cfg.server.clone());
    let link =
        stream::Link { url, tls, token: cfg.token, name: cfg.name.clone(), machine: cfg.machine, config: cfg.file };
    let socket_path = a.socket.map(|p| config::expand(&p)).unwrap_or_else(config::default_socket);
    // SIGINT and SIGTERM are ours before the socket is there: one that came between the socket and the rest
    // of the start-up took the default action and killed the node (node_stops_cleanly_and_removes_its_socket
    // failed so under load, MB-382)
    let stop = stop_signals();
    let listener = socket::bind(&socket_path)?;
    info!("pointman {} as {} on {}, taking {:?}", proto::VERSION, link.name, link.machine, offer.kinds);

    let takes_secrets = offer.kinds.iter().any(|k| secrets::is_secret_kind(k));
    let key_file = a.key_file.map(|p| config::expand(&p)).unwrap_or_else(secrets::default_key_file);
    let key_stamp_file = key_file.clone();
    let vault = secrets::Vault::new(key_file, link.machine.clone(), config::home());
    if takes_secrets {
        // a key that can't be read stops the node now, not at its first secret
        vault.key().map_err(|e| anyhow::anyhow!("this machine's key for secrets: {e}"))?;
    }

    let state_dir = socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home);
    let status_file = state_dir.join("status.json");
    // resident sessions, each in a terminal of its own (sessions.rs, MB-461)
    let sessions = sessions::Sessions::new(sessions::Options {
        state_dir,
        exe: std::env::current_exe()?,
        node_exe: termkeep::node_exe(),
        shell: a.shell.clone().map(|p| config::expand(&p)).unwrap_or_else(terminals::login_shell),
        settle: Duration::from_millis(a.session_settle_ms),
        alone: sessions::ALONE,
        starts_within: Duration::from_secs(a.session_start_secs),
    });
    // what sessions' Claude Code hooks say they're doing (hooks.rs): the word on their state, and agents' records
    // ("Needs you") from it
    let status = status::Status::new(Some(status_file));
    sessions.set_status(status.clone());
    // the sessions a node before this one left running, from their keepers: before anything asks for them (the
    // apps' session terminals carried on, the waker)
    sessions.adopt().await;

    let stream = stream::Stream::new(offer);
    members::serve(std::sync::Arc::new(calls::StreamCore(stream.clone())));
    // node.toml's [keep_awake]: a power assertion (a Mac) or a logind lock (Linux) while its mode says so (awake/,
    // MB-577, MB-781)
    let awake = awake::Keeper::new(awake::path(), awake::power());
    // node.toml, its version and what keeping the machine awake comes to, to core after each look when they change:
    // core's Node.settings, settings_version and awake (nodesettings.rs, MB-782). The first look before the stream
    // starts, so its first hello says them.
    let reporter = nodesettings::Reporter::new(stream.clone());
    awake.after_each_look(std::sync::Arc::new(move |k: &awake::Keeper| {
        reporter.tick(k);
    }));
    let first = awake.clone();
    let _ = tokio::task::spawn_blocking(move || first.look()).await;
    awake.start();
    if matches!(iroh_mode, irohpaths::Mode::Relays(_)) {
        // its endpoint registered with core for this machine, so our relays let it through, now and every 6 h
        match irohpaths::key(&irohpaths::key_file()) {
            Ok(k) => drop(relay_list.follow(stream.clone(), k.public().to_string())),
            Err(e) => warn!("relays: {e}; the node's iroh endpoint goes without our relays"),
        }
    }
    // Needs you records, from its agents' sessions (status.rs) and its shells' OSC 7501 (terminals.rs), to core
    // as the node's whole set (needs.rs)
    let needs = needs::Needs::new(link.machine.clone(), stream.clone());
    status.set_needs(needs.clone());
    needs.start();
    let (shutdown_tx, shutdown) = watch::channel(false);
    let recovery_stop = shutdown.clone();
    let config_stop = shutdown.clone(); // app.toml's follower ends with the node too (MB-366)
    let themes_stop = shutdown.clone(); // and the themes folder's (MB-382)
    let vault_stop = shutdown.clone(); // and the vault cache's syncs and journal (MB-730)
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let machine = link.machine.clone();
    let machine_name = link.machine.clone();
    let connection = tokio::spawn(stream.clone().run(link, cmd_tx, shutdown));
    logs::start(stream.clone(), machine_name.clone()); // its log lines to Grafana, while core passes them on
    // and its Claude Code sessions' own telemetry, through a relay on the loopback
    otlp::start(stream.clone(), machine_name.clone(), socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home));
    let allow_file = a.allow_file.map(|p| config::expand(&p)).unwrap_or_else(wakes::default_allow_file);
    harnesses::follow(stream.clone(), harness_search.clone());
    if base_kinds.iter().any(|k| k == "spawn") {
        // every node's own folder for agents, there from its first start (James, thread 1018 [6064])
        if let Err(e) = wakes::ensure_agents_home() {
            warn!("agents' own folder {}: {e}", wakes::AGENTS_HOME);
        }
    }
    let claude_bin = a.claude_bin.map(|p| config::expand(&p));
    let board = {
        let mut b = wakes::Board::default_sources();
        if let Some(p) = a.claude_json {
            b.claude_json = config::expand(&p);
        }
        if let Some(p) = a.agents_dir {
            b.agents_dir = config::expand(&p);
        }
        b
    };
    // spawned agents' token files go where wakes read them, and an agent moved here from another machine's
    let agents_dir = board.agents_dir.clone();
    let agents_dir_for_moves = board.agents_dir.clone();
    let waker = wakes::Waker::new(
        wakes::Options {
            allow_file: allow_file.clone(),
            harnesses: harness_search.clone(),
            board,
            relay: wakes::Relay { exe: std::env::current_exe()?, socket: socket_path.clone(), machine },
            state_dir: socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home),
            extensions_dir: extensions_dir.clone(),
            extension_state: extensions::default_state_dir().join("extensions"),
            poll: Duration::from_millis(a.wake_poll_ms.max(50)),
            board_url: server.clone(),
            vault: Some(vault.clone()),
        },
        sessions.clone(),
        stream.clone(),
    );
    waker.set_status(status.clone());
    tokio::spawn(waker.clone().monitor());
    // a despawn closes the agent's session through the waker
    let spawns = spawns::Spawns::new(
        spawns::Options {
            harnesses: harness_search.clone(),
            machine: machine_name.clone(),
            agents_dir,
            mcp_dir: wakes::mcp_dir(&socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home)),
            extensions_dir: extensions_dir.clone(),
            extension_state: extensions::default_state_dir().join("extensions"),
        },
        stream.clone(),
        Some(waker.clone()),
    );
    // each run's trace to core (MB-669): its events over the stream, its log's bytes over HTTPS with the token
    waker.runs.traces().set_core(files::Files::new(stream.clone(), Some(token.clone()), server.clone()));
    // agents' live sessions in calls hosted on other machines, and other machines' agents in the calls hosted here
    let call_relay = callrelay::Relay::new(
        std::sync::Arc::new(callrelay::CoreWire { stream: stream.clone(), machine: machine_name.clone() }),
        waker.clone(),
    );
    call_relay.start(&stream);
    // what agents in calls see of what's shared (VOICE-33): their turns' frames, their look tool, those relayed in
    let sight = call_sight::Sight::new();
    call_relay.set_sight(sight.clone());
    sight.set_away(call_relay.clone());
    {
        // a socket call's session (X-MB-Session), the agent the waker started as it, while its run is a live one
        let (status, waker) = (status.clone(), waker.clone());
        sight.set_sessions(std::sync::Arc::new(move |session: &str| {
            status.agent_of(session).and_then(|handle| waker.runs.live_session(&handle))
        }));
    }
    let extensions = a.extensions.then(|| {
        // the node's own uv for Python extensions, fetched in the background when it's missing or another pin's
        // (uv.rs); never by a test's node
        let exe = std::env::current_exe().ok();
        let uv = uv::at_start(&config::home(), exe.as_deref(), own_config, uv::Source::here());
        let (python, sdk) = extensions::python_runtime(&extensions::default_state_dir());
        let x = extensions::Extensions::new(
            extensions::Options {
                extensions_dir: extensions_dir.clone(),
                state_dir: extensions::default_state_dir(),
                agent_config: agent_config.clone(),
                config_dir: extensions::settings::default_root(),
                node: cfg.name.clone(),
                machine: machine_name.clone(),
                base_kinds: base_kinds.clone(),
                python,
                sdk,
                uv,
            },
            stream.clone(),
            vault.clone(),
        );
        x.set_files(files::Files::new(stream.clone(), Some(token.clone()), server.clone()));
        x.set_core(server.clone(), token.clone()); // the apps' installs fetch core's packages over HTTPS
        x.set_harnesses(harness_search.clone()); // and install harnesses from their makers (pm add codex)
        x.set_harness_home_root(socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home));
        x.set_core_url(&server);
        // and agents.sessions the agents the waker woke (thread 6914)
        let (woken, wake_toml) = (waker.clone(), cli::setup::wake_path());
        x.set_agents(std::sync::Arc::new(move || woken.agent_sessions(&wake_toml)));
        // and what each of their runs is doing as it goes, as core has it (agent.run; EXT-198)
        let (woken, told) = (waker.clone(), x.clone());
        waker.runs.traces().set_tell(traces::Tell {
            who: Box::new(move |run| woken.agent_run(run)),
            send: Box::new(move |m| told.agent_run(m)),
        });
        // and agents join voice calls through it (VOICE-6), those on other machines through core (VOICE-23)
        x.set_live(call_relay.clone());
        x.set_sight(sight.clone());
        // and it hosts calls, with the engine built into it (VOICE-16), started with the node as node.toml's
        // `calls_warm` says on a node of its own config (a test's starts it at its first call)
        x.start_calls(match own_config {
            true => nodetoml::read(&nodetoml::path()).ok().and_then(|t| t.calls_warm).unwrap_or_default(),
            false => nodetoml::CallsWarm::Never,
        });
        x.start();
        // the seals of the vault it keeps, in step with core, and their uses journalled to it (MB-730)
        x.follow_vault(vault_stop);
        // rota picks each woken run's account (the waker's session hooks)
        waker.runs.set_hooks(x.clone());
        // runs granted an MCP server it serves get it through the node (MB-256)
        let served = x.clone();
        waker.set_served(std::sync::Arc::new(move || served.mcp_served()));
        x
    });
    // restarted when each is next idle (`pointman agents restart`, `pointman upgrade`, the workspace's MCP servers
    // changing)
    let restarts =
        restarts::Restarts::new(waker.clone(), sessions.clone(), Duration::from_millis(a.wake_poll_ms.max(50)));
    // the workspace's MCP servers, from core (mcp_records.rs): OAuth ones run here, sessions restarted on a change
    let mcp_servers = mcp_records::McpServers::new(mcp_records::Options {
        stream: stream.clone(),
        machine: machine_name.clone(),
        waker: waker.clone(),
        restarts: restarts.clone(),
        extensions: extensions.clone(),
        vault: vault.clone(),
    });
    // beside the Python node, which sends the heartbeat with these extensions' status in it (`node.extensions`
    // on the socket): two heartbeats on one token would each replace the other's
    // the reports, whose garbage collection the socket's `node.gc` runs too (`pointman gc`)
    let mut gc_reports = None;
    if a.reports {
        let reports = reports::Reports {
            stream: stream.clone(),
            machine: machine_name.clone(),
            claude_json: config::home().join(".claude.json"),
            registry: config::home().join(".claude/sessions"),
            skip: reports::Reports::default_skip(&extensions_dir),
            runs: waker.runs.clone(),
            extensions: extensions.clone().map(|x| {
                let status: reports::Status = std::sync::Arc::new(move || x.status());
                status
            }),
            allow_file: allow_file.clone(),
            wake_toml: cli::setup::wake_path(),
            agents_dir: config::agents_dir(),
            disk: config::home().join(if cfg!(target_os = "macos") {
                "Library/Caches/message-board"
            } else {
                ".cache/message-board"
            }),
            sizes: Default::default(),
            agents: Some({
                let w = waker.clone();
                let agents: reports::Agents = std::sync::Arc::new(move || w.agents_by_session());
                agents
            }),
        };
        gc_reports = Some(reports.start());
        // the machine's token use and working time, and which session made a board call (MB-350)
        let claude = config::home().join(".claude");
        usage::Usage { stream: stream.clone(), machine: machine_name.clone(), projects: claude.join("projects") }
            .start();
        lookups::Lookups {
            stream: stream.clone(),
            machine: machine_name.clone(),
            projects: claude.join("projects"),
            registry: claude.join("sessions"),
            claude_json: config::home().join(".claude.json"),
        }
        .start();
    }
    // fseventsd's memory every 10 minutes, and a Needs you record while it's bloated (health/fseventsd.rs)
    let fseventsd = (cfg!(target_os = "macos") && a.reports).then(|| {
        let w = health::fseventsd::Watch::new(machine_name.clone(), needs.clone());
        w.start();
        w
    });
    // the room left on home's disk every minute: a Needs you record under node.disk_warn_gb, failing under
    // node.disk_fail_gb, and what grew most (health/disk.rs, MB-746)
    let disk = a.reports.then(|| {
        let wake = cli::setup::wake_path();
        let agents: health::disk::AgentFolders = std::sync::Arc::new(move || {
            cli::setup::load_wake(&wake, &config::home())
                .map(|w| w.agents.into_iter().map(|a| a.dir).collect())
                .unwrap_or_default()
        });
        let w = health::disk::Watch::new(
            machine_name.clone(),
            config::home(),
            Some(nodetoml::path()),
            needs.clone(),
            agents,
        );
        w.start();
        w
    });
    // a Needs you record while a folder the node reads hasn't answered, as macOS holds ~/Documents while it asks
    // (guarded.rs, MB-612)
    let folders = a.reports.then(|| {
        let exe = std::env::current_exe().unwrap_or_default();
        let w = guarded::Watch::new(machine_name.clone(), exe, config::home(), needs.clone());
        w.start();
        w
    });
    // the iroh endpoint's home relay, kept connected and in the health check (irohpaths.rs, VOICE-22)
    let relay = std::sync::Arc::new(irohpaths::RelayWatch::default());
    let startup_upgrade_failures = std::sync::Arc::new(std::sync::Mutex::new(
        startup_upgrades.iter().filter_map(|(id, version, why)| {
            Some((id.clone(), (version.clone(), why.clone()?)))
        }).collect(),
    ));
    let health = a.reports.then(|| {
        let h = health::report::Health::new(health::report::Options {
            machine: machine_name.clone(),
            stream: stream.clone(),
            sessions: sessions.clone(),
            extensions: extensions.clone(),
            runs: waker.runs.clone(),
            missing_profiles: waker.missing_profiles.clone(),
            extensions_dir: extensions_dir.clone(),
            extension_state: extensions::default_state_dir().join("extensions"),
            startup_upgrade_failures: startup_upgrade_failures.clone(),
            state_dir: socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home),
            wake_toml: cli::setup::wake_path(),
            claude: claude_bin.clone(),
            tools: a.health_tools.clone().map(|p| config::expand(&p)),
            claude_json: config::home().join(".claude.json"),
            codex_config: std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| config::home().join(".codex"))
                .join("config.toml"),
            gemini_settings: config::home().join(".gemini/settings.json"),
            server: server.clone(),
            token: token.clone(),
            exe: std::env::current_exe().unwrap_or_default(),
            claude_logs: claude_logs::cache_root(&config::home()),
            other_accounts: Some({
                let w = waker.clone();
                let other: health::report::OtherAccounts = std::sync::Arc::new(move || w.sessions_on_other_accounts());
                other
            }),
            workspace_mcp: Some({
                let m = mcp_servers.clone();
                let parts: health::report::WorkspaceMcp = std::sync::Arc::new(move || m.health_parts());
                parts
            }),
            fseventsd,
            disk: disk.clone(),
            folders,
            awake: Some(awake.clone()),
            relay: Some(relay.clone()),
        });
        h.start();
        let kick = h.clone();
        relay.on_change(std::sync::Arc::new(move || kick.kick()));
        if let Some(d) = &disk {
            let kick = h.clone();
            d.on_change(std::sync::Arc::new(move || kick.kick()));
        }
        h
    });
    for (id, version, initial_failure) in startup_upgrades {
        let (server, token, dir) = (server.clone(), token.clone(), extensions_dir.clone());
        let (health, failures) = (health.clone(), startup_upgrade_failures.clone());
        let (mut stop, mut online) = (recovery_stop.clone(), stream.watch_up());
        tokio::spawn(async move {
            tokio::select! {
                up = online.wait_for(|up| *up) => {
                    if up.is_err() {
                        return;
                    }
                }
                _ = stop.changed() => return,
            }
            let mut backoff = stream::Backoff::new(Duration::from_secs(5), Duration::from_secs(300));
            let mut delay = if initial_failure.is_some() { backoff.next_delay() } else { Duration::ZERO };
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = stop.changed() => return,
                }
                let (server, token, dir, id_for_retry, version_for_retry) =
                    (server.clone(), token.clone(), dir.clone(), id.clone(), version.clone());
                let result = tokio::task::spawn_blocking(move || {
                    cli::extensions::retry_refused_extension(
                        &server, &token, &dir, &extensions::default_state_dir(), &id_for_retry, &version_for_retry,
                    )
                })
                .await;
                let retry = {
                    let mut failures = failures.lock().unwrap();
                    match result {
                        Ok(Ok(())) => {
                            failures.remove(&id);
                            false
                        }
                        Ok(Err(e)) => {
                            warn!("{id}: upgrading its refused manifest failed: {e:#}");
                            failures.insert(id.clone(), (version.clone(), e.to_string()));
                            cli::extensions::retryable_upgrade(&e)
                        }
                        Err(e) => {
                            warn!("{id}: upgrading its refused manifest stopped: {e}");
                            false
                        }
                    }
                };
                if let Some(health) = &health {
                    health.kick();
                }
                if !retry {
                    break;
                }
                delay = backoff.next_delay();
            }
        });
    }
    let nonces = std::sync::Arc::new(signed::Nonces::default());
    let joined = joined::Joined::new(stream.clone());
    joined.set_offline_keep(trust_offline);
    let terminals = terminals::Terminals::new(
        terminals::Options {
            allow_file: allow_file.clone(),
            machine: machine_name.clone(),
            state_dir: socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home),
            shell: a.shell.map(|p| config::expand(&p)),
            idle: Duration::from_secs(a.terminal_idle_secs.max(1)),
            max_life: terminals::MAX_LIFE,
            nonces: nonces.clone(),
            joined: joined.clone(),
            direct_port,
            direct_listen,
            iroh: iroh_mode,
            iroh_key: irohpaths::key_file(),
            relay: relay.clone(),
            keeper: std::env::current_exe()?,
            node_exe: termkeep::node_exe(),
        },
        stream.clone(),
        sessions.clone(),
        vault.clone(),
    );
    terminals.set_needs(needs.clone());
    // moves' conversations, offered on the iroh endpoint to the node each goes to (moveoffer.rs)
    let offers =
        moveoffer::Offers::new(moveoffer::dir(&socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home)));
    terminals.add_also(offers.also());
    // deliveries' files, offered on it to the node each goes to (fileoffer.rs)
    let file_offers = fileoffer::Offers::new(fileoffer::Offers::file_in(
        &socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home),
    ));
    terminals.add_also(file_offers.also());
    // agents' words in calls across machines, direct between the two nodes on it (callrelay.rs, VOICE-28)
    call_relay.set_direct(callrelay::iroh::IrohDirect::new(terminals.clone()));
    terminals.add_also(callrelay::iroh::also(std::sync::Arc::downgrade(&call_relay)));
    // and fetches here the node offering a file dials back, when it's the one behind a firewall (PFE-48)
    let file_backs = deliveries::Backs::new();
    terminals.add_also(file_backs.also());
    {
        let t = terminals.clone();
        file_offers.dial_from(std::sync::Arc::new(move || {
            let t = t.clone();
            Box::pin(async move { t.iroh_endpoint().await })
        }));
    }
    terminals.start();
    // video panes' frames go on terminals' direct paths (docs/dev/video.md)
    if let Some(x) = &extensions {
        x.set_terminals(terminals.clone(), Duration::from_secs(a.video_no_viewer_secs.max(1)));
    }
    let terminals_stop = terminals.clone();
    // working mode's work (awake/): agent runs, extension jobs and calls, as node health counts them, and when each
    // open terminal last had input or output
    {
        let (runs, x, t) = (waker.runs.clone(), extensions.clone(), terminals.clone());
        awake.set_busy(std::sync::Arc::new(move || {
            let now = awake::decide::Now::here().unix;
            awake::decide::Busy {
                runs: runs.running().as_array().map_or(0, Vec::len),
                jobs: x.as_ref().map_or(0, |x| x.jobs_going(None)),
                calls: x.as_ref().map_or(0, |x| x.calls_going()),
                terminals: t.io_ages().iter().map(|age| now - age.as_secs() as i64).collect(),
                ended: None,
            }
        }));
    }
    // the local API (MB-730): what an app on this machine asks of this node, with no core in the path
    {
        let (s_sessions, s_extensions, s_stream) = (sessions.clone(), extensions.clone(), stream.clone());
        let s_awake = awake.clone();
        let state: local::StateFn = std::sync::Arc::new(move || {
            let (sessions, extensions, stream) = (s_sessions.clone(), s_extensions.clone(), s_stream.clone());
            let awake = s_awake.clone();
            Box::pin(async move {
                let list = sessions.list_sessions().await.map(|l| l.sessions).unwrap_or_default();
                let sessions: Vec<serde_json::Value> = list
                    .iter()
                    .map(|s| serde_json::json!({"agent": s.agent.name, "pane": s.pane, "state": s.state, "since": s.since}))
                    .collect();
                let extensions = extensions.as_ref().map(|x| x.status()).unwrap_or_else(|| serde_json::json!([]));
                // what keeping this machine awake comes to now (KeepAwakeStatus, as proto JSON)
                let awake = serde_json::to_value(awake.status()).unwrap_or_default();
                serde_json::json!({"sessions": sessions, "extensions": extensions, "queue": stream.backlog(), "awake": awake})
            })
        });
        let identity: local::IdentityFn = std::sync::Arc::new(move || {
            // a machine key re-approved is a new file: its size and time
            match std::fs::metadata(&key_stamp_file) {
                Ok(m) => format!("{}:{:?}", m.len(), m.modified().ok()),
                Err(_) => "none".to_string(),
            }
        });
        terminals.set_local(local::Local::new(
            machine_name.clone(),
            allow_file.clone(),
            joined.clone(),
            stream.clone(),
            state,
            identity,
        ));
    }
    // the person's app settings, kept in step with ~/.config/pointman/app.toml and each group's and device's
    // app.<on>.toml (MB-366; thread 7945)
    appconfig::follow(
        stream.clone(),
        appconfig::folder(),
        socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home),
        config_stop,
    );
    // the person's own themes, kept in step with ~/.config/pointman/themes/ (MB-382)
    themes::follow(
        stream.clone(),
        themes::folder(),
        themes::synced_dir(&socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home)),
        themes_stop,
    );
    let questions = questions::Questions::new(
        stream.clone(),
        sessions.clone(),
        allow_file.clone(),
        machine_name.clone(),
        nonces.clone(),
        joined.clone(),
        Duration::from_millis(700),
    );
    questions.set_status(status.clone());
    tokio::spawn(questions.clone().watch());
    let permissions = permissions::Permissions::new(permissions::Options {
        allow_file: allow_file.clone(),
        machine: machine_name.clone(),
        settings: permissions::settings_file(),
        state_dir: socket_path.parent().map(PathBuf::from).unwrap_or_else(config::home),
        nonces: nonces.clone(),
        joined: joined.clone(),
    });
    // sessions moved in from elsewhere (`pointman agents move`, MB-418), through the waker: from this machine's
    // socket, or as an `agents.move` job a person asked for from another
    let moves = moves::Moves::new(moves::MovesOptions {
        waker: waker.clone(),
        sessions: sessions.clone(),
        stream: stream.clone(),
        offers,
        terminals: terminals.clone(),
        vault: vault.clone(),
        agents_dir: agents_dir_for_moves,
        machine: machine_name.clone(),
        claude_dir: moves::claude_dir(),
    });
    // files sent node to node, and the relay when they can't be (docs/dev/deliveries.md)
    let deliveries = deliveries::Deliveries::new(deliveries::Options {
        stream: stream.clone(),
        terminals: terminals.clone(),
        offers: file_offers,
        backs: file_backs,
        files: files::Files::new(stream.clone(), Some(token.clone()), server.clone()),
        server: server.clone(),
        config: deliveries_config,
        // a job by an agent may send from its own folders here too, as the waker has them (MB-873)
        own: Some({
            let (w, wake_toml, claude_tmp) = (waker.clone(), cli::setup::wake_path(), footprint::claude_tmp());
            let own: deliveries::OwnFolders =
                std::sync::Arc::new(move |h: &str| w.own_folders(h, &wake_toml, &claude_tmp));
            own
        }),
    });
    // a secret shown on a person's device, signed there (reveal.rs)
    let reveals = reveal::Reveals::new(reveal::Options {
        allow_file: allow_file.clone(),
        machine: machine_name.clone(),
        vault: vault.clone(),
        nonces: nonces.clone(),
        joined: joined.clone(),
    });
    // a workflow's `run` step: a script as its robot, with only its granted secrets (workflow_run.rs, FLOW-37)
    let run_steps = workflow_run::RunSteps::new(workflow_run::Options {
        machine: machine_name.clone(),
        vault: vault.clone(),
        stream: stream.clone(),
        state_root: workflow_run::state_root(),
        timeout: None,
        uv: None,
    });
    let steps_stop = run_steps.clone();
    let ctx = jobs::Ctx {
        name: cfg.name.into(),
        stream: stream.clone(),
        vault: vault.clone(),
        waker: Some(waker.clone()),
        terminals: Some(terminals),
        questions: Some(questions),
        extensions: extensions.clone(),
        permissions: Some(permissions),
        spawns: Some(spawns),
        health,
        register: Some(register::Register::new(machine_name.clone(), stream.clone())),
        moves: Some(moves.clone()),
        mcp_servers: Some(mcp_servers.clone()),
        deliveries: Some(deliveries),
        reveals: Some(reveals),
        run_steps: Some(run_steps),
        settings: Some(nodesettings::Settings::new(nodetoml::path(), awake.clone())),
    };
    tokio::spawn(jobs::run(ctx, cmd_rx));
    if takes_secrets {
        vault.announce(stream.clone());
    }
    {
        // what ran here before and isn't running now (a reboot, a crash) is resumed, by this node alone (MB-461);
        // then the workspace's MCP servers, so those of them whose servers changed while it was down are found
        // to restart
        let waker = waker.clone();
        let mcp = base_kinds.iter().any(|k| k == "agent.wake").then_some(mcp_servers);
        tokio::spawn(async move {
            otlp::ready(Duration::from_secs(10)).await; // so they start with Claude Code's telemetry
            waker.resume_at_start().await;
            if let Some(m) = mcp {
                m.start();
            }
        });
    }
    let ctx = std::sync::Arc::new(socket::Ctx {
        stream,
        vault,
        sessions,
        machine: machine_name,
        extensions: extensions.clone(),
        added_kinds,
        moves: Some(moves),
        restarts: Some(restarts),
        status,
        reports: gc_reports,
        sight: Some(sight),
        note_channel: Some({
            let waker = waker.clone();
            std::sync::Arc::new(move |handle: &str, channel: u64| waker.note_channel(handle, Some(channel)))
        }),
    });
    tokio::spawn(socket::serve(listener, socket_path.clone(), ctx));

    stopped(stop).await;
    info!("stopping");
    // no run step's script outlives the node (FLOW-37): core fails the step once it's back, never running it again
    let ended = steps_stop.stop();
    if ended > 0 {
        info!("stopping: {ended} run step(s) killed");
    }
    if let Some(x) = &extensions {
        // core hears its calls end while the stream's still up (VOICE-16)
        x.end_calls(Duration::from_secs(2)).await;
    }
    // the Claude Code telemetry the relay gathered goes to core while the stream's up (otlp.rs)
    otlp::drain(Duration::from_secs(3)).await;
    terminals_stop.stop().await;
    let _ = tokio::time::timeout(Duration::from_secs(2), terminals_stop.close_iroh()).await;
    if let Some(x) = &extensions {
        x.stop();
    }
    shutdown_tx.send_replace(true);
    let _ = tokio::time::timeout(Duration::from_secs(2), connection).await;
    if let Err(e) = std::fs::remove_file(&socket_path) {
        warn!("removing {}: {e}", socket_path.display());
    }
    Ok(())
}

/// `pointman update --kinds`: tells the running node, through its socket, what it takes now.
async fn update(socket: PathBuf, kinds: Vec<String>) -> Result<()> {
    use anyhow::Context;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let s = ipc::UnixStream::connect(&socket)
        .await
        .with_context(|| format!("no node on {} (is `pointman run` running?)", socket.display()))?;
    let (r, mut w) = s.into_split();
    let change = types::pointman::node::v1::SocketOfferChange {
        kinds: Some(types::pointman::node::v1::SocketKindList {
            kinds: stream::clean_kinds(kinds),
            ..Default::default()
        })
        .into(),
        ..Default::default()
    };
    let line = socketwire::update_request(&serde_json::json!(1), &change).to_json() + "\n";
    w.write_all(line.as_bytes()).await?;
    let answer = BufReader::new(r).lines().next_line().await?.context("the node said nothing")?;
    let said: types::pointman::node::v1::SocketCallAnswer =
        socketwire::read(&answer).map_err(|e| anyhow::anyhow!("the node's answer: {e}"))?;
    let body: serde_json::Value = said.body.as_deref().and_then(|b| serde_json::from_str(b).ok()).unwrap_or_default();
    let when = if body["sent"] == true { "core has been told" } else { "core hears when the stream is back" };
    println!("the node takes {} now; {when}", body["kinds"]);
    Ok(())
}

#[cfg(unix)]
type StopSignals = (std::io::Result<tokio::signal::unix::Signal>, std::io::Result<tokio::signal::unix::Signal>);

/// Windows: Ctrl-C, or the console closing (Ctrl-Break), taken from now on.
#[cfg(windows)]
type StopSignals =
    (std::io::Result<tokio::signal::windows::CtrlC>, std::io::Result<tokio::signal::windows::CtrlBreak>);

/// SIGINT and SIGTERM, taken from now on (their default action no longer stops the process).
#[cfg(unix)]
fn stop_signals() -> StopSignals {
    use tokio::signal::unix::{signal, SignalKind};
    (signal(SignalKind::interrupt()), signal(SignalKind::terminate()))
}

#[cfg(windows)]
fn stop_signals() -> StopSignals {
    (tokio::signal::windows::ctrl_c(), tokio::signal::windows::ctrl_break())
}

/// SIGINT or SIGTERM.
async fn stopped(signals: StopSignals) {
    match signals {
        (Ok(mut i), Ok(mut t)) => {
            tokio::select! {
                _ = i.recv() => {}
                _ = t.recv() => {}
            }
        }
        _ => std::future::pending().await,
    }
}
