//! What Machines shows, worked out from core's types: what's wrong (MachineHealth.swift), each machine with its nodes
//! (Nodes.swift), what needs an update or a sign-in and what each machine runs (MachineParts.swift), the permission
//! lists (PermissionLists.swift) and the agents that arrived lately (TelemetryView.swift's NewAgentsSection). Plain
//! functions over what the board gives, tested on their own.

use std::collections::HashMap;

use next_board::health_fix::{self, Fix};
use next_board::machines::Rules;
use next_board::{Machine, Node, pb};

/// a disk with less free than this is a problem
pub const LOW_DISK_GB: f64 = 20.0;
/// failed agent runs this recent are listed
pub const RUN_WINDOW: i64 = 24 * 3600;
/// New agents: those that arrived in the last this many days
pub const NEW_AGENT_DAYS: i32 = 3;
/// a machine's sessions shown before "Show all"
pub const USAGE_FIRST: usize = 5;
/// Settings' item for machines' keys (Settings › Privacy & Security), and for keep awake (Settings › Machines)
pub const KEYS_ITEM: &str = "security.machines";
pub const AWAKE_ITEM: &str = "machines.list";

/// What's wrong, most serious first (Swift's order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Offline,
    FailedRuns,
    FailedFiles,
    LowDisk,
    Keys,
}

/// Where a problem's click goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    /// the thread it was working in
    Thread(String),
    /// a Settings item
    Settings(String),
    /// the machine's own row, below
    Machine(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub detail: String,
    /// when it happened, for "new since you last looked" (failed runs)
    pub at: Option<i64>,
    pub route: Option<Route>,
    /// VEL-105 step 7: what else it names, for its menu (MachineProblem.refs, MB-660): (its words, its link), the failed
    /// run and its agent
    pub refs: Vec<(String, String)>,
}

impl Problem {
    /// its SF Symbol (MachineProblem.icon, MachineHealth.swift:26)
    pub fn icon(&self) -> &'static str {
        match self.kind {
            Kind::Offline => "bolt.horizontal.circle",
            Kind::FailedRuns => "exclamationmark.bubble",
            Kind::FailedFiles => "exclamationmark.triangle",
            Kind::LowDisk => "internaldrive",
            Kind::Keys => "key",
        }
    }
}

pub fn secs(t: Option<&buffa_types::google::protobuf::Timestamp>) -> Option<i64> {
    t.map(|t| t.seconds)
}

/// "just now", "4 min ago", "10 h ago", "2 d ago", or "never"
pub fn ago(t: Option<i64>, now: i64) -> String {
    let Some(t) = t.filter(|t| *t > 0) else { return "never".into() };
    let d = (now - t) as f64;
    if d < 45.0 {
        "just now".into()
    } else if d < 3600.0 {
        format!("{} min ago", ((d / 60.0).round() as i64).max(1))
    } else if d < 86_400.0 {
        format!("{} h ago", (d / 3600.0).round() as i64)
    } else {
        format!("{} d ago", (d / 86_400.0).round() as i64)
    }
}

/// The machine a node runs on: its machine's name, else its own.
pub fn machine_of(n: &Node) -> String {
    n.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| n.name.clone())
}

/// The Python node's heartbeat: its publishing (core sends it for that node alone; V1Models.status).
pub fn is_python(n: &Node) -> bool {
    n.publishing.as_option().is_some()
}

pub fn on_stream(n: &Node) -> bool {
    n.via == pb::node::Via::VIA_STREAM
}

/// A machine: its nodes, and its Python node's heartbeat (publishing, disk) while it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct MachineNodes {
    pub machine: String,
    pub python: Option<Node>,
    pub nodes: Vec<Node>,
}

impl MachineNodes {
    pub fn online(&self) -> bool {
        self.python.as_ref().map(|p| p.online).unwrap_or_else(|| self.nodes.iter().any(|n| n.online))
    }

    /// every session its online nodes measure, the most memory first
    pub fn usage(&self) -> Vec<pb::node::SessionUsage> {
        let mut out: Vec<_> = self.nodes.iter().filter(|n| n.online).flat_map(|n| n.usage.iter().cloned()).collect();
        out.sort_by(|a, b| b.ram_mb.unwrap_or(0.0).total_cmp(&a.ram_mb.unwrap_or(0.0)));
        out
    }

