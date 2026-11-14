//! Keep awake (MB-782; Swift's Support/KeepAwake.swift and Settings/KeepAwakeViews.swift): what a machine's node.toml
//! says about staying awake (`Node.settings.keep_awake`, as the node last reported it), what the node does about it now
//! (`Node.awake`), the words for both, and the writes. A change names only the path it changes (`keepAwake.mode`) and
//! goes with the `settings_version` read (`UpdateNodeSettings`): core refuses one made from an older copy (409).
//!
//! Plain values and words, with no UI and no core in them, so they're tested from tables as Swift's are.

use buffa::Enumeration as _;
use serde_json::{Value, json};

use crate::{Node, pb};

pub use pb::keep_awake::Mode;

/// The modes in the order the page lists them, which is also what 1–4 pick on the Mac.
pub const MODES: [Mode; 4] = [Mode::MODE_OFF, Mode::MODE_WORKING, Mode::MODE_ALWAYS, Mode::MODE_SCHEDULE];
/// Working mode's "and after work ends for" choices, in seconds.
pub const LINGERS: [i64; 4] = [300, 600, 1800, 3600];
/// "but let it sleep below" choices, in percent.
pub const BELOWS: [u32; 4] = [10, 20, 30, 50];
pub const DEFAULT_LINGER: i64 = 600;
pub const DEFAULT_STOP_BELOW: u32 = 20;

/// The node.toml word and the page's id part: `machines.mode.working`.
pub fn mode_word(m: Mode) -> &'static str {
    match m {
        Mode::MODE_WORKING => "working",
        Mode::MODE_ALWAYS => "always",
        Mode::MODE_SCHEDULE => "schedule",
        _ => "off",
    }
}

pub fn mode_title(m: Mode) -> &'static str {
    match m {
        Mode::MODE_WORKING => "While agents work",
        Mode::MODE_ALWAYS => "Always",
        Mode::MODE_SCHEDULE => "On a schedule",
        _ => "Off",
    }
}

/// One line of what a mode does; `linger` for "and 10 min after", `os` as `os_name` says it.
pub fn blurb(m: Mode, linger: i64, os: &str) -> String {
    match m {
        Mode::MODE_WORKING => format!("During runs, jobs, calls and terminals in use, and {} after.", duration(linger)),
        Mode::MODE_ALWAYS => "While Pointman's node runs.".into(),
        Mode::MODE_SCHEDULE => "In the times you set.".into(),
        _ => format!("It sleeps as {os} decides."),
    }
}

/// A time schedule mode keeps the machine awake, in its own time (Swift's `AwakeWindow`): the days it starts on, 1
/// (Monday) to 7 (Sunday) as the proto's Weekday, from and to as "08:00". One that ends before it starts goes on past
/// midnight; "24:00" is midnight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub days: Vec<u8>,
    pub from: String,
    pub to: String,
}

const WEEKDAYS: [&str; 7] = ["WEEKDAY_MON", "WEEKDAY_TUE", "WEEKDAY_WED", "WEEKDAY_THU", "WEEKDAY_FRI", "WEEKDAY_SAT", "WEEKDAY_SUN"];
/// The days as the time's editor says them, Monday first (Swift's day buttons' VoiceOver labels).
pub const DAY_NAMES: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

impl Default for Window {
    /// A new time as "Add a time…" starts it: Mon–Fri 08:00 to 23:00.
    fn default() -> Window {
        Window { days: vec![1, 2, 3, 4, 5], from: "08:00".into(), to: "23:00".into() }
    }
}

impl Window {
    /// Its days in order, each once, Monday to Sunday only.
    fn days_sorted(&self) -> Vec<u8> {
        let mut d: Vec<u8> = self.days.iter().copied().filter(|d| (1..=7).contains(d)).collect();
        d.sort();
        d.dedup();
        d
    }

    /// "Mon–Fri", "Mon, Wed", "Every day": runs of three or more days are ranges (Swift's `daysWords`).
    pub fn days_words(&self) -> String {
        let short = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let d = self.days_sorted();
        if d.len() == 7 {
            return "Every day".into();
        }
        if d.is_empty() {
            return "No days".into();
        }
        let mut parts = vec![];
        let mut i = 0;
        while i < d.len() {
            let mut j = i;
            while j + 1 < d.len() && d[j + 1] == d[j] + 1 {
                j += 1;
            }
            if j - i >= 2 {
                parts.push(format!("{}–{}", short[d[i] as usize - 1], short[d[j] as usize - 1]));
            } else {
                parts.extend((i..=j).map(|k| short[d[k] as usize - 1].to_string()));
            }
            i = j + 1;
        }
        parts.join(", ")
    }

    /// "Mon–Fri 08:00 to 23:00" (Swift's `words`).
    pub fn words(&self) -> String {
        format!("{} {} to {}", self.days_words(), self.from, self.to)
    }

    /// A day turned on or off, the days kept in order (Swift's editor's `toggle`).
    pub fn toggle(&mut self, day: u8) {
        match self.days.iter().position(|d| *d == day) {
            Some(i) => {
                self.days.remove(i);
            }
            None => self.days.push(day),
        }
        self.days.sort();
    }

    /// As the API's JSON: `{"days": ["WEEKDAY_MON"], "from": "08:00", "to": "23:00"}`.
    fn json(&self) -> Value {
        let days: Vec<&str> = self.days_sorted().iter().map(|d| WEEKDAYS[*d as usize - 1]).collect();
        json!({"days": days, "from": self.from, "to": self.to})
    }
}

