//! One spec per coding harness agents run on (AGC-16, thread 16150): everything the node does differently for Claude
//! Code, Codex CLI or Gemini CLI, it asks that harness's [`HarnessSpec`], never `harness == "claude"`. A harness built into
//! the node is its spec and a line in [`BUILT_IN`]; any other ships as an extension whose `[harness]` says it (AGC-17,
//! harnessmanifest.rs), and is the same trait read from that.
//!
//! - **A trait, not a table:** a harness's command line, the config it reads and its stream are code (Codex's
//!   config.toml, Claude Code's `--settings`, Codex's turn-at-a-time keeper), so a table would hold functions anyway.
//!   A harness described by data (AGC-17's manifest) is one more implementation of it, and nothing that asks can tell.
//! - **What it owns:** where the node gets it and its program's names ([`HarnessSpec::harness`]), its sign-in check, its
//!   command line and environment for a run and a resident session, what its stream says as common [`Event`]s, how
//!   its session resumes, how MCP servers reach it ([`McpVia`]), its permission mode (in its command line), its limits,
//!   and what it can do: resident sessions with the board's channel, Claude Code's hooks, telemetry, carrying on.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::harnesses::{Harness, Search};
use crate::wakes::Wake;

/// The harness an agent runs on when no harness is specified.
pub const DEFAULT: &str = "claude";

/// The harnesses built into the node, by their specs.
pub static BUILT_IN: [&dyn HarnessSpec; 3] = [&crate::claude::Claude, &crate::codex::Codex, &crate::gemini::Gemini];

/// Every harness the node knows: the built-in ones, then each installed here as an extension with a `[harness]`.
pub fn all() -> Vec<&'static dyn HarnessSpec> {
    BUILT_IN.iter().copied().chain(crate::harnessmanifest::installed()).collect()
}

pub fn named(name: &str) -> Option<&'static dyn HarnessSpec> {
    BUILT_IN
        .iter()
        .copied()
        .find(|s| s.harness().name == name)
        .or_else(|| crate::harnessmanifest::installed().into_iter().find(|s| s.harness().name == name))
}

/// Resolve an installed harness extension or a built-in spec. Unknown ids name the command that adds them.
pub fn resolve(name: &str) -> Result<&'static dyn HarnessSpec, String> {
    named(name).ok_or_else(|| format!("no harness called {name} here: `pm add {name}`"))
}

/// A spawn or wake needs a spec whose protocol this node can run.
pub fn runnable(name: &str) -> Result<&'static dyn HarnessSpec, String> {
    let spec = resolve(name)?;
    if !spec.runs() {
        return Err(format!(
            "{} agents don't run on nodes yet: they run {}",
            spec.harness().label,
            crate::harnesses::runs().join(", ")
        ));
    }
    Ok(spec)
}

/// How a harness's runs talk, which is code in the node: the rest of a harness can be data (harnessmanifest.rs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    /// Claude Code's stream-json, in on its input and out on its output
    ClaudeStream,
    /// Codex's `exec --json`, a prompt a turn, the next posts resuming its thread
    CodexExec,
    /// plain text out: what it says is its answer, its exit code whether it failed
    Text,
    /// Grok Build headless NDJSON, with its prompt in argv.
    GrokStream,
    /// ZCode headless NDJSON, with its prompt in argv.
    ZcodeStream,
    /// OpenCode `run --format json`, with its prompt in argv.
    OpencodeStream,
    /// Mistral Vibe's headless `--output streaming`, with its prompt in argv and its end in `export.json`.
    VibeStream,
    /// Antigravity CLI's `-p … --output-format stream-json`, with its prompt in argv.
    AgyStream,
    /// the Agent Client Protocol: run once the node's ACP host is there (AGC-35)
    Acp,
}

impl Protocol {
    /// Pointman stores UUIDs; OpenCode v2's Session.ID schema requires a `ses` prefix.
    pub fn native_session(self, id: &str) -> String {
        if self == Self::OpencodeStream {
            format!("ses_{id}")
        } else {
            id.to_string()
        }
    }

