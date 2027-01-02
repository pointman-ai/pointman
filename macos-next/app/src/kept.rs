//! The main window's panels kept between launches, in the Mac app's own shape and place (Panels.swift's `Saved`, under
//! `panels.window.v1` in the app's UserDefaults): the tree, the focused panel, the saved layouts (⌃1–9), the one in use
//! and the side threads open inside panels. Panels and splits are PanelTree.swift's Codable as Swift's JSONEncoder
//! writes them (`{"leaf": {"_0": panel}}`, `{"split": {"axis", "ratio", "first", "second"}}`), so either app reads what
//! the other wrote and core's layout sync (VEL-44) can take it up with no migration. Kept here only: nothing goes to core.
//!
//! What a panel holds is kept as Swift wrote it (`content`, every field): Next reads the kinds it shows (a thread, a
//! project's board, Workflows, Extensions, its trace panels) and keeps the rest as they came, so a save never loses a
//! terminal, a file or a page panel it can't show yet. Next's own trace panels are `pane` panels whose spec has a kind
//! of Next's (`next.traces`, `next.trace`): Swift keeps a spec it doesn't know as it is.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Panels.swift's `Panels.key` outside its tests
pub const KEY: &str = "panels.window.v1";
/// When you last looked at Machines, in seconds since 1970: the Mac app's `machinesSeenAt` (a double in UserDefaults).
pub const SEEN_KEY: &str = "machinesSeenAt";
/// the most saved layouts there are (⌃1–9)
pub const MOST_LAYOUTS: usize = 9;
/// Your sidebar's items as the last launch read them from your settings: Next's own key (the Mac app opens on its whole
/// config, kept in its disk cache's config.json, which Next doesn't keep yet).
pub const SIDEBAR_KEPT_KEY: &str = "next.sidebar.items.v1";
/// Your keys as core last gave them on this Mac (`app.keys.<id>`): Next's own key, as [`SIDEBAR_KEPT_KEY`], so a launch
/// has them from its first key, before core answers and offline too (VEL-108).
pub const KEYS_KEPT_KEY: &str = "next.keys.v1";
/// EXT-213: the machine last picked for each extension's menu pane (`{"screen": "nixos"}`), Next's own key too.
pub const PANE_MACHINES_KEY: &str = "next.pane_machines.v1";

/// Panels.swift's `Saved`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub tree: SNode,
    pub focused: String,
    pub layouts: Vec<SavedLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<usize>,
    /// InPanelSides, as it came (Next opens no side threads inside panels yet)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sides: Option<Value>,
}

/// Panels.swift's `SavedLayout`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedLayout {
    pub id: String,
    pub name: String,
    pub tree: SNode,
}

/// PanelTree.swift's `PanelNode`, as Swift's synthesized Codable writes an enum with associated values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SNode {
    Leaf {
        #[serde(rename = "_0")]
        panel: SPanel,
    },
    Split {
        axis: SAxis,
        ratio: f64,
        first: Box<SNode>,
        second: Box<SNode>,
    },
}

/// PanelTree.swift's `Panel`: its id (a UUID) and what it holds (none: it asks what goes here).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SPanel {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Map<String, Value>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SAxis {
    H,
    V,
}

impl SNode {
    pub fn leaves(&self) -> Vec<&SPanel> {
        match self {
            SNode::Leaf { panel } => vec![panel],
            SNode::Split { first, second, .. } => {
                let mut v = first.leaves();
                v.extend(second.leaves());
                v
            }
        }
    }

    /// PanelNode.shape: what a saved layout and the window are compared by (an amber dot when they differ): each
    /// panel's kind (`·` for an empty one), each split's axis and share in whole percents.
    pub fn shape(&self) -> String {
        match self {
            SNode::Leaf { panel } => panel.content.as_ref().and_then(|c| c.get("kind")).and_then(Value::as_str).unwrap_or("·").to_string(),
            SNode::Split { axis, ratio, first, second } => {
                let a = if *axis == SAxis::H { "h" } else { "v" };
                format!("{a}{}({},{})", (ratio * 100.).round() as i64, first.shape(), second.shape())
            }
        }
    }
}

impl Saved {
    /// Swift's Panels.init(): what was kept, if it reads and its focused panel is in its tree.
    pub fn read(bytes: &[u8]) -> Option<Saved> {
        let mut s: Saved = serde_json::from_slice(bytes).ok()?;
        if !s.tree.leaves().iter().any(|p| p.id == s.focused) {
            return None;
        }
        if s.layouts.is_empty() {
            s.layouts = vec![chat()];
        }
        s.current = s.current.filter(|c| *c < s.layouts.len());
        Some(s)
    }

