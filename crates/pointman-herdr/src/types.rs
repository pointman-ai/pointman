//! herdr's API types (protocol 22), written by hand from `herdr api schema --json` for the
//! fields the node uses. Every record keeps fields it doesn't name in `extra`, so a newer herdr
//! that adds fields doesn't break us; enums have an `Unrecognized` catch-all for the same reason.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Unknown fields, kept as they came.
pub type Extra = Map<String, Value>;

// ---------------------------------------------------------------------------------------------
// Enums

/// An agent's lifecycle state. `idle` and `done` both mean ready for input (`done` is idle and
/// not yet seen); `blocked` is an approval or question on screen; `unknown` means a pane with no
/// agent, or one herdr can't classify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Idle,
    Working,
    Blocked,
    Done,
    Unknown,
    /// A state this client doesn't know (a newer herdr).
    #[serde(other)]
    Unrecognized,
}

impl AgentStatus {
    /// Ready for a prompt.
    pub fn is_ready(self) -> bool {
        matches!(self, AgentStatus::Idle | AgentStatus::Done)
    }
}

/// What `pane.read` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadSource {
    /// The rendered viewport.
    Visible,
    /// Recent output, soft wraps kept.
    Recent,
    /// Recent output with soft wraps joined: the one for logs and transcripts.
    #[default]
    RecentUnwrapped,
    /// The bottom-buffer snapshot agent detection reads.
    Detection,
    #[serde(other)]
    Unrecognized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadFormat {
    #[default]
    Text,
    Ansi,
    #[serde(other)]
    Unrecognized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitDirection {
    #[default]
    Right,
    Down,
}

/// How a pane's output is matched: `{"type": "substring" | "regex", "value": "..."}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum OutputMatch {
    /// A literal substring.
    Substring(String),
    /// A Rust regular expression.
    Regex(String),
}

/// Whether an agent session reference is an id or a transcript path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionRefKind {
    Id,
    Path,
    #[serde(other)]
    Unrecognized,
}

// ---------------------------------------------------------------------------------------------
// Records