    /// Only our reversible UUID spelling is translated; other native ids stay visible as given.
    pub fn core_session(self, id: &str) -> String {
        if self == Self::OpencodeStream {
            if let Some(uuid) = id.strip_prefix("ses_").filter(|s| {
                s.len() == 36
                    && s.bytes().enumerate().all(|(i, c)| {
                        if matches!(i, 8 | 13 | 18 | 23) {
                            c == b'-'
                        } else {
                            c.is_ascii_hexdigit()
                        }
                    })
            }) {
                return uuid.to_string();
            }
        }
        id.to_string()
    }
}

#[cfg(test)]
mod protocol_tests {
    use super::Protocol;
    #[test]
    fn opencode_native_session_is_stable_and_reversible_without_changing_other_harnesses() {
        let id = "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c";
        let native = Protocol::OpencodeStream.native_session(id);
        assert_eq!(native, format!("ses_{id}"));
        assert_eq!(Protocol::OpencodeStream.core_session(&native), id);
        assert_eq!(Protocol::OpencodeStream.core_session("ses_unrelated"), "ses_unrelated");
        assert_eq!(Protocol::GrokStream.native_session(id), id);
        assert_eq!(Protocol::ZcodeStream.core_session(&native), native);
    }
}

/// How MCP servers reach a harness's sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpVia {
    /// The node's MCP config for the agent (`mcp/<handle>.json`, owner-only, wakes.rs), named on its command line.
    File,
    /// Its own config in the agent's own home ([`HarnessSpec::agent_home`]), which its spec writes.
    Home,
    /// None: the node doesn't run it.
    None,
}

/// How a person signs a harness in, and how health asks whether it is.
pub struct SignIn {
    /// What to run on its machine: `codex login`.
    pub how: &'static str,
    pub check: Check,
    /// What `pointman <harness> add` runs after its program, in a terminal on the machine, to sign it in (AGC-65):
    /// `["login"]`; None: it can't be signed in from one.
    pub args: Option<&'static [&'static str]>,
    /// What `/<harness> add` runs after its program on the machine instead, when it signs in by a device code: what it
    /// prints (a link and a one-time code) goes in the channel while it waits (AGC-104). None: a terminal there.
    pub device: Option<&'static [&'static str]>,
    /// What to do in it to sign in again, when it's signed in already: `type /logout, then /login`.
    pub again: Option<&'static str>,
}

impl SignIn {
    /// Whether it's signed in on this machine (`bin` its program, `home` the machine's), as `check` asks: None when it
    /// can't say. For `pointman add` (AGC-65); health asks the same with a time limit (health/harnesses.rs).
    pub fn signed_in(&self, bin: &Path, home: &Path) -> Option<bool> {
        let ask = |args: &[&str]| {
            let quiet = std::process::Stdio::null;
            std::process::Command::new(bin).args(args).stdin(quiet()).stderr(quiet()).output().ok()
        };
        match self.check {
            Check::None => None,
            Check::Files(files) => Some(files.iter().all(|f| home.join(f).exists())),
            Check::Exit(args) => ask(args).map(|o| o.status.success()),
            Check::ClaudeAuth => ask(&["auth", "status", "--json"])
                .and_then(|o| crate::health::accounts::Login::parse(&String::from_utf8_lossy(&o.stdout)))
                .map(|l| l.logged_in),
        }
    }
}

pub enum Check {
    /// It can't say.
    None,
    /// Signed in when `<program> <these>` exits 0.
    Exit(&'static [&'static str]),
    /// Claude Code's `auth status --json`, which says the account too (health/accounts.rs).
    ClaudeAuth,
    /// Signed in when each of these files is in the machine's home (agy's sign-in, which it has no command to ask).
    Files(&'static [&'static str]),
}