    /// The bytes Swift would write: compact JSON.
    pub fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

/// SavedLayout.chat: the one there always is, one chat panel, the app as it was.
pub fn chat() -> SavedLayout {
    SavedLayout { id: new_id(), name: "Chat".into(), tree: SNode::Leaf { panel: SPanel { id: new_id(), content: None } } }
}

/// What a kept panel holds, as Next shows it.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// nothing yet: What goes here?
    Empty,
    /// a thread panel, on this thread (core's id, `ch_40`) or none yet
    Thread(Option<String>),
    /// a Project panel on this project's board (its key), or asking which
    Project(Option<String>),
    /// dd-tasks (VEL-104): a Project panel on the Roadmap (`roadmap: true`)
    Roadmap,
    Workflows,
    /// VEL-208: Today, Next's own pane (`{kind: "pane", pane: {kind: "next.today"}}`, as Traces is kept)
    Today,
    /// your pinned posts and side threads (an Inbox panel on its Pinned list)
    Pinned,
    /// MB-1252: your todos alone (an Inbox panel on its Todos list)
    Todos,
    /// your machines (an Inbox panel on its Machines list)
    Machines,
    /// VEL-103: the telemetry board (an Inbox panel on its Telemetry list, Swift's `usage`)
    Telemetry,
    /// VEL-103: rota's Claude accounts, its `rota/accounts` pane (Swift's `accounts` panel): on the machine its source
    /// names (`rota/accounts@mac-m4`), else the first that runs rota
    Rota(Option<String>),
    /// an Inbox panel on its own list (PanelContent.list(.inbox): no `list`)
    Inbox,
    /// an Inbox panel on its Needs you list
    NeedsYou,
    /// the extensions manager, at an extension's page (`listing`: `publisher/id`), or its list
    Extensions(Option<String>),
    /// Next's traces navigator
    Traces,
    /// one thread's trace, popped out
    Trace(String),
    /// a terminal panel: what it opened last, as the Mac app keeps it (its `pane`, PanelLayoutBridge.terminalSpec), or
    /// none yet. Its `session` is the Mac app's own (a session in that app), so Next neither reads nor writes one.
    Terminal(Option<Map<String, Value>>),
    /// a side thread in a panel of its own: its thread and its post (`ch_40`, `post_7`), Swift's thread panel with a
    /// `root`
    Side(String, String),
    /// a web page (`{kind: "page", url, thread?, title?}`, as the Mac app keeps one): kept as it came
    Page(Map<String, Value>),
    /// one extension's pane in a panel of its own (VEL-89): Swift's `.pane` panel's spec (`{extension, open, target}`,
    /// with the pane's `id` once Next knows it), and the thread it was opened from, if one
    Pane(Map<String, Value>, Option<i64>),
    /// EXT-182: an extension's page in Settings as a panel, by the extension's id (`{kind: "next.settings", extension}`)
    Settings(String),
    /// a panel Next can't show yet, kept as it came: its title
    Kept(String),
}

/// MB-1007: core's trace panes (`{kind: "traces"}`, `{kind: "trace", channel: "ch_N"}`), and the retired Trace extension's
/// (`live` and `traces`: the list; `trace` on a channel: its trace), as Next shows them. None: not a trace pane.
pub fn core_trace(spec: &Map<String, Value>) -> Option<What> {
    let s = |k: &str| spec.get(k).and_then(Value::as_str);
    let channel = |v: Option<&Value>| match v? {
        Value::String(t) => thread_number(t),
        v => v.as_i64(),
    };
    let ext = s("extension") == Some("trace") && matches!(s("kind"), None | Some("extension"));
    match (s("kind"), ext, s("open")) {
        (Some("traces"), ..) | (_, true, Some("live" | "traces")) => Some(What::Traces),
        (Some("trace"), ..) => Some(channel(spec.get("channel")).map_or(What::Traces, |n| What::Trace(format!("ch_{n}")))),
        (_, true, Some("trace")) => {
            Some(channel(spec.get("target").and_then(|t| t.get("channel"))).map_or(What::Traces, |n| What::Trace(format!("ch_{n}"))))
        }
        _ => None,
    }
}