/// "08:00" as minutes into the day ("24:00" is 1440); None when it isn't a time.
fn minutes(at: &str) -> Option<i32> {
    let (h, m) = at.trim().split_once(':')?;
    let (h, m): (i32, i32) = (h.parse().ok()?, m.parse().ok()?);
    (((0..=23).contains(&h) && (0..=59).contains(&m)) || (h, m) == (24, 0)).then_some(h * 60 + m)
}

/// A time a quarter of an hour on (`by` 1) or back (-1), onto the quarter, round the clock: 08:00 → 08:15, 08:07 →
/// 08:15 on or 08:00 back, 23:45 → 00:00. ←→ on the editor's From and To.
pub fn step(at: &str, by: i32) -> String {
    let m = minutes(at).unwrap_or(0);
    let next = if by > 0 { (m / 15 + 1) * 15 } else if m % 15 == 0 { m - 15 } else { m / 15 * 15 };
    let n = next.rem_euclid(1440);
    format!("{:02}:{:02}", n / 60, n % 60)
}

/// A time as it was typed (VoiceOver's value): "8:30" or "08:30" as "08:30"; `to` takes "24:00" too. None: not one.
pub fn typed_time(s: &str, to: bool) -> Option<String> {
    let m = minutes(s)?;
    (m < 1440 || to).then(|| format!("{:02}:{:02}", m / 60, m % 60))
}

/// Its times, as the node last reported them.
pub fn windows(k: &pb::KeepAwake) -> Vec<Window> {
    k.windows
        .iter()
        .map(|w| Window {
            days: w.days.iter().filter_map(|d| d.as_known()).map(|d| d as i32).filter(|d| (1..=7).contains(d)).map(|d| d as u8).collect(),
            from: w.from.clone(),
            to: w.to.clone(),
        })
        .collect()
}

/// `[keep_awake.session]` as a change makes it: keep awake (or let it sleep) until a time, or until it's turned off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub awake: bool,
    /// unix seconds; None: until it's turned off
    pub until: Option<i64>,
    /// who started it, a handle
    pub by: Option<String>,
}

/// One of a machine's keep-awake controls changed: what to send, and nothing else (Swift's `AwakeEdit`).
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Mode(Mode),
    /// seconds
    Linger(i64),
    OnBattery(bool),
    StopBelow(u32),
    Display(bool),
    /// None: the session ends
    Session(Option<Session>),
    /// schedule mode's times, all of them: one added, changed or removed (Swift's `.windows`; none: taken off)
    Windows(Vec<Window>),
}

impl Edit {
    /// node.toml's path, as the page names the setting being saved
    pub fn path(&self) -> &'static str {
        match self {
            Edit::Mode(_) => "keep_awake.mode",
            Edit::Linger(_) => "keep_awake.linger",
            Edit::OnBattery(_) => "keep_awake.on_battery",
            Edit::StopBelow(_) => "keep_awake.stop_below_percent",
            Edit::Display(_) => "keep_awake.display",
            Edit::Session(_) => "keep_awake.session",
            Edit::Windows(_) => "keep_awake.windows",
        }
    }

    /// the path as a field mask in the API's JSON: `keepAwake.onBattery`
    pub fn mask(&self) -> String {
        self.path().split('.').map(camel).collect::<Vec<_>>().join(".")
    }

    /// The `[keep_awake]` field it changes, as the API's JSON: its key and value (None: taken off, as a session ended).
    pub fn field(&self) -> (String, Option<Value>) {
        let key = camel(self.path().rsplit('.').next().unwrap_or_default());
        let v = match self {
            Edit::Mode(m) => Some(json!(m.proto_name())),
            Edit::Linger(s) => Some(json!(format!("{s}s"))),
            Edit::OnBattery(b) | Edit::Display(b) => Some(json!(b)),
            Edit::StopBelow(p) => Some(json!(p)),
            Edit::Session(None) => None,
            Edit::Session(Some(s)) => {
                let mut o = json!({"awake": s.awake});
                if let Some(t) = s.until {
                    o["until"] = json!(rfc3339(t));
                }
                if let Some(b) = &s.by {
                    o["by"] = json!({"name": b.trim_start_matches('@')});
                }
                Some(o)
            }
            // Swift sends none for an empty list: the mask names it, so core takes them all off
            Edit::Windows(w) if w.is_empty() => None,
            Edit::Windows(w) => Some(Value::Array(w.iter().map(Window::json).collect())),
        };
        (key, v)
    }

    /// `UpdateNodeSettings`' `settings`: `{"keepAwake": {"mode": "MODE_WORKING"}}` (`{"keepAwake": {}}` takes it off)
    pub fn settings(&self) -> Value {
        let (k, v) = self.field();
        let mut keep = json!({});
        if let Some(v) = v {
            keep[k] = v;
        }
        json!({"keepAwake": keep})
    }

    /// The node as it shows while the change is out: its settings with this one made.
    pub fn applied(&self, node: &Node) -> Node {
        let mut n = serde_json::to_value(node).unwrap_or_default();
        let (k, v) = self.field();
        if !n["settings"].is_object() {
            n["settings"] = json!({});
        }
        if !n["settings"]["keepAwake"].is_object() {
            n["settings"]["keepAwake"] = json!({});
        }
        let keep = n["settings"]["keepAwake"].as_object_mut().unwrap();
        match v {
            Some(v) => {
                keep.insert(k, v);
            }
            None => {
                keep.remove(&k);
            }
        }
        serde_json::from_value(n).unwrap_or_else(|_| node.clone())
    }
}