    /// a node of it is on the stream, online, and takes terminals (core says 409 otherwise)
    pub fn takes_terminals(&self) -> bool {
        self.nodes.iter().any(|n| on_stream(n) && n.online && n.kinds.iter().any(|k| k == "terminal.open"))
    }

    /// the node that reports its keep-awake: the one with settings, else any online, else the first
    pub fn settings_node(&self) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|n| n.settings.as_option().is_some() || n.settings_version.is_some())
            .or_else(|| self.nodes.iter().find(|n| n.online))
            .or_else(|| self.nodes.first())
    }

    /// a line for each node when it has more than one, or when one's on the stream (to see the new node working)
    pub fn shows_nodes(&self) -> bool {
        self.nodes.len() > 1 || self.nodes.iter().any(on_stream)
    }

    /// its Python node's line: "Online · 3 publishing · 2 queued · v0.4.12", or "Offline · last seen 2 h ago"
    pub fn python_line(&self, now: i64) -> Option<String> {
        let a = self.python.as_ref()?;
        if !a.online {
            return Some(format!("Offline · last seen {}", ago(secs(a.last_seen_at.as_option()), now)));
        }
        let mut bits = vec!["Online".to_string()];
        if let Some(p) = a.publishing.as_option() {
            if !p.active.is_empty() {
                bits.push(format!("{} publishing", p.active.len()));
            }
            if let Some(q) = p.queued.filter(|q| *q > 0) {
                bits.push(format!("{q} queued"));
            }
        }
        if let Some(v) = &a.version {
            bits.push(format!("v{v}"));
        }
        Some(bits.join(" · "))
    }

    /// its Python node's free disk, and whether it's low
    pub fn disk(&self) -> Option<(String, bool)> {
        let gb = self.python.as_ref()?.disk_free_gb?;
        Some((format!("{} GB free", gb as i64), gb < LOW_DISK_GB))
    }
}

/// the Python nodes, most recently seen first (as core's status lists their heartbeats)
fn pythons(nodes: &[Node]) -> Vec<&Node> {
    let mut out: Vec<&Node> = nodes.iter().filter(|n| is_python(n)).collect();
    out.sort_by_key(|n| std::cmp::Reverse(secs(n.last_seen_at.as_option()).unwrap_or(0)));
    out
}

/// Every machine with its nodes: machines with a Python node first, most recently seen first; then those with only
/// other nodes, in the list's order. A machine's nodes: the Python node first, then by name.
pub fn machines(nodes: &[Node]) -> Vec<MachineNodes> {
    let mut order: Vec<String> = vec![];
    let mut python: HashMap<String, Node> = HashMap::new();
    for a in pythons(nodes) {
        let m = machine_of(a);
        if !python.contains_key(&m) {
            python.insert(m.clone(), a.clone());
            order.push(m);
        }
    }
    let mut by: HashMap<String, Vec<Node>> = HashMap::new();
    for n in nodes {
        let m = machine_of(n);
        if !by.contains_key(&m) && !python.contains_key(&m) {
            order.push(m.clone());
        }
        by.entry(m).or_default().push(n.clone());
    }
    order
        .into_iter()
        .map(|m| {
            let mut ns = by.remove(&m).unwrap_or_default();
            ns.sort_by(|a, b| (on_stream(a), &a.name).cmp(&(on_stream(b), &b.name)));
            MachineNodes { python: python.remove(&m), nodes: ns, machine: m }
        })
        .collect()
}