/// What Swift's `content` says, as Next shows it.
pub fn what(content: Option<&Map<String, Value>>) -> What {
    let Some(c) = content else { return What::Empty };
    let s = |k: &str| c.get(k).and_then(Value::as_str);
    let n = |k: &str| c.get(k).and_then(Value::as_i64);
    match s("kind").unwrap_or("") {
        "thread" if c.get("root").is_none_or(Value::is_null) => What::Thread(n("thread").map(|t| format!("ch_{t}"))),
        "thread" if n("thread").is_some() && n("root").is_some() => {
            What::Side(format!("ch_{}", n("thread").unwrap_or_default()), format!("post_{}", n("root").unwrap_or_default()))
        }
        "project" if c.get("roadmap").and_then(Value::as_bool) != Some(true) => What::Project(s("project").map(str::to_string)),
        "project" => What::Roadmap,
        "inbox" if s("list") == Some("workflows") => What::Workflows,
        "inbox" if s("list") == Some("pinned") => What::Pinned,
        "inbox" if s("list") == Some("todos") => What::Todos,
        "inbox" if s("list") == Some("machines") => What::Machines,
        "inbox" if s("list") == Some("needs_you") => What::NeedsYou,
        "inbox" if s("list") == Some("usage") => What::Telemetry,
        // no list, or one Swift doesn't know, is the Inbox (PanelList's decoder)
        "inbox" => What::Inbox,
        "extensions" => What::Extensions(s("listing").map(str::to_string)),
        "terminal" => What::Terminal(c.get("pane").and_then(Value::as_object).cloned()),
        "pane" => {
            let pane = c.get("pane").and_then(Value::as_object);
            match pane.and_then(|p| p.get("kind")).and_then(Value::as_str) {
                Some("next.traces") => What::Traces,
                Some("next.today") => What::Today,
                Some("next.settings") => match pane.and_then(|p| p.get("extension")).and_then(Value::as_str).filter(|e| !e.is_empty()) {
                    Some(e) => What::Settings(e.to_string()),
                    None => What::Kept(title(c)),
                },
                Some("next.trace") => match pane.and_then(|p| p.get("thread")).and_then(Value::as_str) {
                    Some(t) => What::Trace(t.to_string()),
                    None => What::Traces,
                },
                // core's own (MB-1007), and the retired Trace extension's panes, kept from before, as core's; another
                // extension's pane (a call's names none: kept as it came)
                _ => match (pane.and_then(core_trace), pane.filter(|p| p.get("extension").and_then(Value::as_str).is_some_and(|e| !e.is_empty()))) {
                    (Some(w), _) => w,
                    (None, Some(p)) => What::Pane(p.clone(), n("thread")),
                    (None, None) => What::Kept(title(c)),
                },
            }
        }
        "page" if s("url").and_then(crate::page::web_link).is_some() => What::Page(c.clone()),
        "accounts" => What::Rota(s("source").filter(|s| !s.is_empty()).map(str::to_string)),
        _ => What::Kept(title(c)),
    }
}

/// What Next writes for what a panel shows (PanelContent's fields; none for an empty panel).
pub fn content(what: &What) -> Option<Map<String, Value>> {
    let v = match what {
        What::Empty | What::Kept(_) => return None,
        What::Page(c) => return Some(c.clone()),
        What::Thread(t) => match t.as_deref().and_then(thread_number) {
            Some(n) => json!({"kind": "thread", "thread": n}),
            None => json!({"kind": "thread"}),
        },
        What::Project(Some(k)) => json!({"kind": "project", "project": k}),
        What::Project(None) => json!({"kind": "project"}),
        What::Roadmap => json!({"kind": "project", "roadmap": true}),
        What::Workflows => json!({"kind": "inbox", "list": "workflows"}),
        What::Pinned => json!({"kind": "inbox", "list": "pinned"}),
        What::Todos => json!({"kind": "inbox", "list": "todos"}),
        What::Machines => json!({"kind": "inbox", "list": "machines"}),
        What::Telemetry => json!({"kind": "inbox", "list": "usage"}),
        What::Rota(Some(src)) => json!({"kind": "accounts", "source": src}),
        What::Rota(None) => json!({"kind": "accounts"}),
        What::Inbox => json!({"kind": "inbox"}),
        What::NeedsYou => json!({"kind": "inbox", "list": "needs_you"}),
        What::Extensions(None) => json!({"kind": "extensions"}),
        What::Extensions(Some(l)) => json!({"kind": "extensions", "listing": l}),
        What::Traces => json!({"kind": "pane", "pane": {"kind": "traces"}}),
        What::Today => json!({"kind": "pane", "pane": {"kind": "next.today"}}),
        What::Settings(e) => json!({"kind": "pane", "pane": {"kind": "next.settings", "extension": e}}),
        What::Trace(t) => json!({"kind": "pane", "pane": {"kind": "trace", "channel": t}}),
        What::Pane(spec, Some(t)) => json!({"kind": "pane", "pane": spec, "thread": t}),
        What::Pane(spec, None) => json!({"kind": "pane", "pane": spec}),
        What::Terminal(Some(spec)) => json!({"kind": "terminal", "pane": spec}),
        What::Terminal(None) => json!({"kind": "terminal"}),
        What::Side(t, r) => match (thread_number(t), r.strip_prefix("post_").and_then(|n| n.parse::<i64>().ok())) {
            (Some(t), Some(r)) => json!({"kind": "thread", "thread": t, "root": r}),
            _ => return None,
        },
    };
    v.as_object().cloned()
}

/// `ch_40` -> 40: Swift keeps a thread panel's thread as a number
pub fn thread_number(id: &str) -> Option<i64> {
    id.strip_prefix("ch_").unwrap_or(id).parse().ok()
}