/// `ping`'s answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pong {
    pub version: String,
    pub protocol: u32,
    #[serde(default)]
    pub capabilities: Option<ServerCapabilities>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerCapabilities {
    #[serde(default)]
    pub live_handoff: bool,
    /// False for a server started in the foreground (`herdr server`); true once it runs as a
    /// detached daemon (as a handed-off server does).
    #[serde(default)]
    pub detached_server_daemon: bool,
    #[serde(default)]
    pub endpoint_protocol_generation: Option<u32>,
    #[serde(default)]
    pub health_check: bool,
    #[serde(default)]
    pub surface_interest: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `session.snapshot`: everything at once, to bootstrap or recover a cache.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub version: String,
    pub protocol: u32,
    #[serde(default)]
    pub focused_workspace_id: Option<String>,
    #[serde(default)]
    pub focused_tab_id: Option<String>,
    #[serde(default)]
    pub focused_pane_id: Option<String>,
    pub workspaces: Vec<WorkspaceInfo>,
    pub tabs: Vec<TabInfo>,
    pub panes: Vec<PaneInfo>,
    /// Tab layouts (`PaneLayoutSnapshot`), not modelled here.
    #[serde(default)]
    pub layouts: Vec<Value>,
    pub agents: Vec<AgentInfo>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    /// `w1`, `w2`, ...: opaque and not reused.
    pub workspace_id: String,
    pub number: u64,
    pub label: String,
    pub focused: bool,
    pub pane_count: u64,
    pub tab_count: u64,
    pub active_tab_id: String,
    /// The roll-up of its panes' agents.
    pub agent_status: AgentStatus,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: BTreeMap<String, String>,
    /// Worktree provenance, not modelled here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabInfo {
    /// `w1:t1`.
    pub tab_id: String,
    pub workspace_id: String,
    pub number: u64,
    pub label: String,
    pub focused: bool,
    pub pane_count: u64,
    pub agent_status: AgentStatus,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A native agent session reference, stored when an official integration reports one
/// (`source: "herdr:claude"`, `kind: "id"`, `value: <session id>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSessionInfo {
    pub source: String,
    pub agent: String,
    pub kind: AgentSessionRefKind,
    pub value: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneScrollInfo {
    pub offset_from_bottom: u64,
    pub max_offset_from_bottom: u64,
    pub viewport_rows: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaneInfo {
    /// `w1:p1`: opaque, stable while the pane stays in its workspace, not reused. Survives a
    /// live handoff (the terminal id doesn't).
    pub pane_id: String,
    pub terminal_id: String,
    pub workspace_id: String,
    pub tab_id: String,
    pub focused: bool,
    pub agent_status: AgentStatus,
    pub revision: u64,
    /// The detected or reported agent label (`claude`, `codex`, ...).
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub agent_session: Option<AgentSessionInfo>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub foreground_cwd: Option<String>,
    /// The pane's own label (`pane.rename`).
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub display_agent: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub terminal_title: Option<String>,
    #[serde(default)]
    pub terminal_title_stripped: Option<String>,
    #[serde(default)]
    pub scroll: Option<PaneScrollInfo>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub state_labels: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub pane_id: String,
    pub terminal_id: String,
    pub workspace_id: String,
    pub tab_id: String,
    pub focused: bool,
    pub agent_status: AgentStatus,
    pub revision: u64,
    /// The live name (`agent.rename`), `[a-z][a-z0-9_-]{0,31}`, unique among live agents. It
    /// follows the pane's occupant and is cleared when that agent exits or is replaced.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub agent_session: Option<AgentSessionInfo>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub foreground_cwd: Option<String>,
    #[serde(default)]
    pub display_agent: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub terminal_title: Option<String>,
    #[serde(default)]
    pub terminal_title_stripped: Option<String>,
    #[serde(default)]
    pub interactive_ready: bool,
    #[serde(default)]
    pub launch_pending: bool,
    #[serde(default)]
    pub screen_detection_skipped: bool,
    #[serde(default)]
    pub state_change_seq: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub state_labels: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaneReadResult {
    pub pane_id: String,
    pub workspace_id: String,
    pub tab_id: String,
    pub source: ReadSource,
    pub format: ReadFormat,
    pub text: String,
    pub revision: u64,
    pub truncated: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `pane.wait_for_output`'s answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputMatched {
    pub pane_id: String,
    pub revision: u64,
    #[serde(default)]
    pub matched_line: Option<String>,
    pub read: PaneReadResult,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaneProcessInfo {
    pub pane_id: String,
    #[serde(default)]
    pub shell_pid: Option<u32>,
    #[serde(default)]
    pub foreground_process_group_id: Option<u32>,
    #[serde(default)]
    pub foreground_processes: Vec<ProcessInfo>,
    #[serde(default)]
    pub tty: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    #[serde(default)]
    pub argv0: Option<String>,
    #[serde(default)]
    pub argv: Option<Vec<String>>,
    #[serde(default)]
    pub cmdline: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `workspace.create`'s answer: the workspace, its first tab and that tab's shell pane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceCreated {
    pub workspace: WorkspaceInfo,
    pub tab: TabInfo,
    pub root_pane: PaneInfo,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `tab.create`'s answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabCreated {
    pub tab: TabInfo,
    pub root_pane: PaneInfo,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `agent.start`'s answer: the agent, and the command line herdr typed into the pane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentStarted {
    pub agent: AgentInfo,
    #[serde(default)]
    pub argv: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

// ---------------------------------------------------------------------------------------------
// Params

/// `workspace.create`. `focus` is sent as given (false by default) so the node never moves
/// someone's view.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct WorkspaceCreate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Absolute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Set for the root pane's process only.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    pub focus: bool,
}

/// `tab.create`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TabCreate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    pub focus: bool,
}

/// `pane.split`: a new shell pane next to `target_pane_id`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PaneSplit {
    /// The pane to split. Without it herdr splits the focused pane, which may be someone else's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_pane_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    pub direction: SplitDirection,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f32>,
    pub focus: bool,
}

/// `pane.read`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PaneRead {
    pub pane_id: String,
    pub source: ReadSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<ReadFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strip_ansi: Option<bool>,
}

impl PaneRead {
    pub fn new(pane_id: impl Into<String>, source: ReadSource) -> Self {
        PaneRead { pane_id: pane_id.into(), source, lines: None, format: None, strip_ansi: None }
    }

    pub fn lines(mut self, lines: u32) -> Self {
        self.lines = Some(lines);
        self
    }
}

/// `pane.wait_for_output`: matches what's already there too.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PaneWaitForOutput {
    pub pane_id: String,
    pub source: ReadSource,
    #[serde(rename = "match")]
    pub matcher: OutputMatch,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strip_ansi: Option<bool>,
    /// None waits for ever.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

impl PaneWaitForOutput {
    pub fn new(pane_id: impl Into<String>, matcher: OutputMatch, timeout_ms: Option<u64>) -> Self {
        PaneWaitForOutput {
            pane_id: pane_id.into(),
            source: ReadSource::RecentUnwrapped,
            matcher,
            lines: None,
            strip_ansi: None,
            timeout_ms,
        }
    }
}

/// `pane.report_agent_session`: what a `SessionStart` hook sends. On herdr 0.9.0 a report from
/// `herdr:claude` (an official integration's source) was stored and shown as `agent_session`; one
/// from `custom:...` got `ok` and nothing was stored.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ReportAgentSession {
    pub pane_id: String,
    pub source: String,
    pub agent: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_session_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_start_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
}

/// `agent.read`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentRead {
    /// A live agent name or the pane id hosting it.
    pub target: String,
    pub source: ReadSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<ReadFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strip_ansi: Option<bool>,
}