/// What the node made ready for one of an agent's sessions, for its harness to start it with.
pub struct Session<'a> {
    pub wake: &'a Wake,
    /// Its program (harnesses.rs).
    pub bin: &'a Path,
    /// The node's own state folder.
    pub state_dir: &'a Path,
    /// Its MCP servers, as the node made them (wakes.rs): the config's `mcpServers`.
    pub servers: &'a Value,
    /// The node's MCP config file for it ([`McpVia::File`]).
    pub mcp_file: Option<&'a Path>,
    /// The node's `--settings` for it, and whether it's kept to its MCP config alone ([`HarnessSpec::hooks`]).
    pub settings: Option<(&'a Value, bool)>,
    /// The prompt as core sent it, before the node added its guidance (persona, notes, behaviours) after it, and that
    /// guidance: the wake's prompt is both, for a harness that takes its instructions with the prompt.
    pub asked: &'a str,
    pub guidance: &'a str,
}

/// A session's command line, the environment it starts with besides the node's, and its prompt when it isn't the
/// wake's (its instructions went elsewhere).
pub struct CommandLine {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub prompt: Option<String>,
}

/// What a harness's stream says, whichever harness it is.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Its session began, with the id it gave it (Claude Code's session, Codex's thread).
    Started { session: Option<String> },
    /// It said something: Claude Code's each message (its tool calls in it come as [`Event::ToolUse`] after it).
    Message { text: String },
    /// A step: a tool it uses, in a few words when it has them ("working on X").
    ToolUse { activity: Option<String> },
    /// It asks to use a tool.
    #[allow(dead_code)] // no harness asks in a run yet: Claude Code's come by its hooks, and Codex is told never to
    PermissionRequest { tool: String },
    /// Its account's limits as it reported them (Claude Code's `rate_limit_event`).
    Limit { info: Value },
    /// How many background tasks it has going now.
    Background { tasks: usize },
    /// A background task of its ended (Claude Code's `task_notification`): an idle session takes that as a turn of
    /// its own, so its turn isn't over until that turn's result (MB-1137).
    TaskEnded,
    /// A tool's result in the session's own turn (not a subagent's): a task's end during that turn reaches it there.
    ToolResult,
    /// The context its last model call read: its input, cache reads and cache writes (MB-684). A run's last is
    /// what its session has grown to, and core starts a fresh session after one that ended too long.
    Context { tokens: u64 },
    /// One of its turns ended (Codex's): why it failed, if it did.
    Turn { failed: Option<String> },
    /// Its run's end.
    Result(Outcome),
}

/// What a live session says as it goes (a voice call's, docs/dev/call.md "Live sessions"; VOICE-6), for the
/// extension that joined it.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveEvent {
    /// Its words as they stream, never its thinking.
    Text(String),
    /// A tool call began, then is whole and about to run (what it does, in [`crate::runs::called_text`]'s words), or
    /// its result came back: each by the call's id.
    ToolStart {
        id: String,
        name: String,
    },
    ToolRuns {
        id: String,
        name: String,
        text: String,
    },
    ToolEnd {
        id: String,
    },
    /// A turn ended, with what it said in it, and whether it ended in an error. One a node's interrupt stopped ends
    /// in one in Claude Code's words (`error_during_execution`), saying nothing.
    Turn {
        text: String,
        error: bool,
    },
}

/// A run's end, as its stream says it.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub error: bool,
    /// What it said last (or why it failed).
    pub text: String,
    /// Its session's running cost.
    pub cost: Option<f64>,
    pub session: Option<String>,
}

impl Outcome {
    /// From a `result` line (Claude Code's, and Codex's keeper's in the same shape).
    pub fn of(v: &Value) -> Outcome {
        Outcome {
            error: v["is_error"] == true,
            text: v["result"].as_str().unwrap_or_default().to_string(),
            cost: v["total_cost_usd"].as_f64(),
            session: v["session_id"].as_str().map(str::to_string),
        }
    }
}