/// What's wrong, most serious first: a machine offline, files that didn't publish, a disk filling up (from Python
/// nodes' heartbeats), a machine with no Python node none of whose nodes is online, agents' runs that failed in the
/// last day, machines waiting for their key's approval.
pub fn problems(nodes: &[Node], runs: &[pb::Run], keys: &[Machine], now: i64) -> Vec<Problem> {
    let mut out = vec![];
    for a in pythons(nodes) {
        let name = machine_of(a);
        if !a.online {
            out.push(Problem {
                kind: Kind::Offline,
                id: format!("offline-{}", a.name),
                title: format!("{name} is offline"),
                detail: format!("Last seen {}. Its agents won't wake, and its files won't publish, until it's back.", ago(secs(a.last_seen_at.as_option()), now)),
                at: None,
                route: Some(Route::Machine(name.clone())),
                refs: vec![],
            });
        }
        if let Some(p) = a.publishing.as_option() {
            let failed = (p.failed.unwrap_or(0).max(0) as usize).max(p.failures.len());
            if failed > 0 {
                let first = p.failures.first();
                let file = first.map(|f| f.path.rsplit('/').next().unwrap_or(&f.path).to_string());
                let detail = [file, first.and_then(|f| f.error.clone())].into_iter().flatten().collect::<Vec<_>>().join(": ");
                out.push(Problem {
                    kind: Kind::FailedFiles,
                    id: format!("files-{}", a.name),
                    title: format!("{failed} file{} didn't publish on {name}", if failed == 1 { "" } else { "s" }),
                    detail,
                    at: None,
                    route: Some(Route::Machine(name.clone())),
                    refs: vec![],
                });
            }
        }
        if let Some(gb) = a.disk_free_gb.filter(|gb| *gb < LOW_DISK_GB) {
            out.push(Problem {
                kind: Kind::LowDisk,
                id: format!("disk-{}", a.name),
                title: format!("{name} has {} GB free", gb as i64),
                detail: "Publishing stops when the disk fills up.".into(),
                at: None,
                route: Some(Route::Machine(name.clone())),
                refs: vec![],
            });
        }
    }
    // a machine with no Python node (every Rust one) is offline when none of its nodes is
    for m in machines(nodes).into_iter().filter(|m| m.python.is_none() && !m.online()) {
        let seen = m.nodes.iter().filter_map(|n| secs(n.last_seen_at.as_option())).max();
        let when = seen.map(|s| format!("Last seen {}.", ago(Some(s), now))).unwrap_or_else(|| "It hasn't checked in yet.".into());
        out.push(Problem {
            kind: Kind::Offline,
            id: format!("offline-{}", m.machine),
            title: format!("{} is offline", m.machine),
            detail: format!("{when} Its agents won't wake until it's back."),
            at: None,
            route: Some(Route::Machine(m.machine.clone())),
            refs: vec![],
        });
    }
    let end = |r: &pb::Run| secs(r.finished_at.as_option()).or(secs(r.started_at.as_option())).unwrap_or(0);
    let failed: Vec<&pb::Run> = runs.iter().filter(|r| r.state == pb::run::State::STATE_FAILED && end(r) > now - RUN_WINDOW).collect();
    if let Some(last) = failed.iter().copied().max_by_key(|r| end(r)) {
        let n = failed.len();
        let who = last.agent.as_option().map(|a| a.name.clone()).unwrap_or_default();
        out.push(Problem {
            kind: Kind::FailedRuns,
            id: format!("runs-{}", last.id),
            title: if n == 1 { format!("{who}'s run failed") } else { format!("{n} agent runs failed today") },
            detail: format!(
                "{}{} · {}",
                if n == 1 { String::new() } else { format!("{who}: ") },
                last.error.clone().unwrap_or_else(|| "it stopped".into()),
                ago(Some(end(last)), now)
            ),
            at: Some(end(last)),
            route: last.channel.as_option().map(|t| Route::Thread(t.id.clone())),
            // its run (failed), then its agent (RefMenuItems: "Open …")
            refs: vec![
                (format!("Open {who}'s run · failed"), format!("pointman://run/{}", last.id)),
                (format!("Open @{who}"), format!("pointman://member/{}", who.to_lowercase())),
            ],
        });
    }
    let waiting: Vec<&Machine> = keys.iter().filter(|k| k.state != pb::machine::State::STATE_APPROVED).collect();
    if !waiting.is_empty() {
        out.push(Problem {
            kind: Kind::Keys,
            id: "keys".into(),
            title: if waiting.len() == 1 {
                format!("{} is waiting for approval", waiting[0].name)
            } else {
                format!("{} machines are waiting for approval", waiting.len())
            },
            detail: "Approve in Settings › Privacy & Security once the fingerprint matches what the machine shows.".into(),
            at: None,
            route: Some(Route::Settings(KEYS_ITEM.into())),
            refs: vec![],
        });
    }
    out.sort_by_key(|p| p.kind);
    out
}