impl AgentRead {
    pub fn new(target: impl Into<String>, source: ReadSource) -> Self {
        AgentRead { target: target.into(), source, lines: None, format: None, strip_ansi: None }
    }

    pub fn lines(mut self, lines: u32) -> Self {
        self.lines = Some(lines);
        self
    }
}

/// `agent.start`: types the agent's command into an existing pane that sits at a shell prompt,
/// and answers once herdr sees the agent ready (or `agent_not_ready` if it's blocked at start).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentStart {
    /// The live name to give it, `[a-z][a-z0-9_-]{0,31}`.
    pub name: String,
    /// `claude`, `codex`, `gemini`, ... (`herdr agent start --help` lists them).
    pub kind: String,
    pub pane_id: String,
    /// The agent's own arguments.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// herdr's start-up deadline: over 3000 and at most 300000 (default 30000).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// `agent.prompt`: types `text` and Enter as one submission (bracketed paste when the agent
/// asks for it). Refused with `agent_blocked` when the agent shows a dialog, and with
/// `agent_not_ready` when the target isn't an agent herdr started or recognises.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentPrompt {
    pub target: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<PromptWait>,
}

/// Wait, in the same request, for the agent to settle (`idle`, `done` or `blocked` unless
/// `until` says otherwise). With a wait, herdr wants to see `working` or `blocked` within five
/// seconds, else `agent_prompt_stalled`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PromptWait {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub until: Vec<AgentStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// `agent.wait`: server-side, pinned to the pane's current occupant.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentWait {
    pub target: String,
    /// Empty: the first settled `idle`, `done` or `blocked`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub until: Vec<AgentStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// `events.wait`'s match. herdr 0.9.0 serves only `pane_agent_status_changed` (others get
/// `unsupported_event_wait_match`); the rest are in the schema.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum EventMatch {
    PaneAgentStatusChanged {
        pane_id: String,
        agent_status: AgentStatus,
    },
    PaneAgentDetected {
        pane_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    PaneExited {
        pane_id: String,
    },
    PaneClosed {
        pane_id: String,
    },
    PaneOutputChanged {
        pane_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        min_revision: Option<u64>,
    },
    WorkspaceClosed {
        workspace_id: String,
    },
    TabClosed {
        tab_id: String,
    },
}

/// `server.live_handoff`: the server hands its live panes to a new server process and exits.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LiveHandoff {
    /// Refuse unless the new server speaks this protocol.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_protocol: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<String>,
    /// The binary for the new server. Unset, herdr 0.9.0 started its own binary again
    /// (`herdr server --handoff-import <socket>`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_exe: Option<String>,
}
