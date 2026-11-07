//! Settings › Machines on the Mac (MB-782; Swift's Settings/KeepAwakeViews.swift): the machines, and each one's Keep
//! awake page in the list's place once opened (at once when there's one). The page: what the machine does now, For
//! now (a while awake, or asleep), the mode, Battery and display, and Times on a schedule. Every change goes to the
//! board (`Board::keep_awake`): shown at once, saved with the version read, put back with the page's words if core
//! turns it down.
//!
//! Its keys from any row of the page, as Swift's `awakeKeys`: 1–4 pick the mode, S opens the date row under "Keep awake
//! until…" (↑↓ the rows, ←→ a quarter of an hour, Return starts it, Esc folds it away), Z lets it sleep for an hour, ⌫
//! or Return on a session ends it, Esc goes back (to the list with several machines, else to the pages). A machine you
//! didn't approve, unless you're the workspace's owner, reads the same and changes nothing.

use next_board::Node;
use next_board::awake::{self, Edit, Mode, Phase, Session};

use crate::rows::{Data, Kind, Row, Tone};

/// What the page has open, kept while the board is read again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Here {
    /// the machine whose page is open, by name (None: the list, or the only machine's page)
    pub open: Option<String>,
    /// the date row under "Keep awake until…" is open
    pub asking: bool,
    /// its time, unix seconds
    pub until: i64,
    /// now and this Mac's offset from UTC, as the page was read
    pub now: i64,
    pub offset: i64,
}

/// The machine whose page shows: the one opened, else the only one.
pub fn shown(data: &Data) -> Option<String> {
    let all = awake::machines(&data.nodes);
    match &data.awake.open {
        Some(m) if all.contains(m) => Some(m.clone()),
        _ if all.len() == 1 => all.into_iter().next(),
        _ => None,
    }
}

/// Whether you may change this machine's settings.
pub fn can_change(data: &Data, machine: &str) -> bool {
    awake::can_change(&data.me, awake::approver(&data.machine_keys, machine).as_deref(), data.owner)
}

fn phase<'a>(data: &'a Data, machine: &str) -> &'a Phase {
    static IDLE: Phase = Phase::Idle;
    data.awake_phases.get(machine).unwrap_or(&IDLE)
}

fn button(id: &str, title: impl Into<String>, detail: Option<String>, shortcut: Option<&str>, on: bool) -> Row {
    Row { id: Some(id.into()), kind: Kind::Button { title: title.into(), detail, shortcut: shortcut.map(str::to_string), on } }
}

fn failure(data: &Data, machine: &str, paths: &[&str], out: &mut Vec<Row>) {
    if let Phase::Failed { path, message } = phase(data, machine) {
        if paths.contains(&path.as_str()) {
            out.push(Row {
                id: None,
                kind: Kind::Info {
                    title: awake::failure_words(path, message),
                    lines: vec!["Change it again to retry.".into()],
                    badge: Some(("Not saved".into(), Tone::Alert)),
                    mono: false,
                },
            });
        }
    }
}

/// The status mark's words: awake, held back, asleep allowed.
fn mark(n: &Node) -> Option<(String, Tone)> {
    let a = n.awake.as_option();
    if a.and_then(|a| a.blocked.as_deref()).is_some_and(|b| !b.is_empty()) {
        return Some(("Held back".into(), Tone::Warm));
    }
    if a.is_some_and(|a| a.holding) {
        return Some(("Awake".into(), Tone::Good));
    }
    if awake::session(&awake::settings(n)).is_some_and(|s| !s.awake) {
        return Some(("Asleep allowed".into(), Tone::Plain));
    }
    None
}