/// A panel's title as Swift's strip has it before it loads (PanelContent.label: its file's name, a side thread, an Inbox
/// panel's list, else its kind's).
pub fn title(c: &Map<String, Value>) -> String {
    let s = |k: &str| c.get(k).and_then(Value::as_str);
    if c.get("root").is_some_and(|r| !r.is_null()) {
        return "Thread".into();
    }
    if c.get("roadmap").and_then(Value::as_bool) == Some(true) {
        return "Roadmap".into();
    }
    if let Some(t) = s("title").filter(|t| !t.is_empty()) {
        return t.to_string();
    }
    match (s("kind").unwrap_or(""), s("list")) {
        ("inbox", Some("needs_you")) => "Needs you".into(),
        ("inbox", Some("machines")) => "Machines".into(),
        ("inbox", Some("usage")) => "Telemetry".into(),
        ("inbox", Some("pinned")) => "Pinned".into(),
        (k, _) => match k {
            "thread" | "channel" => "Channel",
            "accounts" => "Rota",
            "terminal" => "Terminal",
            "file" => "File",
            "artifact" => "Artifact",
            "page" | "github" => "Page",
            "inbox" => "Inbox",
            "pane" => "Pane",
            "project" => "Project",
            "extensions" => "Extensions",
            "profile" => "Profile",
            "item" => "Task",
            "attachments" => "Files",
            _ => "Panel",
        }
        .into(),
    }
}

/// A pane's instructions (FLOW-4; docs/dev/panes.md, "Pane state, both ways"; PaneInstructions.swift): text a
/// workflow's panel step puts on top of the pane it opens, in the layout entry's `pane` spec with `opened_by: "board"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instructions {
    /// as written, at most core's most (`MOST_INSTRUCTIONS` characters)
    pub text: String,
    /// who opened the pane with them (`opened_by`): `board` for a workflow's panel step
    pub by: Option<String>,
}

/// the most of a pane's instructions core keeps, in characters (PaneInstructions.most)
pub const MOST_INSTRUCTIONS: usize = 4000;

/// A panel's `pane` spec's instructions, if it has some that aren't only spaces (PaneInstructions.init).
pub fn instructions(pane: &Map<String, Value>) -> Option<Instructions> {
    let text = pane.get("instructions").and_then(Value::as_str).filter(|t| !t.trim().is_empty())?;
    Some(Instructions {
        text: text.chars().take(MOST_INSTRUCTIONS).collect(),
        by: pane.get("opened_by").and_then(Value::as_str).map(str::to_string),
    })
}

/// A new panel's or layout's id: a version 4 UUID, upper case as Swift's `uuidString` writes it.
pub fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let word = |salt: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(salt);
        h.write_u64(N.fetch_add(1, Ordering::Relaxed));
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        h.finish()
    };
    let (a, b) = (word(1), word(2));
    let (a, b) = ((a & 0xffff_ffff_ffff_0fff) | 0x4000, (b & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000);
    format!("{:08X}-{:04X}-{:04X}-{:04X}-{:012X}", a >> 32, (a >> 16) & 0xffff, a & 0xffff, b >> 48, b & 0xffff_ffff_ffff)
}

/// Where the panels are kept: the app's UserDefaults under a key (Swift's place), a file (tests), or nowhere (a window
/// that keeps nothing: most tests).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Store {
    #[default]
    None,
    Defaults(String),
    File(PathBuf),
}

impl Store {
    /// Where a launch keeps its panels: `POINTMAN_NEXT_PANELS` (a file); else, for a launch given its own settings file
    /// (`POINTMAN_NEXT_SETTINGS`: keys-smoke-ax's fresh folder each launch), `panels.json` beside it, as its drafts and
    /// layouts are; else the app's UserDefaults, the Mac app's place.
    pub fn for_launch() -> Store {
        // another workspace than this Mac's first (MB-1226): beside its drafts and layouts, never the first's UserDefaults
        let own = next_theme::settings::board().map(|_| next_theme::settings::kept("settings.toml").to_string_lossy().to_string());
        Store::from_env(std::env::var("POINTMAN_NEXT_PANELS").ok(), own.or_else(|| std::env::var("POINTMAN_NEXT_SETTINGS").ok()))
    }

    fn from_env(panels: Option<String>, settings: Option<String>) -> Store {
        match (panels.filter(|p| !p.is_empty()), settings.filter(|s| !s.is_empty())) {
            (Some(p), _) => Store::File(PathBuf::from(p)),
            (None, Some(s)) => Store::File(PathBuf::from(s).with_file_name("panels.json")),
            (None, None) => Store::Defaults(KEY.into()),
        }
    }

    pub fn read(&self) -> Option<Vec<u8>> {
        match self {
            Store::None => None,
            Store::File(p) => std::fs::read(p).ok(),
            Store::Defaults(key) => defaults::read(key),
        }
    }