fn camel(part: &str) -> String {
    let mut out = String::new();
    for (i, w) in part.split('_').enumerate() {
        if i == 0 {
            out += w;
        } else {
            let mut c = w.chars();
            if let Some(f) = c.next() {
                out.extend(f.to_uppercase());
                out += c.as_str();
            }
        }
    }
    out
}

/// Where a machine's last keep-awake change has got to (Swift's `AwakeEditor.Phase`).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Idle,
    /// out to core: the path being saved
    Saving(String),
    /// core sent the node its job, which waits for it (offline) or hasn't been answered yet
    Queued,
    /// core or the node turned it down: under the row that changed, in its words
    Failed { path: String, message: String },
    /// node.toml changed on the machine meanwhile: what it has now shows, the change wasn't saved
    Conflict,
    /// the machine's node.toml doesn't read, so nothing changed: the node's why
    Unreadable(String),
    /// its node is too old to take a settings change
    TooOld,
}

/// Core's refusal of a settings change, by its status and words, as the page says it (Swift's `BoardV1.refusal`).
pub fn refusal(status: u16, message: &str) -> Phase {
    if status == 409 {
        return Phase::Conflict;
    }
    if status == 422 {
        if message.contains("too old") {
            return Phase::TooOld;
        }
        if message.starts_with("node.toml doesn't read") {
            let why = message.split_once("nothing was changed: ").map(|(_, w)| w).unwrap_or(message);
            return Phase::Unreadable(why.to_string());
        }
    }
    Phase::Failed { path: String::new(), message: message.to_string() }
}

/// A refusal's words under its row: core's own only where they say what to do (Swift's `AwakeFailureWords`).
pub fn failure_words(path: &str, message: &str) -> String {
    let label = match path {
        "keep_awake.stop_below_percent" => ("The battery level", "%"),
        "keep_awake.on_battery" => ("On battery too", ""),
        "keep_awake.display" => ("Keep the display on", ""),
        _ => return "Couldn't change that setting.".into(),
    };
    let words: Vec<&str> = message.split(' ').collect();
    for (key, tail) in [("most", "or less"), ("least", "or more")] {
        if let Some(i) = words.iter().position(|w| *w == key)
            && i > 0
            && words[i - 1] == "at"
            && words.get(i + 1).is_some_and(|n| n.parse::<i64>().is_ok())
        {
            return format!("{} must be {}{} {tail}.", label.0, words[i + 1], label.1);
        }
    }
    format!("Couldn't change “{}”.", label.0)
}

// ---- reading a node

/// Its `[keep_awake]` as the node last reported it (empty: the node's defaults).
pub fn settings(n: &Node) -> pb::KeepAwake {
    n.settings.as_option().and_then(|s| s.keep_awake.as_option()).cloned().unwrap_or_default()
}

pub fn shown_mode(k: &pb::KeepAwake) -> Mode {
    k.mode.and_then(|m| m.as_known()).filter(|m| *m != Mode::MODE_UNSPECIFIED).unwrap_or(Mode::MODE_OFF)
}

/// seconds
pub fn shown_linger(k: &pb::KeepAwake) -> i64 {
    k.linger.as_option().map(|d| d.seconds).unwrap_or(DEFAULT_LINGER)
}

pub fn shown_stop_below(k: &pb::KeepAwake) -> u32 {
    k.stop_below_percent.unwrap_or(DEFAULT_STOP_BELOW)
}

pub fn session(k: &pb::KeepAwake) -> Option<Session> {
    let s = k.session.as_option()?;
    Some(Session {
        awake: s.awake,
        until: s.until.as_option().map(|t| t.seconds),
        by: s.by.as_option().map(|m| m.name.clone()).filter(|n| !n.is_empty()),
    })
}

/// A stream node that lists the jobs it takes and has none for settings: too old to change them from here.
pub fn too_old(n: &Node) -> bool {
    !n.kinds.is_empty() && !n.kinds.iter().any(|k| k == "node.settings.update")
}

/// Whether the page can change it: its node reports settings, and isn't too old.
pub fn supported(n: &Node, phase: &Phase) -> bool {
    *phase != Phase::TooOld && (n.settings.is_set() || n.settings_version.is_some())
}

/// Who may change a machine's settings: the person who approved its key, and the workspace's owners. Core checks it
/// again.
pub fn can_change(me: &str, approved_by: Option<&str>, owner: bool) -> bool {
    owner || approved_by.is_some_and(|a| !me.is_empty() && a.trim_start_matches('@') == me.trim_start_matches('@'))
}

/// The footer where it's read-only.
pub fn read_only_words(approved_by: Option<&str>) -> String {
    match approved_by.filter(|a| !a.is_empty()) {
        Some(a) => format!(
            "Only @{}, who approved this machine, and the workspace's owners can change this.",
            a.trim_start_matches('@')
        ),
        None => "Only the workspace's owners can change this.".into(),
    }
}

// ---- words

/// The OS a node reports (Node.platform) as a person says it.
pub fn os_name(platform: Option<&str>) -> &'static str {
    let p = platform.unwrap_or_default().to_lowercase();
    if p.contains("darwin") || p.contains("mac") {
        "macOS"
    } else if p.contains("linux") || p.contains("nix") {
        "Linux"
    } else if p.contains("win") {
        "Windows"
    } else {
        "the system"
    }
}