/// A machine's page, as rows.
pub fn page(data: &Data, machine: &str, several: bool, out: &mut Vec<Row>) {
    let Some(node) = awake::settings_node(&data.nodes, machine) else {
        out.push(Row::info(None, "This machine isn't known yet.", vec![], None));
        return;
    };
    let (now, offset) = (data.awake.now, data.awake.offset);
    let k = awake::settings(node);
    let ph = phase(data, machine);
    let online = data.nodes.iter().any(|n| awake::machine_name(n) == machine && n.online);
    let change = can_change(data, machine);
    out.push(Row::section(&if several { format!("Machines › {machine}") } else { machine.to_string() }));
    // the line at the top: a conflict, a file that doesn't read, or the machine offline
    let notice = match ph {
        Phase::Unreadable(why) => Some(format!(
            "{machine}'s node.toml doesn't read, so nothing was changed: {why}. Fix ~/.config/pointman/node.toml there, then change it again."
        )),
        Phase::Conflict => Some(format!("Changed on {machine} meanwhile, so this is what it has now. Your change wasn't saved.")),
        _ if !online => Some(format!("{machine} is offline. Changes take effect when it's back.")),
        _ => None,
    };
    if let Some(n) = notice {
        out.push(Row { id: None, kind: Kind::Info { title: n, lines: vec![], badge: None, mono: false } });
    }
    let status = if online { awake::status(node, now, offset) } else { format!("Offline · {}", awake::status(node, now, offset)) };
    out.push(Row::info(None, &status, awake::detail(node).into_iter().collect(), if online { mark(node) } else { None }));
    if !awake::supported(node, ph) {
        let v = node.version.as_deref().map(|v| format!("It runs v{v}. Updating its node from here: not in Pointman Next yet."));
        out.push(Row::info(None, "Its node is too old to change this here.", v.into_iter().collect(), None));
        return;
    }
    // For now
    out.push(Row::section("For now"));
    if let Some(s) = awake::session(&k) {
        let note = awake::session_note(node, &data.me);
        out.push(button("machines.session", awake::session_title(&s, now, offset), note, Some("End now"), false));
    }
    out.push(button("machines.hour", "Keep awake for an hour", None, None, false));
    out.push(button("machines.three", "Keep awake for 3 hours", None, None, false));
    out.push(button("machines.for", "Keep awake until…", None, Some("S"), false));
    if data.awake.asking {
        out.push(button(
            "machines.untilrow",
            format!("Until {}", awake::when(data.awake.until, now, offset)),
            Some("←→ a quarter of an hour · Return keeps it awake · Esc".into()),
            None,
            false,
        ));
    }
    out.push(button("machines.off", "Keep awake until I turn it off", None, None, false));
    out.push(button("machines.sleep", "Let it sleep for an hour", None, Some("Z"), false));
    failure(data, machine, &["keep_awake.session"], out);
    // the modes
    out.push(Row::section("Keep awake"));
    let os = awake::os_name(node.platform.as_deref());
    let mode = awake::shown_mode(&k);
    for (i, m) in awake::MODES.iter().enumerate() {
        let id = format!("machines.mode.{}", awake::mode_word(*m));
        let number = (i + 1).to_string();
        out.push(button(&id, awake::mode_title(*m), Some(awake::blurb(*m, awake::shown_linger(&k), os)), Some(&number), mode == *m));
    }
    if mode == Mode::MODE_WORKING {
        let all: Vec<String> = awake::LINGERS.iter().map(|s| awake::duration(*s)).collect();
        let current = awake::LINGERS.iter().position(|s| *s == awake::shown_linger(&k)).unwrap_or(1);
        out.push(Row::stop("machines.linger", Kind::Choice { title: "and after work ends for".into(), options: all, current }));
    }
    failure(data, machine, &["keep_awake.mode", "keep_awake.linger"], out);
    match ph {
        Phase::Saving(_) => out.push(Row::note("Saving…")),
        Phase::Queued if online => out.push(Row::note(&format!("{machine} hasn't answered yet. It takes effect when it does."))),
        Phase::Queued => out.push(Row::note(&format!("Waits for {machine}."))),
        _ => {}
    }
    // battery and display
    out.push(Row::section("Battery and display"));
    let battery = k.on_battery.unwrap_or(false);
    out.push(Row::stop("machines.battery", Kind::Toggle { title: "On battery too".into(), on: battery }));
    if battery {
        let all: Vec<String> = awake::BELOWS.iter().map(|p| format!("{p} %")).collect();
        let current = awake::BELOWS.iter().position(|p| *p == awake::shown_stop_below(&k)).unwrap_or(1);
        out.push(Row::stop("machines.below", Kind::Choice { title: "but let it sleep below".into(), options: all, current }));
    }
    out.push(Row::stop("machines.display", Kind::Toggle { title: "Keep the display on".into(), on: k.display.unwrap_or(false) }));
    failure(data, machine, &["keep_awake.on_battery", "keep_awake.stop_below_percent", "keep_awake.display"], out);
    let hint = node.awake.as_option().and_then(|a| a.hint.clone()).filter(|h| !h.is_empty());
    let low = if os == "macOS" { " Low Power Mode always lets it sleep." } else { "" };
    let words = if battery {
        format!("On battery it sleeps below {} %.{low}", awake::shown_stop_below(&k))
    } else {
        format!("On battery it sleeps as usual.{low}")
    };
    out.push(Row::note(&match hint {
        Some(h) => format!("{h} {words}"),
        None => words,
    }));
    // times
    if mode == Mode::MODE_SCHEDULE {
        out.push(Row::section("Times"));
        for (i, w) in k.windows.iter().enumerate() {
            out.push(Row::info(Some(format!("machines.time.{i}")), &window_words(w), vec![], None));
        }
        if k.windows.is_empty() {
            out.push(Row::info(Some("machines.time.0".into()), "No times yet", vec![], None));
        }
        out.push(Row::note(&format!(
            "In {machine}'s own time. Outside these times it sleeps as usual. Adding and changing times: not in Pointman Next yet."
        )));
    }
    if !change {
        out.push(Row::note(&awake::read_only_words(awake::approver(&data.machine_keys, machine).as_deref())));
    }
}