/// The badge: everything wrong now, but failed runs only if they're newer than your last look.
pub fn badge(problems: &[Problem], seen_at: i64) -> usize {
    problems.iter().filter(|p| p.kind != Kind::FailedRuns || p.at.unwrap_or(0) > seen_at).count()
}

/// Nothing wrong: one calm line.
pub fn all_good(machines: usize) -> String {
    if machines == 0 {
        return "No machines yet, so nothing to check.".into();
    }
    let who = match machines {
        1 => "The machine is".to_string(),
        2 => "Both machines are".to_string(),
        n => format!("All {n} machines are"),
    };
    format!("{who} online, and nothing failed today.")
}

// ---- nodes

/// "Python node" or "Stream node", with its version
pub fn node_title(n: &Node) -> String {
    let what = if on_stream(n) { "Stream node" } else { "Python node" };
    match &n.version {
        Some(v) => format!("{what} · v{v}"),
        None => what.into(),
    }
}

/// What a node does: what it has taken over ("pings, renders"), or for the Python node "every job" or "everything else"
pub fn node_role(n: &Node, m: &MachineNodes) -> String {
    if on_stream(n) {
        return if n.kinds.is_empty() { "no jobs yet".into() } else { n.kinds.iter().map(|k| kind_word(k)).collect::<Vec<_>>().join(", ") };
    }
    let others = m.nodes.iter().any(|o| !(o.id == n.id && o.name == n.name) && !o.kinds.is_empty());
    if others { "everything else".into() } else { "every job".into() }
}

/// a node's line under its machine: its role, or when it was last seen
pub fn node_line(n: &Node, m: &MachineNodes, now: i64) -> String {
    if n.online { node_role(n, m) } else { format!("offline · last seen {}", ago(secs(n.last_seen_at.as_option()), now)) }
}

/// A request kind as people would say it.
pub fn kind_word(kind: &str) -> String {
    match kind {
        "node_ping" => "pings".into(),
        "spawn" | "despawn" => "starting agents".into(),
        "wake" => "waking agents".into(),
        "publish" | "file" | "rescan" => "publishing files".into(),
        "sequence" => "image sequences".into(),
        "resolve_render" => "Resolve renders".into(),
        "rename_agent" => "renaming agents".into(),
        "vault" => "secrets".into(),
        k => k.replace('_', " "),
    }
}

// ---- what its agents use

/// MB as the node counts them, as "820 MB" or "4.1 GB"
pub fn size(mb: f64) -> String {
    if mb < 1000.0 { format!("{} MB", mb.round() as i64) } else { format!("{:.1} GB", mb / 1024.0) }
}

/// an agent's handle with its @, else the session's name
pub fn session_name(u: &pb::node::SessionUsage) -> String {
    if u.agent { format!("@{}", u.who) } else { u.who.clone() }
}

/// "14 processes · node 820 MB, Xcode 310 MB · scratch 4.1 GB"
pub fn session_detail(u: &pb::node::SessionUsage) -> String {
    let mut parts = vec![];
    if let Some(p) = u.procs {
        parts.push(if p == 1 { "1 process".to_string() } else { format!("{p} processes") });
    }
    if !u.top.is_empty() {
        parts.push(u.top.iter().map(|p| format!("{} {}", p.name, size(p.mb))).collect::<Vec<_>>().join(", "));
    }
    if let Some(s) = u.scratch_mb.filter(|s| *s > 0.0) {
        parts.push(format!("scratch {}{}", size(s), if u.scratch_partial { "+" } else { "" }));
    }
    parts.join(" · ")
}

/// "Agents' memory · 6.5 GB in 6 sessions"
pub fn usage_header(usage: &[pb::node::SessionUsage]) -> String {
    let total: f64 = usage.iter().map(|u| u.ram_mb.unwrap_or(0.0)).sum();
    let n = usage.len();
    format!("Agents' memory · {} in {}", size(total), if n == 1 { "1 session".to_string() } else { format!("{n} sessions") })
}