/// One coding harness: what the node does with it that isn't what it does with every other.
pub trait HarnessSpec: Sync {
    /// Its name (the agent type, and its program's), npm's package for it, what it's called and where the node
    /// gets it (harnesses.rs).
    fn harness(&self) -> &'static Harness;

    /// A harness-owned key, opened at each run start. Values never belong in saved launch metadata.
    fn harness_key(&self) -> Option<&crate::harnessmanifest::Key> {
        None
    }
    fn apply_harness_key(
        &self,
        _state: &Path,
        _handle: &str,
        _value: Option<&str>,
    ) -> Result<Vec<(String, String)>, String> {
        Ok(Vec::new())
    }

    /// The program the node was given for it (`--claude-bin`), looked for before any other.
    fn given(&self, _search: &Search) -> Option<PathBuf> {
        None
    }

    /// Where else its program may be: after PATH and the usual folders, before the node's own copy.
    fn also_at(&self, _search: &Search) -> Vec<PathBuf> {
        Vec::new()
    }

    /// How a person signs it in, and how health asks whether it is.
    fn sign_in(&self) -> SignIn;

    /// The machine's sign-in files it shares with its other machines through the vault (AGC-93), by their path in the
    /// home, and the JSON field whose change is a new sign-in: none for one that keeps its sign-in elsewhere.
    fn shared_sign_in(&self) -> Option<(&[String], Option<&str>)> {
        None
    }