/// "Mon–Fri 08:00 to 23:00" (Swift's `AwakeWindow.words`)
pub fn window_words(w: &next_board::pb::keep_awake::Window) -> String {
    let short = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let mut d: Vec<i32> = w.days.iter().filter_map(|d| d.as_known()).map(|d| d as i32).filter(|d| (1..=7).contains(d)).collect();
    d.sort();
    d.dedup();
    let days = if d.len() == 7 {
        "Every day".to_string()
    } else if d.is_empty() {
        "No days".to_string()
    } else {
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
    };
    format!("{days} {} to {}", w.from, w.to)
}

/// The machines' list: each machine, what it does now; Return opens its page.
pub fn list(data: &Data, out: &mut Vec<Row>) {
    let (now, offset) = (data.awake.now, data.awake.offset);
    for (i, m) in awake::machines(&data.nodes).iter().enumerate() {
        let id = if i == 0 { "machines.list".to_string() } else { format!("machines.machine.{m}") };
        let nodes: Vec<&Node> = data.nodes.iter().filter(|n| awake::machine_name(n) == *m).collect();
        let online = nodes.iter().any(|n| n.online);
        let node = awake::settings_node(&data.nodes, m);
        let line = match node {
            _ if !online => "Offline".to_string(),
            Some(n) if n.settings.is_set() || n.awake.is_set() => awake::status(n, now, offset),
            _ => "Update its node to change this here".into(),
        };
        let badge = if online { node.and_then(mark) } else { Some(("Offline".into(), Tone::Alert)) };
        out.push(Row { id: Some(id), kind: Kind::Info { title: m.clone(), lines: vec![line], badge, mono: false } });
    }
}

/// What a press does on the page: a change for the board, or the page's own.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Save(Edit),
    /// open (true) or fold the date row
    Fold(bool),
    /// the date row's time a quarter of an hour on (1) or back (-1)
    Shift(i32),
}

/// A session from now for `hours`, by you.
fn session_for(data: &Data, hours: i64, awake: bool) -> Edit {
    Edit::Session(Some(Session { awake, until: Some(data.awake.now + hours * 3600), by: Some(data.me.clone()).filter(|m| !m.is_empty()) }))
}

/// Return (or a click) on a row of the page.
pub fn activate(data: &Data, id: &str) -> Option<Act> {
    let by = Some(data.me.clone()).filter(|m| !m.is_empty());
    Some(match id {
        "machines.session" => Act::Save(Edit::Session(None)),
        "machines.hour" => Act::Save(session_for(data, 1, true)),
        "machines.three" => Act::Save(session_for(data, 3, true)),
        "machines.for" => Act::Fold(!data.awake.asking),
        "machines.untilrow" => Act::Save(Edit::Session(Some(Session { awake: true, until: Some(data.awake.until), by }))),
        "machines.off" => Act::Save(Edit::Session(Some(Session { awake: true, until: None, by }))),
        "machines.sleep" => Act::Save(session_for(data, 1, false)),
        _ => {
            let m = awake::MODES.iter().find(|m| id == format!("machines.mode.{}", awake::mode_word(**m)))?;
            Act::Save(Edit::Mode(*m))
        }
    })
}

/// A key of the page's own, from any row: 1–4, S, Z.
pub fn key(data: &Data, key: &str) -> Option<Act> {
    Some(match key {
        "1" | "2" | "3" | "4" => Act::Save(Edit::Mode(awake::MODES[key.parse::<usize>().ok()? - 1])),
        "s" => Act::Fold(!data.awake.asking),
        "z" => Act::Save(session_for(data, 1, false)),
        _ => return None,
    })
}

/// A choice's option picked on the page (←→, a click).
pub fn choose(id: &str, k: usize) -> Option<Edit> {
    match id {
        "machines.linger" => awake::LINGERS.get(k).map(|s| Edit::Linger(*s)),
        "machines.below" => awake::BELOWS.get(k).map(|p| Edit::StopBelow(*p)),
        _ => None,
    }
}

/// A switch on the page turned.
pub fn toggle(id: &str, on: bool) -> Option<Edit> {
    match id {
        "machines.battery" => Some(Edit::OnBattery(on)),
        "machines.display" => Some(Edit::Display(on)),
        _ => None,
    }
}

/// This Mac's offset from UTC at `secs`, in seconds east.
pub fn tz_offset(secs: i64) -> i64 {
    // SAFETY: localtime_r writes only into the `tm` it's given
    unsafe {
        let t = secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}