    pub fn write(&self, bytes: &[u8]) {
        match self {
            Store::None => {}
            Store::File(p) => {
                let _ = std::fs::write(p, bytes);
            }
            Store::Defaults(key) => defaults::write(key, bytes),
        }
    }

    /// When you last looked at Machines (seconds since 1970; 0: never), kept where the panels are: `machinesSeenAt` in
    /// UserDefaults as the Mac app keeps it, else `machines_seen_at` beside the panels' file.
    pub fn seen_at(&self) -> i64 {
        match self {
            Store::None => 0,
            Store::File(p) => std::fs::read_to_string(p.with_file_name("machines_seen_at")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0),
            Store::Defaults(_) => defaults::read_double(SEEN_KEY) as i64,
        }
    }

    pub fn set_seen_at(&self, secs: i64) {
        match self {
            Store::None => {}
            Store::File(p) => {
                let _ = std::fs::write(p.with_file_name("machines_seen_at"), secs.to_string());
            }
            Store::Defaults(_) => defaults::write_double(SEEN_KEY, secs as f64),
        }
    }

    /// Your sidebar's items as a launch last read them from your settings (None: never), for the next to open on before
    /// it reads them again; kept where the panels are: [`SIDEBAR_KEPT_KEY`] in UserDefaults, else `sidebar_items.json`
    /// beside the panels' file.
    pub fn sidebar_items(&self) -> Option<Vec<String>> {
        let bytes = match self {
            Store::None => None,
            Store::File(p) => std::fs::read(p.with_file_name("sidebar_items.json")).ok(),
            Store::Defaults(_) => defaults::read(SIDEBAR_KEPT_KEY),
        }?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn set_sidebar_items(&self, items: &[String]) {
        let Ok(bytes) = serde_json::to_vec(items) else { return };
        match self {
            Store::None => {}
            Store::File(p) => {
                let _ = std::fs::write(p.with_file_name("sidebar_items.json"), bytes);
            }
            Store::Defaults(_) => defaults::write(SIDEBAR_KEPT_KEY, &bytes),
        }
    }

    /// Your keys as core last gave them on this Mac (by `app.keys.<id>`; None: never), for the next launch to start from
    /// until core answers; kept where the panels are: [`KEYS_KEPT_KEY`] in UserDefaults, else `your_keys.json` beside the
    /// panels' file.
    pub fn your_keys(&self) -> Option<HashMap<String, Vec<String>>> {
        let bytes = match self {
            Store::None => None,
            Store::File(p) => std::fs::read(p.with_file_name("your_keys.json")).ok(),
            Store::Defaults(_) => defaults::read(KEYS_KEPT_KEY),
        }?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn set_your_keys(&self, keys: &HashMap<String, Vec<String>>) {
        let Ok(bytes) = serde_json::to_vec(keys) else { return };
        match self {
            Store::None => {}
            Store::File(p) => {
                let _ = std::fs::write(p.with_file_name("your_keys.json"), bytes);
            }
            Store::Defaults(_) => defaults::write(KEYS_KEPT_KEY, &bytes),
        }
    }

    /// EXT-213: the machine last picked for an extension's menu pane, kept where the panels are: [`PANE_MACHINES_KEY`] in
    /// UserDefaults, else `pane_machines.json` beside the panels' file.
    pub fn pane_machine(&self, extension: &str) -> Option<String> {
        self.pane_machines().remove(extension)
    }

    fn pane_machines(&self) -> HashMap<String, String> {
        let bytes = match self {
            Store::None => None,
            Store::File(p) => std::fs::read(p.with_file_name("pane_machines.json")).ok(),
            Store::Defaults(_) => defaults::read(PANE_MACHINES_KEY),
        };
        bytes.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn set_pane_machine(&self, extension: &str, machine: &str) {
        let mut all = self.pane_machines();
        all.insert(extension.to_string(), machine.to_string());
        let Ok(bytes) = serde_json::to_vec(&all) else { return };
        match self {
            Store::None => {}
            Store::File(p) => {
                let _ = std::fs::write(p.with_file_name("pane_machines.json"), bytes);
            }
            Store::Defaults(_) => defaults::write(PANE_MACHINES_KEY, &bytes),
        }
    }
}

#[cfg(target_os = "macos")]
mod defaults {
    use objc2_foundation::{NSData, NSString, NSUserDefaults};

    /// the bytes kept under `key` in the app's standard UserDefaults, as Swift's `UserDefaults.standard.data(forKey:)`
    pub fn read(key: &str) -> Option<Vec<u8>> {
        let d = NSUserDefaults::standardUserDefaults();
        d.dataForKey(&NSString::from_str(key)).map(|data| data.to_vec())
    }

    /// as Swift's `UserDefaults.standard.set(data, forKey:)`
    pub fn write(key: &str, bytes: &[u8]) {
        let d = NSUserDefaults::standardUserDefaults();
        let data = NSData::with_bytes(bytes);
        // SAFETY: an NSData is a property-list object, as setObject:forKey: asks
        unsafe { d.setObject_forKey(Some(&data), &NSString::from_str(key)) };
    }

    /// as Swift's `UserDefaults.standard.double(forKey:)`: 0 when there's none
    pub fn read_double(key: &str) -> f64 {
        NSUserDefaults::standardUserDefaults().doubleForKey(&NSString::from_str(key))
    }

    /// as Swift's `UserDefaults.standard.set(double, forKey:)`
    pub fn write_double(key: &str, value: f64) {
        NSUserDefaults::standardUserDefaults().setDouble_forKey(value, &NSString::from_str(key));
    }

    #[cfg(test)]
    pub fn remove(key: &str) {
        NSUserDefaults::standardUserDefaults().removeObjectForKey(&NSString::from_str(key));
    }
}

#[cfg(not(target_os = "macos"))]
mod defaults {
    pub fn read(_: &str) -> Option<Vec<u8>> {
        None
    }
    pub fn write(_: &str, _: &[u8]) {}
    pub fn read_double(_: &str) -> f64 {
        0.0
    }
    pub fn write_double(_: &str, _: f64) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// written by the Mac app's own types and JSONEncoder (before the Swift app was retired, MB-1145)
    const SWIFT: &[u8] = include_bytes!("../tests/fixtures/swift_panels.json");

    /// PaneInstructions.init: the text and who opened the pane, none for spaces, cut to core's most
    #[test]
    fn a_panes_instructions_are_its_specs_text_and_who_opened_it() {
        let spec = |v: Value| v.as_object().cloned().unwrap();
        let i = instructions(&spec(json!({"kind": "channel", "channel": "ch_120", "opened_by": "board", "instructions": "Ship what's green."})));
        assert_eq!(i, Some(Instructions { text: "Ship what's green.".into(), by: Some("board".into()) }));
        assert_eq!(instructions(&spec(json!({"instructions": " \n "}))), None, "only spaces: none");
        assert_eq!(instructions(&spec(json!({"opened_by": "board"}))), None);
        let long = "é".repeat(MOST_INSTRUCTIONS + 10);
        let cut = instructions(&spec(json!({"instructions": long}))).unwrap();
        assert_eq!((cut.text.chars().count(), cut.by), (MOST_INSTRUCTIONS, None), "cut by characters, not bytes");
    }

    #[test]
    fn a_layout_the_swift_app_wrote_reads_whole() {
        let s = Saved::read(SWIFT).expect("Swift's Saved");
        assert_eq!(s.focused, "22222222-2222-4222-8222-222222222222");
        assert_eq!(s.current, Some(1));
        assert_eq!(s.layouts.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Chat", "Review"]);
        assert_eq!(s.tree.shape(), "h62(thread,v40(v50(project,inbox),h30(terminal,·)))");
        assert_eq!(s.layouts[1].tree.shape(), "h70(project,thread)");
        let whats: Vec<What> = s.tree.leaves().iter().map(|p| what(p.content.as_ref())).collect();
        assert_eq!(
            whats,
            [
                What::Thread(Some("ch_28818".into())),
                What::Project(Some("VEL".into())),
                What::Workflows,
                What::Terminal(json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "machine_4", "folder": "~/vel29"}}).as_object().cloned()),
                What::Empty
            ]
        );
        assert_eq!(what(s.layouts[1].tree.leaves()[0].content.as_ref()), What::Roadmap, "a Project panel on the Roadmap");
        let sides = s.sides.as_ref().expect("the side thread open in the thread panel");
        assert_eq!(sides["keyed"][0], "11111111-1111-4111-8111-111111111111");
    }

    #[test]
    fn what_next_writes_is_what_swift_wrote_field_for_field() {
        // read and written again: the same JSON values (Swift's key order is its own, so compare values, not bytes)
        let s = Saved::read(SWIFT).unwrap();
        let again: Value = serde_json::from_slice(&s.bytes()).unwrap();
        let swift: Value = serde_json::from_slice(SWIFT).unwrap();
        assert_eq!(again, swift);
        // and a kind Next shows, written from Next's side, is Swift's PanelContent
        let s = |w: What| Value::Object(content(&w).unwrap());
        assert_eq!(s(What::Thread(Some("ch_40".into()))), json!({"kind": "thread", "thread": 40}));
        assert_eq!(s(What::Thread(None)), json!({"kind": "thread"}));
        assert_eq!(s(What::Project(Some("VEL".into()))), json!({"kind": "project", "project": "VEL"}));
        assert_eq!(s(What::Workflows), json!({"kind": "inbox", "list": "workflows"}));
        assert_eq!(s(What::Pinned), json!({"kind": "inbox", "list": "pinned"}));
        assert_eq!(what(json!({"kind": "inbox", "list": "pinned"}).as_object()), What::Pinned, "the Mac app's Pinned panel");
        assert_eq!(s(What::Machines), json!({"kind": "inbox", "list": "machines"}));
        assert_eq!(what(json!({"kind": "inbox", "list": "machines"}).as_object()), What::Machines);
        // VEL-103: the Mac app's Telemetry panel
        assert_eq!(s(What::Telemetry), json!({"kind": "inbox", "list": "usage"}));
        assert_eq!(what(json!({"kind": "inbox", "list": "usage"}).as_object()), What::Telemetry);
        // VEL-103: the Mac app's Rota panel, on a machine or not
        assert_eq!(what(json!({"kind": "accounts", "source": "rota/accounts@mac-m4"}).as_object()), What::Rota(Some("rota/accounts@mac-m4".into())));
        assert_eq!(s(What::Rota(None)), json!({"kind": "accounts"}));
        assert_eq!(what(json!({"kind": "accounts"}).as_object()), What::Rota(None));
        // Swift writes the Inbox's own list as no `list` at all, and reads a list it doesn't know as the Inbox
        assert_eq!(s(What::Inbox), json!({"kind": "inbox"}));
        assert_eq!(what(json!({"kind": "inbox"}).as_object()), What::Inbox, "the Mac app's Inbox panel");
        assert_eq!(what(json!({"kind": "inbox", "list": "inbox"}).as_object()), What::Inbox);
        assert_eq!(what(json!({"kind": "inbox", "list": "later"}).as_object()), What::Inbox, "a list Swift doesn't know");
        assert_eq!(s(What::NeedsYou), json!({"kind": "inbox", "list": "needs_you"}));
        assert_eq!(what(json!({"kind": "inbox", "list": "needs_you"}).as_object()), What::NeedsYou);
        assert_eq!(s(What::Extensions(None)), json!({"kind": "extensions"}));
        assert_eq!(what(s(What::Extensions(Some("pointman-ai/cam".into()))).as_object()), What::Extensions(Some("pointman-ai/cam".into())));
        for w in [What::Thread(Some("ch_40".into())), What::Project(None), What::Roadmap, What::Workflows, What::Inbox, What::NeedsYou, What::Telemetry, What::Extensions(None), What::Traces, What::Today, What::Todos, What::Trace("ch_7".into())] {
            assert_eq!(what(content(&w).as_ref()), w, "{w:?} reads back as it was");
        }
        assert_eq!(content(&What::Empty), None, "an empty panel has no content, as Swift's nil");
    }

    #[test]
    fn an_extensions_pane_is_a_panel_of_its_own_kept_as_swifts_pane_panel() {
        // Swift's Panels.openPane: the pane's spec, and the thread it was opened beside
        let swift = json!({"kind": "pane", "thread": 40, "pane": {"extension": "linear", "open": "board", "target": {"issue": "VEL-29"}}});
        let spec = json!({"extension": "linear", "open": "board", "target": {"issue": "VEL-29"}}).as_object().cloned().unwrap();
        let w = what(swift.as_object());
        assert_eq!(w, What::Pane(spec.clone(), Some(40)));
        assert_eq!(Value::Object(content(&w).unwrap()), swift, "written back as Swift wrote it");
        // one picked in an empty panel: no thread
        let picked = json!({"kind": "pane", "pane": {"extension": "screen", "open": "live", "target": {}, "id": "pane_12"}});
        assert_eq!(Value::Object(content(&what(picked.as_object())).unwrap()), picked, "Next's pane id rides along in the spec");
        // a call's pane names no extension: kept as it came; the trace extension's are Next's own
        assert_eq!(what(json!({"kind": "pane", "pane": {"kind": "call", "call": "call_9", "machine": "mac-m4"}}).as_object()), What::Kept("Pane".into()));
        assert_eq!(what(json!({"kind": "pane", "pane": {"kind": "next.traces"}}).as_object()), What::Traces);
        // MB-1007: traces are core's: its kinds are written and read, and the Trace extension's kept panes open as core's
        assert_eq!(Value::Object(content(&What::Traces).unwrap()), json!({"kind": "pane", "pane": {"kind": "traces"}}));
        assert_eq!(Value::Object(content(&What::Trace("ch_7".into())).unwrap()), json!({"kind": "pane", "pane": {"kind": "trace", "channel": "ch_7"}}));
        assert_eq!(what(json!({"kind": "pane", "pane": {"kind": "next.trace", "thread": "ch_7"}}).as_object()), What::Trace("ch_7".into()), "Next's own, from before");
        for (old, w) in [
            (json!({"extension": "trace", "open": "live", "target": {}}), What::Traces),
            (json!({"extension": "trace", "open": "traces", "target": {}}), What::Traces),
            (json!({"extension": "trace", "open": "trace", "target": {"channel": 28818}}), What::Trace("ch_28818".into())),
            (json!({"extension": "trace", "open": "trace", "target": {"channel": "ch_5"}}), What::Trace("ch_5".into())),
            (json!({"kind": "trace", "channel": "ch_9"}), What::Trace("ch_9".into())),
            (json!({"kind": "traces"}), What::Traces),
        ] {
            assert_eq!(what(json!({"kind": "pane", "pane": old.clone()}).as_object()), w, "{old}");
        }
        assert_eq!(core_trace(json!({"extension": "cam", "open": "live"}).as_object().unwrap()), None, "another extension's stays its own");
        // EXT-182: an extension's Settings page, Next's own too, by its extension
        let page = json!({"kind": "pane", "pane": {"kind": "next.settings", "extension": "ambient"}});
        assert_eq!(what(page.as_object()), What::Settings("ambient".into()));
        assert_eq!(Value::Object(content(&What::Settings("ambient".into())).unwrap()), page, "read back as it was");
        assert_eq!(what(json!({"kind": "pane", "pane": {"kind": "next.settings"}}).as_object()), What::Kept("Pane".into()), "no extension: kept");
    }

    #[test]
    fn what_doesnt_read_isnt_kept() {
        assert_eq!(Saved::read(b"{}"), None);
        assert_eq!(Saved::read(b"not json"), None);
        // the focused panel must be in the tree, as Swift asks
        let s = Saved::read(SWIFT).unwrap();
        let mut gone = s.clone();
        gone.focused = new_id();
        assert_eq!(Saved::read(&gone.bytes()), None);
        // no layouts: Chat; a current past them: none
        let mut few = s.clone();
        few.layouts.clear();
        few.current = Some(4);
        let back = Saved::read(&few.bytes()).unwrap();
        assert_eq!((back.layouts.len(), back.layouts[0].name.as_str(), back.current), (1, "Chat", None));
    }

    #[test]
    fn ids_are_swifts_uuids() {
        let a = new_id();
        assert_eq!(a.len(), 36);
        assert_eq!(a.chars().nth(14), Some('4'), "version 4: {a}");
        assert!("89AB".contains(a.chars().nth(19).unwrap()), "RFC 4122 variant: {a}");
        assert!(a.chars().all(|c| c == '-' || c.is_ascii_digit() || c.is_ascii_uppercase()), "upper case: {a}");
        assert_ne!(a, new_id());
    }

    #[test]
    fn a_launch_with_its_own_settings_keeps_its_panels_beside_them() {
        assert_eq!(Store::from_env(None, None), Store::Defaults(KEY.into()), "the Mac app's place");
        assert_eq!(Store::from_env(None, Some("/tmp/k/state/settings.toml".into())), Store::File("/tmp/k/state/panels.json".into()));
        assert_eq!(Store::from_env(Some("/tmp/p.json".into()), Some("/tmp/k/settings.toml".into())), Store::File("/tmp/p.json".into()));
    }

    /// The sidebar's items are kept beside the panels' file, and read back as they were; none kept, none read.
    #[test]
    fn the_sidebars_items_are_kept_beside_the_panels() {
        let f = std::env::temp_dir().join(format!("next-kept-sidebar-{}", std::process::id())).join("panels.json");
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::remove_file(f.with_file_name("sidebar_items.json"));
        let store = Store::File(f.clone());
        assert_eq!(store.sidebar_items(), None, "never read");
        let items = ["today", "needs_you", "inbox"].map(String::from);
        store.set_sidebar_items(&items);
        assert_eq!(store.sidebar_items().as_deref(), Some(&items[..]));
        assert_eq!(Store::None.sidebar_items(), None);
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    /// Your keys are kept beside the panels' file, and read back as they were ([]: none); none kept, none read.
    #[test]
    fn your_keys_are_kept_beside_the_panels() {
        let f = std::env::temp_dir().join(format!("next-kept-keys-{}", std::process::id())).join("panels.json");
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::remove_file(f.with_file_name("your_keys.json"));
        let store = Store::File(f.clone());
        assert_eq!(store.your_keys(), None, "never kept");
        let keys = HashMap::from([("app.keys.panels.focus_left".to_string(), vec!["opt+h".to_string()]), ("app.keys.go.search".to_string(), vec![])]);
        store.set_your_keys(&keys);
        assert_eq!(store.your_keys(), Some(keys));
        assert_eq!(Store::None.your_keys(), None);
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_store_is_the_apps_user_defaults() {
        // Swift's tests keep their panels under a key of their own; so do these
        let key = "panels.window.tests";
        defaults::remove(key);
        let store = Store::Defaults(key.into());
        assert_eq!(store.read(), None);
        store.write(SWIFT);
        assert_eq!(store.read().as_deref(), Some(SWIFT));
        defaults::remove(key);
    }
}