// ---- parts (ListHealth)

pub fn action_word(a: &buffa::EnumValue<pb::health::Action>) -> Option<&'static str> {
    use pb::health::Action::*;
    match a.as_known()? {
        ACTION_UPDATE => Some("update"),
        ACTION_AUTH => Some("auth"),
        ACTION_RESTART => Some("restart"),
        ACTION_CHECK => Some("check"),
        _ => None,
    }
}

/// a part's state as a word; unset (core's "unknown") is none, as BoardV1.word has it
pub fn state_word(p: &pb::health::Part) -> Option<&'static str> {
    use pb::health::part::State::*;
    match p.state.as_known()? {
        STATE_OK => Some("ok"),
        STATE_FAILING => Some("failing"),
        STATE_STOPPED => Some("stopped"),
        _ => None,
    }
}

fn needs(p: &pb::health::Part) -> Vec<&'static str> {
    p.needs.iter().filter_map(action_word).collect()
}

/// What one part on one machine needs (UpkeepModel's PartNeed).
#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    pub machine: String,
    pub part: pb::health::Part,
    pub actions: Vec<&'static str>,
}

impl Need {
    pub fn id(&self) -> String {
        format!("{}/{}", self.machine, self.part.id)
    }
    /// the one that names its fix
    pub fn action(&self) -> &'static str {
        ["auth", "update", "restart"].into_iter().find(|a| self.actions.contains(a)).or(self.actions.first().copied()).unwrap_or("")
    }
    /// "Node", or the part's own name
    pub fn title(&self) -> String {
        if self.part.kind == "node" { "Node".into() } else { self.part.name.clone().unwrap_or_else(|| self.part.id.clone()) }
    }
    /// "mac-m4 · 2.4.1 → 2.4.3"
    pub fn line(&self) -> String {
        format!("{} · {}", self.machine, part_line(&self.part, self.action()))
    }
    /// what stands in for its fix when it isn't yours to do (UpkeepRow): whose sign-in it is, or that it's failing with
    /// no fix
    pub fn mark(&self) -> Option<String> {
        match (self.action(), &self.part.person.as_option()) {
            ("auth", Some(p)) => Some(format!("@{}'s", p.name)),
            _ if self.actions.is_empty() => Some("Failing".into()),
            _ => None,
        }
    }

    // VEL-105 step 7 (dd-machines): its fix, as UpkeepRow's

    /// something a person fills in (an extension's [[credentials]]): its Add opens its form, not a job (PartNeed.isForm)
    pub fn is_form(&self) -> bool {
        self.part.kind == "credential"
    }

    /// its button's title: Add, Update, Sign in, Restart
    pub fn verb(&self) -> String {
        health_fix::verb(&self.part.kind, self.action())
    }

    /// whether you may fix it (UpkeepModel.canFix): `me` your handle, `owns` you're the workspace's owner or an admin
    pub fn can_fix(&self, me: &str, owns: bool) -> bool {
        health_fix::can_fix(&self.actions, self.part.person.as_option().map(|m| m.name.as_str()), me, owns)
    }

    /// what its fix asks core for
    pub fn fix(&self) -> Fix {
        Fix { machine: self.machine.clone(), part: self.part.id.clone(), actions: self.actions.iter().map(|a| a.to_string()).collect() }
    }

    /// its form's extension and form: `extension/rota/account` is rota's `account` (ExtensionForms.form(part:))
    pub fn form_of(&self) -> Option<(&str, &str)> {
        let bits: Vec<&str> = self.part.id.split('/').collect();
        (bits.len() == 3 && bits[0] == "extension").then(|| (bits[1], bits[2]))
    }
}

/// a part's SF Symbol by its kind (UpkeepModel.icon)
pub fn part_icon(kind: &str) -> &'static str {
    match kind {
        "node" => "cpu",
        "harness" => "terminal",
        "extension" => "puzzlepiece.extension",
        "behavior" => "sparkles",
        "profile" => "person.text.rectangle",
        "credential" => "key",
        "mcp" => "server.rack",
        _ => "shippingbox",
    }
}