/// "10 min", "1 h", "1 h 30 min"
pub fn duration(secs: i64) -> String {
    let m = (secs as f64 / 60.).round() as i64;
    if m < 60 {
        format!("{m} min")
    } else if m % 60 == 0 {
        format!("{} h", m / 60)
    } else {
        format!("{} h {} min", m / 60, m % 60)
    }
}

/// 24-hour time of day, `offset` seconds east of UTC.
pub fn clock(t: i64, offset: i64) -> String {
    let s = (t + offset).rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, (s % 3600) / 60)
}

/// "09:00", or "Mon 09:00" when it's not today.
pub fn when(t: i64, now: i64, offset: i64) -> String {
    let day = |x: i64| (x + offset).div_euclid(86_400);
    if day(t) == day(now) {
        return clock(t, offset);
    }
    // 1 Jan 1970 was a Thursday
    let names = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    format!("{} {}", names[day(t).rem_euclid(7) as usize], clock(t, offset))
}

/// What the machine is doing, in one line: "Kept awake · 2 agent runs", "Kept awake until 09:00", "Not now: on
/// battery", "Asleep is allowed until 10:00", "Sleeps as usual".
pub fn status(n: &Node, now: i64, offset: i64) -> String {
    let k = settings(n);
    let session = session(&k);
    let Some(s) = n.awake.as_option() else { return "Sleeps as usual".into() };
    if let Some(b) = s.blocked.as_deref().filter(|b| !b.is_empty()) {
        return format!("Not now: {b}");
    }
    let s_until = s.until.as_option().map(|t| t.seconds);
    if s.holding {
        if let Some(se) = session.as_ref().filter(|se| se.awake) {
            return match se.until.or(s_until) {
                Some(u) => format!("Kept awake until {}", when(u, now, offset)),
                None => "Kept awake until you turn it off".into(),
            };
        }
        if let Some(u) = s_until {
            let t = when(u, now, offset);
            return match s.mode.as_known() {
                Some(Mode::MODE_WORKING) => format!("Kept awake until {t} · after the last work here"),
                Some(Mode::MODE_SCHEDULE) => format!("Kept awake on a schedule until {t}"),
                _ => format!("Kept awake until {t}"),
            };
        }
        return if s.why.is_empty() { "Kept awake".into() } else { format!("Kept awake · {}", s.why) };
    }
    if let Some(se) = session.as_ref().filter(|se| !se.awake) {
        return match se.until.or(s_until) {
            Some(u) => format!("Asleep is allowed until {}", when(u, now, offset)),
            None => "Asleep is allowed until you turn it back on".into(),
        };
    }
    if s.mode.as_known() == Some(Mode::MODE_SCHEDULE)
        && let Some(u) = s_until
    {
        return format!("Sleeps as usual · its schedule starts again {}", when(u, now, offset));
    }
    "Sleeps as usual".into()
}

/// "@shipwright: releasing"; "@james" without a why
fn by(who: &str, why: Option<&str>) -> String {
    let who = format!("@{}", who.trim_start_matches('@'));
    match why.filter(|w| !w.is_empty()) {
        Some(w) => format!("{who}: {w}"),
        None => who,
    }
}