    /// What a run never takes from the node's own environment: its vendor's API keys (runs are on the harness's own
    /// login), and what the node gives each agent's runs itself.
    fn not_inherited(&self) -> &'static [&'static str] {
        &[]
    }

    /// The vendor keys its manifest names (`api_keys`): beside its key's own env, the only names a key record with
    /// several values may set for a run (AGC-88), never what the node strips to keep a run apart.
    fn api_keys(&self) -> &[String] {
        &[]
    }

    /// Whether the node runs its agents (spawns and wakes them); else it's only installed.
    fn runs(&self) -> bool {
        true
    }

    /// Whether its agents can live in a terminal session the node keeps (resident), the board's channel bringing
    /// their posts in. Else each wake is one run that ends with its turn.
    fn resident(&self) -> bool {
        false
    }

    /// Whether it takes the node's `--settings`: Claude Code's hooks, which say how its session is (status.rs), and
    /// the rules that keep it to its MCP servers.
    fn hooks(&self) -> bool {
        false
    }

    /// Whether it sends telemetry to the node's OTLP relay (otlp.rs).
    fn telemetry(&self) -> bool {
        false
    }

    /// Whether a run that failed partway (stuck at start, the machine restarted under it, a resume of a session that
    /// was never saved, its account's limit) starts again in the same session (runs.rs). Its start is kept for that.
    fn carries_on(&self) -> bool {
        false
    }

    /// Whether its runs' logs are Claude Code's stream-json, which traces.rs maps to a run's events for core (MB-669).
    /// Codex's and Gemini's are their own formats: not traced.
    fn traced(&self) -> bool {
        false
    }

    /// Whether its agents can join a voice call (docs/dev/call.md): their live session takes words mid-turn, streams
    /// its text and stops when asked (AGC-69). Claude Code's stream mode does all three; Codex's exec is a process a
    /// turn. The voice extension's live sessions (VOICE-6) ask it.
    fn live(&self) -> bool {
        false
    }

    /// How MCP servers reach it.
    fn mcp(&self) -> McpVia;

    /// How its runs talk. The catalogue's entries for the built-in harnesses are checked against it
    /// (harnessmanifest.rs's tests); the ACP host (AGC-35) is what takes `acp`.
    #[cfg_attr(not(test), allow(dead_code))]
    fn protocol(&self) -> Protocol;

    /// Whether its words say its account hit its usage limit, beside the node's own words for that (limits.rs).
    fn said_limit(&self, _words: &str) -> bool {
        false
    }

    /// The extensions folder its manifest is in, for a harness that isn't built in: its keeper reads it there.
    fn manifest_dir(&self) -> Option<&Path> {
        None
    }

    /// Its command line and environment for a session: as a resident session starts ([`HarnessSpec::run_argv`] makes
    /// a run's from it). Its permission mode is in it, from the wake's.
    fn command(&self, s: &Session<'_>) -> Result<CommandLine, String>;

    /// A headless run's command line, from [`HarnessSpec::command`]'s.
    fn run_argv(&self, argv: Vec<String>) -> Vec<String> {
        argv
    }

    /// Its run's own files, made before its keeper starts.
    fn ready(&self, _logs: &Path, _run: i64) -> Result<(), String> {
        Ok(())
    }

    /// Posts for its run while it works, when they don't go into its input as stream-json lines: queued for its
    /// next turn, and what that said. None: into its input.
    fn queue(&self, _logs: &Path, _run: i64, _text: &str) -> Option<Result<(), String>> {
        None
    }

    /// The keeper's side of one of its runs (`pointman-node run-keep`, runs.rs): its exit code.
    fn keep(&self, logs: &Path, run: i64, argv: &[String]) -> i32;

    /// What one line of its run's output says.
    fn events(&self, line: &str) -> Vec<Event>;

    /// A run's command line that also says its posts piece by piece as it writes them, as Claude Code's stream-json
    /// does ([`crate::drafts::Pieces`] reads them). None: it only says them whole.
    fn live_posts_argv(&self, _run: &[String]) -> Option<Vec<String>> {
        None
    }

    /// A live session's command line, from its run's ([`HarnessSpec::run_argv`]): its words as they stream, the system
    /// prompt's addition in `system_file` (taken afresh on a resumed session) and its `effort`. None: it can't join a
    /// call ([`HarnessSpec::live`]).
    fn live_argv(&self, _run: Vec<String>, _system_file: Option<&Path>, _effort: Option<&str>) -> Option<Vec<String>> {
        None
    }

    /// What one line of a live session's output says as it goes.
    fn live_events(&self, _line: &str) -> Vec<LiveEvent> {
        Vec::new()
    }

    /// The line into a live session's input that stops its turn now (a barge-in), the session going on.
    fn interrupt_line(&self) -> Option<String> {
        None
    }

    /// Its account's limits as its run last reported them, from the run's output.
    fn last_limits(&self, _log: &Path) -> Option<Value> {
        None
    }

    /// The session a command line of its names: its id, and whether it's new.
    fn session_of(&self, _argv: &[String]) -> Option<(String, bool)> {
        None
    }

    /// Whether the cost its result says is its run's own (Mistral Vibe's export), not its session's running total
    /// (Claude Code's `total_cost_usd`).
    fn cost_per_run(&self) -> bool {
        false
    }

    /// The same command line resuming its session; None when it names none to resume.
    fn resumed(&self, _argv: &[String]) -> Option<Vec<String>> {
        None
    }

    /// The same command line starting a new session under the same id, where it resumed one.
    fn fresh(&self, _argv: &[String]) -> Option<Vec<String>> {
        None
    }

    /// Whether what it said is that the session it was to resume was never saved.
    fn never_saved(&self, _said: &str) -> bool {
        false
    }

    /// Another process here that has the conversation open: its pid.
    fn open_elsewhere(&self, _session_id: &str) -> Option<i64> {
        None
    }

    /// The agent's own home for it (Codex's), where it keeps the agent's sessions: kept through a despawn and
    /// renamed with the agent; its [`HarnessSpec::home_secrets`] go then.
    fn agent_home(&self, _state: &Path, _handle: &str) -> Option<PathBuf> {
        None
    }

    /// The files in an agent's home that hold its board token.
    fn home_secrets(&self) -> &'static [&'static str] {
        &[]
    }
}