/// Everything that needs something, across machines, sign-ins first (they wait on a person).
pub fn upkeep(health: &[pb::Health]) -> Vec<Need> {
    let mut out: Vec<Need> = health
        .iter()
        .flat_map(|h| {
            let machine = h.machine.as_option().map(|m| m.name.clone()).unwrap_or_default();
            h.parts
                .iter()
                .filter(|p| !p.needs.is_empty() || state_word(p) == Some("failing"))
                .map(move |p| Need { machine: machine.clone(), part: p.clone(), actions: needs(p) })
        })
        .collect();
    out.sort_by(|a, b| ((a.action() != "auth"), &a.machine, &a.part.id).cmp(&((b.action() != "auth"), &b.machine, &b.part.id)));
    out
}

/// "2.1.2 → 2.1.4", "0.4.11 → 0.4.12, then a restart", or the part's own words
pub fn part_line(p: &pb::health::Part, action: &str) -> String {
    let needs = needs(p);
    let then = if action == "update" && needs.contains(&"restart") { ", then a restart" } else { "" };
    if action == "update"
        && let (Some(v), Some(latest)) = (&p.version, &p.latest)
        && v != latest
    {
        return format!("{v} → {latest}{then}");
    }
    if let Some(why) = p.why.as_ref().filter(|w| !w.is_empty()) {
        return why.clone();
    }
    match action {
        "auth" => p.person.as_option().map(|m| format!("Needs @{} to sign in", m.name)).unwrap_or_else(|| "Needs a sign-in".into()),
        "restart" => "Needs a restart".into(),
        "" => "Not answering".into(),
        _ => "Out of date".into(),
    }
}

/// the kinds a machine's parts are listed by, in order, with their headings
pub const PART_KINDS: [(&str, &str); 6] =
    [("node", "Node"), ("harness", "Harnesses"), ("extension", "Extensions"), ("behavior", "Behaviours"), ("profile", "Agent profiles"), ("mcp", "MCP servers")];

/// A machine's parts by kind: (heading, [(part, whether it's under another)]), only kinds it has.
pub fn parts_by_kind(parts: &[pb::health::Part]) -> Vec<(&'static str, Vec<(pb::health::Part, bool)>)> {
    let mut out = vec![];
    for (kind, title) in PART_KINDS {
        let mut rows = vec![];
        for p in parts.iter().filter(|p| p.kind == kind && p.parent.is_none()) {
            rows.push((p.clone(), false));
            rows.extend(parts.iter().filter(|c| c.parent.as_deref() == Some(p.id.as_str())).map(|c| (c.clone(), true)));
        }
        if !rows.is_empty() {
            out.push((title, rows));
        }
    }
    out
}

/// a newer version held for an OK, unless it's failing
fn pending(p: &pb::health::Part) -> Option<&str> {
    if state_word(p) == Some("failing") {
        return None;
    }
    p.pending.as_deref().filter(|s| !s.is_empty())
}

/// a part's version and why (with a version waiting for an OK, its version alone)
pub fn part_detail(p: &pb::health::Part) -> Option<String> {
    let mut bits = vec![];
    if let Some(v) = &p.version {
        bits.push(v.clone());
    }
    if pending(p).is_none()
        && let Some(why) = p.why.as_ref().filter(|w| !w.is_empty())
    {
        bits.push(why.clone());
    }
    (!bits.is_empty()).then(|| bits.join(" · "))
}

/// How a part's status reads: its words and tone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    Alert,
    Warm,
    Dim,
    Done,
}

pub fn part_status(p: &pb::health::Part) -> (String, Tone) {
    if state_word(p) == Some("failing") {
        return ("Failing".into(), Tone::Alert);
    }
    if let Some(first) = needs(p).first() {
        let w = match *first {
            "update" => "Update",
            "auth" => "Sign in",
            _ => "Restart",
        };
        return (w.into(), Tone::Warm);
    }
    if let Some(v) = pending(p) {
        return (format!("{v} waits for OK"), Tone::Warm);
    }
    match state_word(p) {
        Some("stopped") => ("Stopped".into(), Tone::Dim),
        _ => ("OK".into(), Tone::Done),
    }
}

// ---- permission rules