/// The line under the status: who started a session and why, who else holds it: "@james: rendering · also held by
/// Amphetamine".
pub fn detail(n: &Node) -> Option<String> {
    let k = settings(n);
    let mut parts = vec![];
    if let Some(s) = k.session.as_option()
        && let Some(who) = s.by.as_option().map(|m| m.name.as_str()).filter(|w| !w.is_empty())
    {
        parts.push(by(who, s.why.as_deref()));
    }
    if let Some(a) = n.awake.as_option().filter(|a| !a.others.is_empty()) {
        parts.push(format!("also held by {}", a.others.join(", ")));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// A session's row: "Until 09:00", "Until you turn it off", "Asleep allowed until 10:00".
pub fn session_title(s: &Session, now: i64, offset: i64) -> String {
    match s.until {
        Some(u) => format!("{}{}", if s.awake { "Until " } else { "Asleep allowed until " }, when(u, now, offset)),
        None if s.awake => "Until you turn it off".into(),
        None => "Asleep allowed until you turn it back on".into(),
    }
}

/// Under a session's title: who started it ("Started by you"), and why.
pub fn session_note(n: &Node, me: &str) -> Option<String> {
    let k = settings(n);
    let s = k.session.as_option()?;
    let who = s.by.as_option().map(|m| m.name.clone()).filter(|w| !w.is_empty())?;
    if who.trim_start_matches('@') == me.trim_start_matches('@') {
        return Some(s.why.clone().filter(|w| !w.is_empty()).unwrap_or_else(|| "Started by you".into()));
    }
    Some(by(&who, s.why.as_deref()))
}

/// "2026-11-07T23:10:00Z"
pub fn rfc3339(t: i64) -> String {
    let (days, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // civil from days (Howard Hinnant's)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, (s % 3600) / 60, s % 60)
}

/// The machine a node is on, by name (its own name for a node with no machine).
pub fn machine_name(n: &Node) -> String {
    n.machine.as_option().map(|m| m.name.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| n.name.clone())
}

/// The node a machine's settings are read from: an online one first (a machine runs one node; a second is a leftover).
pub fn settings_node<'a>(nodes: &'a [Node], machine: &str) -> Option<&'a Node> {
    let on: Vec<&Node> = nodes.iter().filter(|n| machine_name(n) == machine).collect();
    on.iter().find(|n| n.online && (n.settings.is_set() || n.awake.is_set())).or_else(|| on.iter().find(|n| n.online)).or(on.first()).copied()
}

/// The machines the nodes are on, by name: online ones first, then by name (Swift's `model.machines`).
pub fn machines(nodes: &[Node]) -> Vec<String> {
    let mut names: Vec<(bool, String)> = vec![];
    for n in nodes {
        let m = machine_name(n);
        match names.iter_mut().find(|(_, x)| *x == m) {
            Some(e) => e.0 |= n.online,
            None => names.push((n.online, m)),
        }
    }
    names.sort_by_key(|(on, m)| (!*on, m.to_lowercase()));
    names.into_iter().map(|(_, m)| m).collect()
}

/// Who approved a machine's key, by its name (`ListMachines`' `approved_by`).
pub fn approver(keys: &[pb::Machine], machine: &str) -> Option<String> {
    keys.iter()
        .find(|k| k.name == machine)
        .and_then(|k| k.approved_by.as_option())
        .map(|m| m.name.clone())
        .filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(v: Value) -> Node {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn an_edit_names_its_path_and_mask_and_sends_only_its_field() {
        let e = Edit::Mode(Mode::MODE_WORKING);
        assert_eq!((e.path(), e.mask()), ("keep_awake.mode", "keepAwake.mode".to_string()));
        assert_eq!(e.settings(), json!({"keepAwake": {"mode": "MODE_WORKING"}}));
        assert_eq!(Edit::OnBattery(true).mask(), "keepAwake.onBattery");
        assert_eq!(Edit::StopBelow(30).mask(), "keepAwake.stopBelowPercent");
        assert_eq!(Edit::Linger(1800).settings(), json!({"keepAwake": {"linger": "1800s"}}));
        // a session ended: named in the mask, left out of the settings
        assert_eq!(Edit::Session(None).settings(), json!({"keepAwake": {}}));
        let s = Edit::Session(Some(Session { awake: false, until: Some(1_762_560_000), by: Some("james".into()) }));
        assert_eq!(s.settings(), json!({"keepAwake": {"session": {"awake": false, "until": "2025-11-08T00:00:00Z", "by": {"name": "james"}}}}));
    }

    #[test]
    fn applied_shows_the_change_and_keeps_the_rest() {
        let n = node(json!({"id": "node_1", "name": "air", "settings": {"keepAwake": {"mode": "MODE_OFF", "onBattery": true}}, "settingsVersion": "v1"}));
        let w = Edit::Mode(Mode::MODE_SCHEDULE).applied(&n);
        assert_eq!(shown_mode(&settings(&w)), Mode::MODE_SCHEDULE);
        assert_eq!(settings(&w).on_battery, Some(true));
        let s = Edit::Session(Some(Session { awake: true, until: None, by: Some("james".into()) })).applied(&w);
        assert_eq!(session(&settings(&s)), Some(Session { awake: true, until: None, by: Some("james".into()) }));
        assert_eq!(session(&settings(&Edit::Session(None).applied(&s))), None);
        // a node that reported none: shown all the same
        let bare = node(json!({"id": "node_2", "name": "nixos"}));
        assert_eq!(shown_mode(&settings(&Edit::Mode(Mode::MODE_ALWAYS).applied(&bare))), Mode::MODE_ALWAYS);
    }

    #[test]
    fn refusals_in_the_pages_words() {
        assert_eq!(refusal(409, "settings_version is stale"), Phase::Conflict);
        assert_eq!(refusal(422, "its node is too old for this"), Phase::TooOld);
        assert_eq!(
            refusal(422, "node.toml doesn't read, so nothing was changed: line 3: expected `=`"),
            Phase::Unreadable("line 3: expected `=`".into())
        );
        assert_eq!(refusal(403, "not yours"), Phase::Failed { path: String::new(), message: "not yours".into() });
        assert_eq!(failure_words("keep_awake.stop_below_percent", "stop_below_percent must be at most 100"), "The battery level must be 100% or less.");
        assert_eq!(failure_words("keep_awake.display", "nope"), "Couldn't change “Keep the display on”.");
        assert_eq!(failure_words("keep_awake.mode", "anything"), "Couldn't change that setting.");
    }

    #[test]
    fn the_status_line_as_swifts_words() {
        let now = 1_762_556_400; // 2025-11-07T23:00:00Z, a Friday
        let n = |v: Value| node(v);
        assert_eq!(status(&n(json!({"id": "a", "name": "a"})), now, 0), "Sleeps as usual");
        assert_eq!(status(&n(json!({"id": "a", "name": "a", "awake": {"holding": true, "why": "2 agent runs"}})), now, 0), "Kept awake · 2 agent runs");
        assert_eq!(status(&n(json!({"id": "a", "name": "a", "awake": {"holding": true, "blocked": "on battery"}})), now, 0), "Not now: on battery");
        let session = json!({"keepAwake": {"session": {"awake": true, "until": "2025-11-07T23:30:00Z"}}});
        assert_eq!(status(&n(json!({"id": "a", "name": "a", "settings": session, "awake": {"holding": true}})), now, 0), "Kept awake until 23:30");
        assert_eq!(status(&n(json!({"id": "a", "name": "a", "settings": session, "awake": {"holding": true}})), now, 1800), "Kept awake until Sat 00:00", "another day where you are");
        let sleep = json!({"keepAwake": {"session": {"awake": false}}});
        assert_eq!(status(&n(json!({"id": "a", "name": "a", "settings": sleep, "awake": {"holding": false}})), now, 0), "Asleep is allowed until you turn it back on");
        assert_eq!(duration(600), "10 min");
        assert_eq!(duration(5400), "1 h 30 min");
        assert_eq!(duration(3600), "1 h");
    }

    #[test]
    fn who_changes_it() {
        assert!(can_change("james", Some("james"), false));
        assert!(can_change("ada", Some("james"), true), "an owner");
        assert!(!can_change("ada", Some("james"), false));
        assert!(!can_change("ada", None, false));
        assert_eq!(read_only_words(Some("james")), "Only @james, who approved this machine, and the workspace's owners can change this.");
        assert_eq!(read_only_words(None), "Only the workspace's owners can change this.");
    }

    // ---- VEL-105 step 5a, dd-awake: schedule mode's times

    #[test]
    fn a_times_words_as_swifts() {
        let w = |days: &[u8]| Window { days: days.to_vec(), from: "08:00".into(), to: "23:00".into() };
        assert_eq!(Window::default().words(), "Mon–Fri 08:00 to 23:00", "Add a time…'s");
        assert_eq!(w(&[1, 3]).days_words(), "Mon, Wed");
        assert_eq!(w(&[6, 7, 1, 2]).days_words(), "Mon, Tue, Sat, Sun", "two in a row aren't a range");
        assert_eq!(w(&[3, 4, 5, 7]).days_words(), "Wed–Fri, Sun");
        assert_eq!(w(&[1, 2, 3, 4, 5, 6, 7]).days_words(), "Every day");
        assert_eq!(w(&[]).days_words(), "No days");
        let mut t = w(&[1, 5]);
        t.toggle(3);
        assert_eq!(t.days, [1, 3, 5], "in order");
        t.toggle(1);
        assert_eq!(t.days, [3, 5]);
    }

    #[test]
    fn from_and_to_step_a_quarter_of_an_hour_round_the_clock() {
        assert_eq!((step("08:00", 1), step("08:00", -1)), ("08:15".to_string(), "07:45".to_string()));
        assert_eq!((step("08:07", 1), step("08:07", -1)), ("08:15".to_string(), "08:00".to_string()), "onto the quarter");
        assert_eq!((step("23:45", 1), step("00:00", -1)), ("00:00".to_string(), "23:45".to_string()));
        assert_eq!((step("24:00", 1), step("24:00", -1)), ("00:15".to_string(), "23:45".to_string()), "midnight as core writes it");
        assert_eq!(typed_time("8:30", false).as_deref(), Some("08:30"));
        assert_eq!(typed_time("24:00", true).as_deref(), Some("24:00"), "To may end at midnight");
        assert_eq!(typed_time("24:00", false), None, "From may not");
        assert_eq!(typed_time("25:00", true), None);
        assert_eq!(typed_time("eight", false), None);
    }

    #[test]
    fn the_times_go_whole_with_their_mask_and_none_takes_them_off() {
        let one = Window { days: vec![5, 1, 2, 1], from: "08:00".into(), to: "23:00".into() };
        let e = Edit::Windows(vec![one.clone(), Window { days: vec![6, 7], from: "22:00".into(), to: "02:00".into() }]);
        assert_eq!((e.path(), e.mask()), ("keep_awake.windows", "keepAwake.windows".to_string()));
        assert_eq!(e.settings(), json!({"keepAwake": {"windows": [
            {"days": ["WEEKDAY_MON", "WEEKDAY_TUE", "WEEKDAY_FRI"], "from": "08:00", "to": "23:00"},
            {"days": ["WEEKDAY_SAT", "WEEKDAY_SUN"], "from": "22:00", "to": "02:00"},
        ]}}), "days in order, each once");
        assert_eq!(Edit::Windows(vec![]).settings(), json!({"keepAwake": {}}), "the last one removed: named in the mask only");
        // shown at once, read back as the node reports them
        let n = node(json!({"id": "node_1", "name": "air", "settings": {"keepAwake": {"mode": "MODE_SCHEDULE"}}, "settingsVersion": "v1"}));
        let made = e.applied(&n);
        let back = windows(&settings(&made));
        assert_eq!(back.len(), 2);
        assert_eq!(back[0], Window { days: vec![1, 2, 5], ..one });
        assert_eq!(back[1].words(), "Sat, Sun 22:00 to 02:00");
        assert_eq!(shown_mode(&settings(&made)), Mode::MODE_SCHEDULE, "the rest kept");
        assert!(windows(&settings(&Edit::Windows(vec![]).applied(&made))).is_empty());
    }
}

// ---- the fixture's

/// The fixture's keep-awake writes: the nodes as changed here, how core answers, and what's been asked of it.
#[derive(Debug, Default)]
pub struct AwakeFixture {
    /// the nodes as changed here; None until the first change (then the fixture's own, changed)
    pub nodes: Option<Vec<Node>>,
    /// set: core turns down every change from now on, with this status and these words (409: the file changed)
    pub answer: Option<(u16, String)>,
    /// core sends the node its job and the node hasn't answered: the change shows, "Waits for…"
    pub queue: bool,
    /// what's been asked of core, in order: `UpdateNodeSettings air keepAwake.mode {"keepAwake":{"mode":"MODE_WORKING"}} version=v1`
    pub acts: Vec<String>,
    /// each machine's last change, as the page shows it
    pub phases: std::collections::HashMap<String, Phase>,
    /// changes core turned down, put back at the app's next look: the machine, the node before and as the change
    /// made it, and what core said
    turned_down: Vec<(String, Node, Node, Phase)>,
}

impl AwakeFixture {
    /// A change to a machine's `[keep_awake]`, as the fixture's core takes it.
    pub fn write(&mut self, own: impl FnOnce() -> Vec<Node>, machine: &str, edit: Edit) -> Result<(), String> {
        let nodes = self.nodes.get_or_insert_with(own);
        let Some(was) = settings_node(nodes, machine).cloned() else { return Err("This machine isn't known yet.".into()) };
        let version = was.settings_version.clone().unwrap_or_default();
        self.acts.push(format!("UpdateNodeSettings {machine} {} {} version={version}", edit.mask(), edit.settings()));
        let mut made = edit.applied(&was);
        let phase = match &self.answer {
            Some((status, words)) => {
                self.turned_down.push((machine.to_string(), was.clone(), made.clone(), with_path(refusal(*status, words), &edit)));
                Phase::Saving(edit.path().into())
            }
            None if self.queue => Phase::Queued,
            None => {
                // the node wrote it: a new version, and what it does now follows the mode
                let n: u64 = version.trim_start_matches('v').parse().unwrap_or(0);
                made.settings_version = Some(format!("v{}", n + 1));
                if let Edit::Mode(m) = edit {
                    let mut a = made.awake.as_option().cloned().unwrap_or_default();
                    a.mode = m.into();
                    made.awake = a.into();
                }
                Phase::Idle
            }
        };
        if let Some(n) = nodes.iter_mut().find(|n| n.id == was.id) {
            *n = made;
        }
        self.phases.insert(machine.to_string(), phase);
        Ok(())
    }

    /// The changes core turned down: each put back, unless it's been changed again since, its words on the page.
    pub fn take_turned_down(&mut self) -> bool {
        let any = !self.turned_down.is_empty();
        for (machine, was, made, phase) in std::mem::take(&mut self.turned_down).into_iter().rev() {
            if let Some(nodes) = self.nodes.as_mut()
                && let Some(n) = nodes.iter_mut().find(|n| n.id == was.id && **n == made)
            {
                *n = was;
            }
            self.phases.insert(machine, phase);
        }
        any
    }
}

/// A failure's phase names the setting that failed.
pub fn with_path(p: Phase, edit: &Edit) -> Phase {
    match p {
        Phase::Failed { message, .. } => Phase::Failed { path: edit.path().into(), message },
        p => p,
    }
}

#[cfg(test)]
mod fixture_tests {
    use super::*;
    use crate::{Board, FixtureBoard};

    fn mode_of(b: &FixtureBoard, machine: &str) -> Mode {
        shown_mode(&settings(settings_node(&b.nodes(), machine).unwrap()))
    }

    fn version_of(b: &FixtureBoard, machine: &str) -> Option<String> {
        settings_node(&b.nodes(), machine).unwrap().settings_version.clone()
    }

    #[test]
    fn a_change_shows_at_once_goes_with_the_version_read_and_the_next_with_the_new_one() {
        let mut b = FixtureBoard::new();
        let v = b.version();
        assert_eq!(mode_of(&b, "jamess-macbook-air"), Mode::MODE_OFF);
        b.keep_awake("jamess-macbook-air", Edit::Mode(Mode::MODE_WORKING)).unwrap();
        assert!(b.version() > v, "the views read it again");
        assert_eq!(mode_of(&b, "jamess-macbook-air"), Mode::MODE_WORKING);
        b.keep_awake("jamess-macbook-air", Edit::Mode(Mode::MODE_SCHEDULE)).unwrap();
        assert_eq!(b.awake.acts, [
            r#"UpdateNodeSettings jamess-macbook-air keepAwake.mode {"keepAwake":{"mode":"MODE_WORKING"}} version=v1"#,
            r#"UpdateNodeSettings jamess-macbook-air keepAwake.mode {"keepAwake":{"mode":"MODE_SCHEDULE"}} version=v2"#,
        ]);
        assert_eq!(version_of(&b, "jamess-macbook-air").as_deref(), Some("v3"));
        assert_eq!(b.awake_phase("jamess-macbook-air"), Phase::Idle);
        assert_eq!(settings_node(&b.nodes(), "jamess-macbook-air").unwrap().awake.as_option().unwrap().mode.as_known(), Some(Mode::MODE_SCHEDULE));
        // the other machines as they were
        assert_eq!(mode_of(&b, "mac-m4"), Mode::MODE_WORKING);
        assert_eq!(b.nodes().len(), 3);
        assert!(b.keep_awake("studio", Edit::Display(true)).is_err(), "no node there");
    }

    #[test]
    fn one_core_turns_down_is_put_back_at_the_next_look_with_its_words() {
        let mut b = FixtureBoard::new();
        b.awake.answer = Some((422, "stop_below_percent must be at most 100".into()));
        b.keep_awake("mac-m4", Edit::StopBelow(30)).unwrap();
        assert_eq!(settings(settings_node(&b.nodes(), "mac-m4").unwrap()).stop_below_percent, Some(30), "at once");
        assert_eq!(b.awake_phase("mac-m4"), Phase::Saving("keep_awake.stop_below_percent".into()));
        let v = b.version();
        assert!(b.take_refused().is_empty(), "its words are the page's, not a line");
        assert!(b.version() > v);
        assert_eq!(settings(settings_node(&b.nodes(), "mac-m4").unwrap()).stop_below_percent, None, "put back");
        assert_eq!(b.awake_phase("mac-m4"), Phase::Failed {
            path: "keep_awake.stop_below_percent".into(),
            message: "stop_below_percent must be at most 100".into()
        });
        // a conflict: what it has now, the change not saved
        b.awake.answer = Some((409, "changed since".into()));
        b.keep_awake("mac-m4", Edit::Mode(Mode::MODE_ALWAYS)).unwrap();
        b.take_refused();
        assert_eq!((mode_of(&b, "mac-m4"), b.awake_phase("mac-m4")), (Mode::MODE_WORKING, Phase::Conflict));
    }

    #[test]
    fn a_change_for_a_node_that_hasnt_answered_waits_shown() {
        let mut b = FixtureBoard::new();
        b.awake.queue = true;
        let one_hour = Session { awake: false, until: Some(1_762_560_000), by: Some("james".into()) };
        b.keep_awake("mac-m4", Edit::Session(Some(one_hour.clone()))).unwrap();
        assert_eq!(b.awake_phase("mac-m4"), Phase::Queued);
        assert_eq!(session(&settings(settings_node(&b.nodes(), "mac-m4").unwrap())), Some(one_hour));
        assert_eq!(version_of(&b, "mac-m4").as_deref(), Some("v3"), "the node hasn't written it yet");
    }

    #[test]
    fn who_approved_each_machine_and_the_owner() {
        let mut b = FixtureBoard::new();
        assert_eq!(approver(&b.machine_keys(), "mac-m4").as_deref(), Some("james"));
        assert_eq!(approver(&b.machine_keys(), "nixos"), None);
        assert_eq!(b.owner_of_workspace(), Some(true));
        b.workspace.role = pb::member::Role::ROLE_ADMIN;
        assert_eq!(b.owner_of_workspace(), Some(false), "an admin isn't an owner here");
        assert_eq!(machines(&b.nodes()), ["jamess-macbook-air", "mac-m4", "nixos"], "online first, by name");
    }

    // ---- VEL-105 step 5a, dd-awake: schedule mode's times on the fixture

    fn times_of(b: &FixtureBoard, machine: &str) -> Vec<Window> {
        windows(&settings(settings_node(&b.nodes(), machine).unwrap()))
    }

    #[test]
    fn a_time_added_changed_and_removed_each_goes_whole_with_the_version_read() {
        let mut b = FixtureBoard::new();
        let air = "jamess-macbook-air";
        assert!(times_of(&b, air).is_empty());
        b.keep_awake(air, Edit::Windows(vec![Window::default()])).unwrap();
        assert_eq!(times_of(&b, air), [Window::default()], "at once");
        let late = Window { days: vec![6, 7], from: "22:00".into(), to: "02:00".into() };
        b.keep_awake(air, Edit::Windows(vec![Window { to: "18:00".into(), ..Window::default() }, late.clone()])).unwrap();
        b.keep_awake(air, Edit::Windows(vec![late.clone()])).unwrap();
        b.keep_awake(air, Edit::Windows(vec![])).unwrap();
        assert_eq!(b.awake.acts, [
            r#"UpdateNodeSettings jamess-macbook-air keepAwake.windows {"keepAwake":{"windows":[{"days":["WEEKDAY_MON","WEEKDAY_TUE","WEEKDAY_WED","WEEKDAY_THU","WEEKDAY_FRI"],"from":"08:00","to":"23:00"}]}} version=v1"#,
            r#"UpdateNodeSettings jamess-macbook-air keepAwake.windows {"keepAwake":{"windows":[{"days":["WEEKDAY_MON","WEEKDAY_TUE","WEEKDAY_WED","WEEKDAY_THU","WEEKDAY_FRI"],"from":"08:00","to":"18:00"},{"days":["WEEKDAY_SAT","WEEKDAY_SUN"],"from":"22:00","to":"02:00"}]}} version=v2"#,
            r#"UpdateNodeSettings jamess-macbook-air keepAwake.windows {"keepAwake":{"windows":[{"days":["WEEKDAY_SAT","WEEKDAY_SUN"],"from":"22:00","to":"02:00"}]}} version=v3"#,
            r#"UpdateNodeSettings jamess-macbook-air keepAwake.windows {"keepAwake":{}} version=v4"#,
        ]);
        assert!(times_of(&b, air).is_empty(), "the last one removed");
        assert_eq!(b.awake_phase(air), Phase::Idle);
        assert!(times_of(&b, "mac-m4").is_empty(), "the other machines as they were");
    }

    #[test]
    fn times_core_turns_down_are_put_back_with_the_pages_words() {
        let mut b = FixtureBoard::new();
        b.awake.answer = Some((422, "windows[0].days must have at least 1 item".into()));
        b.keep_awake("mac-m4", Edit::Windows(vec![Window::default()])).unwrap();
        assert_eq!(times_of(&b, "mac-m4"), [Window::default()], "at once");
        b.take_refused();
        assert!(times_of(&b, "mac-m4").is_empty(), "put back");
        let Phase::Failed { path, message } = b.awake_phase("mac-m4") else { panic!("{:?}", b.awake_phase("mac-m4")) };
        assert_eq!(path, "keep_awake.windows");
        assert_eq!(failure_words(&path, &message), "Couldn't change that setting.", "Swift's words for a time: core's never shown");
    }
}