/// the five lists in the order they're shown, with what each is called
pub const LISTS: [(pb::PermissionList, &str); 5] = [
    (pb::PermissionList::PERMISSION_LIST_ALLOW, "Allow"),
    (pb::PermissionList::PERMISSION_LIST_ASK, "Ask first"),
    (pb::PermissionList::PERMISSION_LIST_DENY, "Deny"),
    (pb::PermissionList::PERMISSION_LIST_AUTO_MODE_ALLOW, "Auto mode: allow"),
    (pb::PermissionList::PERMISSION_LIST_AUTO_MODE_ENVIRONMENT, "Auto mode: trusted"),
];

/// what a rule says, as shown: "$defaults" is Claude Code's own list kept in place
pub fn rule_shown(rule: &str) -> String {
    if rule == "$defaults" { "Claude Code's built-in rules".into() } else { rule.into() }
}

/// each list's title and rules, in order; an empty list stays (it says None)
pub fn rule_lists(r: &pb::ListPermissionRulesResponse) -> Vec<(&'static str, Vec<String>)> {
    LISTS.iter().map(|(list, title)| (*title, r.permission_rules.iter().filter(|x| x.list == *list).map(|x| x.rule.clone()).collect())).collect()
}

/// a machine's rules' footer, or why there are none; None while they're read
pub fn rules_words(machine: &str, r: Option<&Rules>) -> Option<String> {
    Some(match r? {
        Rules::Lists(l) => format!("From {} on {machine}. Agents ask for more with a card in their channel.", l.file),
        Rules::NotShared => format!("{machine}'s node doesn't share its permission rules yet."),
        Rules::TimedOut => format!("{machine} didn't answer in time: try again in a moment."),
        Rules::Failed(e) => format!("Couldn't read {machine}'s rules: {e}"),
    })
}

// ---- new agents

/// Arrivals only (joined, spawned), newest first, at most eight.
pub fn arrivals(all: &[pb::TelemetryEvent]) -> Vec<pb::TelemetryEvent> {
    use pb::telemetry_event::What;
    let mut out: Vec<_> = all.iter().filter(|e| e.what == What::WHAT_JOINED || e.what == What::WHAT_SPAWNED).cloned().collect();
    out.sort_by_key(|e| std::cmp::Reverse(secs(e.at.as_option()).unwrap_or(0)));
    out.truncate(8);
    out
}

fn on_its_own(e: &pb::TelemetryEvent) -> bool {
    e.what == pb::telemetry_event::What::WHAT_JOINED && e.how.as_deref() == Some("session")
}

/// "@scene was spawned", "@airlane joined on its own"
pub fn agent_headline(e: &pb::TelemetryEvent) -> String {
    use pb::telemetry_event::What;
    match e.what.as_known() {
        Some(What::WHAT_RENAMED) => format!("@{} is now @{}", e.old.as_deref().unwrap_or("?"), e.agent),
        Some(What::WHAT_SPAWNED) => format!("@{} was spawned", e.agent),
        Some(What::WHAT_DESPAWNED) => format!("@{} was despawned", e.agent),
        _ if on_its_own(e) => format!("@{} joined on its own", e.agent),
        _ => format!("@{} joined", e.agent),
    }
}

/// "by @gtm · /spawn · mac-m4 · ~/Documents/x"; one that joined on its own, just where
pub fn agent_detail(e: &pb::TelemetryEvent) -> String {
    let own = on_its_own(e);
    let by = if own { None } else { e.by.as_ref().filter(|b| **b != e.agent).map(|b| format!("by @{b}")) };
    let how = if own { None } else { e.how.as_ref().map(|h| if h.starts_with('/') { h.clone() } else { format!("/{h}") }) };
    let machine = e.machine.as_option().map(|m| m.name.clone());
    [by, how, machine, e.folder.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// "19:06" today, "Fri 19:06" another day, in this Mac's zone
pub fn event_time(at: i64, now: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    let (Ok(t), Ok(n)) = (jiff::Timestamp::from_second(at), jiff::Timestamp::from_second(now)) else { return String::new() };
    let (t, n) = (t.to_zoned(zone.clone()), n.to_zoned(zone));
    if t.date() == n.date() { t.strftime("%H:%M").to_string() } else { t.strftime("%a %H:%M").to_string() }
}
