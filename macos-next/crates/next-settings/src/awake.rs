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
//!
//! Times, in schedule mode (VEL-105 step 5a; Swift's `times` and `WindowEditor`): Return or a click on a time changes
//! it, ⌫ removes it, "Add a time…" adds one. The time being changed shows as rows under its row, where Swift has a
//! sheet: the seven days as switches, From and To (←→ a quarter of an hour, VoiceOver's adjust), then one row of
//! Cancel and Save with Delete Time at its far end (←→ pick one; Save in the accent, as Let in and Approve). Return on
//! From or To saves, as Swift's Return does anywhere in its sheet; Esc folds it away unsaved. While it's open the
//! page's own keys (1–4, S, Z) rest, as Swift's sheet covers the page, and "Add a time…" is dimmed. A time removed
//! (Delete Time, ⌫) goes at once, as Swift's, and leaves a line in its place that puts it back (loupe: an Undo, not a
//! confirm). The times go to the board whole, as Swift's `.windows` edit sends them.

use next_board::Node;
use next_board::awake::{self, Edit, Mode, Phase, Session, Window};

use crate::rows::{ButtonRole, Data, Kind, Row, RowButton, Tone};

/// The time's editor's buttons, on one row: Cancel and Save, Delete Time at its far end (loupe).
pub const EDIT_BUTTONS: &str = "machines.edit.buttons";
/// The line in a removed time's place: Return or a click puts it back.
pub const UNDO: &str = "machines.time.undo";
/// Where the editor's buttons' pick starts: Save, Return's in Swift's sheet.
const SAVE_AT: usize = 1;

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
    /// a time being added or changed (VEL-105 step 5a, dd-awake)
    pub editing: Option<Draft>,
    /// the time just removed and where it was, while its Undo line shows
    pub removed: Option<(usize, Window)>,
}

/// A time being added or changed, under its row (Swift's `WindowDraft`).
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// which of the times (None: a new one, under "Add a time…")
    pub index: Option<usize>,
    pub window: Window,
    /// which of its buttons Return presses (`editor_buttons`)
    pub pick: usize,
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
    Row { id: Some(id.into()), kind: Kind::Action { title: title.into(), detail, shortcut: shortcut.map(str::to_string), on } }
}

fn failure(data: &Data, machine: &str, paths: &[&str], out: &mut Vec<Row>) {
    if let Phase::Failed { path, message } = phase(data, machine)
        && paths.contains(&path.as_str())
    {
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
        // VEL-105 step 7 (dd-machines): its node updated from here when that's yours to do (awake_update.rs), else the
        // version it runs, as KeepAwakeViews.swift
        let up = data.node_updates.iter().find(|(f, _)| f.machine == machine);
        let v = node.version.as_deref().filter(|_| up.is_none()).map(next_board::health_fix::runs_version);
        out.push(Row::info(None, "Its node is too old to change this here.", v.into_iter().collect(), None));
        if let Some((f, line)) = up {
            let words = data.fix_progress.get(&f.key()).map_or_else(|| line.clone(), |p| p.words.clone());
            out.push(button(crate::awake_update::UPDATE, next_board::health_fix::update_node_title(machine), Some(words), None, false));
        }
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
    if mode == Mode::MODE_SCHEDULE {
        times(data, machine, &k, change, out);
    }
    if !change {
        out.push(Row::note(&awake::read_only_words(awake::approver(&data.machine_keys, machine).as_deref())));
    }
}

// ---- VEL-105 step 5a, dd-awake: schedule mode's times and the time's editor

/// The time being changed, when its rows show: the page is in schedule mode and yours to change.
pub fn editing(data: &Data) -> Option<&Draft> {
    let machine = shown(data)?;
    let node = awake::settings_node(&data.nodes, &machine)?;
    let shows = awake::shown_mode(&awake::settings(node)) == Mode::MODE_SCHEDULE && can_change(data, &machine);
    data.awake.editing.as_ref().filter(|_| shows)
}

/// The shown machine's times, as the board has them now.
fn windows_now(data: &Data) -> Vec<Window> {
    shown(data).and_then(|m| awake::settings_node(&data.nodes, &m).map(|n| awake::windows(&awake::settings(n)))).unwrap_or_default()
}

/// Times: each time (Return or a click changes it, ⌫ removes it), "Add a time…", the one being changed or added as rows
/// under its row, a refusal's words, and the footer (Swift's `times`).
fn times(data: &Data, machine: &str, k: &next_board::pb::KeepAwake, change: bool, out: &mut Vec<Row>) {
    out.push(Row::section("Times"));
    let all = awake::windows(k);
    let draft = editing(data);
    let removed = data.awake.removed.as_ref().filter(|_| change);
    for (i, w) in all.iter().enumerate() {
        if let Some((_, gone)) = removed.filter(|(at, _)| *at == i) {
            undo_line(gone, out);
        }
        out.push(button(&format!("machines.time.{i}"), w.words(), None, None, false));
        if let Some(d) = draft.filter(|d| d.index == Some(i)) {
            editor(d, out);
        }
    }
    if let Some((_, gone)) = removed.filter(|(at, _)| *at >= all.len()) {
        undo_line(gone, out);
    }
    // dimmed while a time's editor is open, so it doesn't read as one of the editor's (loupe)
    out.push(Row::stop("machines.time.add", Kind::Button { title: "Add a time…".into(), role: ButtonRole::Plain, enabled: change && draft.is_none() }));
    // a new one, or one gone from the list meanwhile (Swift's Save adds it then)
    if let Some(d) = draft.filter(|d| d.index.is_none_or(|i| i >= all.len())) {
        editor(d, out);
    }
    failure(data, machine, &["keep_awake.windows"], out);
    out.push(Row::note(&format!("In {machine}'s own time. Outside these times it sleeps as usual.")));
}

/// A removed time's line, in its place: Return or a click puts it back.
fn undo_line(gone: &Window, out: &mut Vec<Row>) {
    out.push(button(UNDO, format!("Removed {}", gone.words()), None, Some("Undo"), false));
}

/// The editor's buttons, in their row's order: Cancel, Save (not with no days), and Delete Time at the far end (a
/// time that's there). Swift's sheet: Delete Time, a space, Cancel, Save.
pub fn editor_buttons(d: &Draft) -> Vec<RowButton> {
    let b = |id: &str, title: &str, role: ButtonRole, enabled: bool, end: bool| RowButton { id: id.into(), title: title.into(), role, enabled, end };
    let mut all = vec![
        b("machines.edit.cancel", "Cancel", ButtonRole::Plain, true, false),
        b("machines.edit.save", "Save", ButtonRole::Primary, !d.window.days.is_empty(), false),
    ];
    if d.index.is_some() {
        all.push(b("machines.edit.delete", "Delete Time", ButtonRole::Destructive, true, true));
    }
    all
}

/// The time's editor, as rows (Swift's `WindowEditor`): M T W T F S S, From, To, then its buttons on one row.
fn editor(d: &Draft, out: &mut Vec<Row>) {
    for (i, name) in awake::DAY_NAMES.iter().enumerate() {
        let day = i as u8 + 1;
        out.push(Row::stop(format!("machines.edit.day.{day}"), Kind::Toggle { title: (*name).into(), on: d.window.days.contains(&day) }));
    }
    let hint = Some("←→ a quarter of an hour · Return saves · Esc".to_string());
    out.push(button("machines.edit.from", format!("From {}", d.window.from), hint.clone(), None, false));
    out.push(button("machines.edit.to", format!("To {}", d.window.to), hint, None, false));
    let buttons = editor_buttons(d);
    let picked = d.pick.min(buttons.len() - 1);
    out.push(Row::stop(EDIT_BUTTONS, Kind::Buttons { buttons, picked }));
}

/// Return (or a click) on Times' rows and the editor's. None: nothing to do (Save with no days).
fn times_activate(data: &Data, id: &str) -> Option<Act> {
    if id == UNDO {
        return data.awake.removed.as_ref().map(|_| Act::Undo);
    }
    if id == "machines.time.add" {
        // dimmed while a time's editor is open: it opens nothing then
        return editing(data).is_none().then_some(Act::Open(None));
    }
    if let Some(i) = id.strip_prefix("machines.time.").and_then(|i| i.parse().ok()) {
        return Some(Act::Open(Some(i)));
    }
    let d = editing(data)?;
    // Return on the buttons' row presses the picked one
    if id == EDIT_BUTTONS {
        let b = editor_buttons(d).into_iter().nth(d.pick)?;
        return if b.enabled { times_activate(data, &b.id) } else { None };
    }
    if let Some(day) = id.strip_prefix("machines.edit.day.").and_then(|d| d.parse::<u8>().ok()).filter(|d| (1..=7).contains(d)) {
        return Some(Act::Day(day, !d.window.days.contains(&day)));
    }
    let mut all = windows_now(data);
    match id {
        // Swift's Save, and its Return from anywhere in the sheet
        "machines.edit.save" | "machines.edit.from" | "machines.edit.to" => {
            if d.window.days.is_empty() {
                return None;
            }
            let at = match d.index {
                Some(i) if i < all.len() => {
                    all[i] = d.window.clone();
                    i
                }
                _ => {
                    all.push(d.window.clone());
                    all.len() - 1
                }
            };
            Some(Act::Times(all, format!("machines.time.{at}")))
        }
        "machines.edit.delete" => match d.index {
            Some(i) if i < all.len() => Some(Act::Remove(i)),
            _ => Some(Act::Close),
        },
        "machines.edit.cancel" => Some(Act::Close),
        _ => None,
    }
}

/// ⌫ on the page: a session ends, a time goes (Swift's stop's `delete`). None: not one of those.
pub fn delete(data: &Data, id: &str) -> Option<Act> {
    if id == "machines.session" {
        return Some(Act::Save(Edit::Session(None)));
    }
    let i: usize = id.strip_prefix("machines.time.")?.parse().ok()?;
    (i < windows_now(data).len() && editing(data).is_none()).then_some(Act::Remove(i))
}

/// ←→ on the page's rows that step: the date row under "Keep awake until…", the editor's From and To.
pub fn shift(id: &str, by: i32) -> Option<Act> {
    match id {
        "machines.untilrow" => Some(Act::Shift(by)),
        "machines.edit.from" => Some(Act::Step { to: false, by }),
        "machines.edit.to" => Some(Act::Step { to: true, by }),
        EDIT_BUTTONS => Some(Act::Pick(by)),
        _ => None,
    }
}

/// From or To for VoiceOver, as a stepper: its name and time ("From", "08:00"), and whether it's To.
pub fn stepper(data: &Data, id: &str) -> Option<(&'static str, String, bool)> {
    let d = editing(data)?;
    match id {
        "machines.edit.from" => Some(("From", d.window.from.clone(), false)),
        "machines.edit.to" => Some(("To", d.window.to.clone(), true)),
        _ => None,
    }
}

/// The editor's own changes and the times saved: what to send the board, if anything, and the row the keys go to.
pub fn times_act(data: &mut Data, act: Act) -> (Option<Edit>, Option<String>) {
    let back = |d: &Draft| d.index.map(|i| format!("machines.time.{i}")).unwrap_or_else(|| "machines.time.add".into());
    match act {
        Act::Open(index) => {
            let window = match index {
                Some(i) => match windows_now(data).get(i) {
                    Some(w) => w.clone(),
                    None => return (None, None),
                },
                None => Window::default(),
            };
            data.awake.editing = Some(Draft { index, window, pick: SAVE_AT });
            data.awake.asking = false;
            data.awake.removed = None;
            (None, Some("machines.edit.day.1".into()))
        }
        Act::Day(day, on) => {
            if let Some(d) = data.awake.editing.as_mut()
                && d.window.days.contains(&day) != on
            {
                d.window.toggle(day);
            }
            (None, Some(format!("machines.edit.day.{day}")))
        }
        Act::Step { to, by } => {
            if let Some(d) = data.awake.editing.as_mut() {
                let at = if to { &mut d.window.to } else { &mut d.window.from };
                *at = awake::step(at, by);
            }
            (None, Some(if to { "machines.edit.to" } else { "machines.edit.from" }.into()))
        }
        Act::At { to, at } => {
            if let Some(d) = data.awake.editing.as_mut()
                && let Some(t) = awake::typed_time(&at, to)
            {
                *(if to { &mut d.window.to } else { &mut d.window.from }) = t;
            }
            (None, Some(if to { "machines.edit.to" } else { "machines.edit.from" }.into()))
        }
        Act::Pick(by) => {
            if let Some(d) = data.awake.editing.as_mut() {
                // the next one that can be pressed that way, else it stays
                let all = editor_buttons(d);
                let step = if by < 0 { -1 } else { 1 };
                let mut at = d.pick.min(all.len() - 1) as i32 + step;
                while (0..all.len() as i32).contains(&at) && !all[at as usize].enabled {
                    at += step;
                }
                if (0..all.len() as i32).contains(&at) {
                    d.pick = at as usize;
                }
            }
            (None, Some(EDIT_BUTTONS.into()))
        }
        Act::Close => {
            let to = data.awake.editing.take().as_ref().map(back);
            (None, to)
        }
        Act::Times(all, to) => {
            data.awake.editing = None;
            data.awake.removed = None;
            (Some(Edit::Windows(all)), Some(to))
        }
        Act::Remove(i) => {
            let mut all = windows_now(data);
            if i >= all.len() {
                return (None, None);
            }
            let gone = all.remove(i);
            data.awake.editing = None;
            data.awake.removed = Some((i, gone));
            // the keys on its Undo line, in its place
            (Some(Edit::Windows(all)), Some(UNDO.into()))
        }
        Act::Undo => {
            let Some((i, w)) = data.awake.removed.take() else { return (None, None) };
            let mut all = windows_now(data);
            // back already (its removal wasn't saved): nothing to send
            if all.get(i) == Some(&w) {
                return (None, Some(format!("machines.time.{i}")));
            }
            let at = i.min(all.len());
            all.insert(at, w);
            (Some(Edit::Windows(all)), Some(format!("machines.time.{at}")))
        }
        Act::Save(_) | Act::Fold(_) | Act::Shift(_) => (None, None),
    }
}

/// The keys the hint bar shows on Times' rows and in the editor. None: the page's usual.
pub fn hints(data: &Data, id: Option<&str>) -> Option<Vec<(&'static str, &'static str)>> {
    let id = id?;
    if editing(data).is_some() {
        return Some(match id {
            "machines.edit.from" | "machines.edit.to" => vec![("↑↓", "rows"), ("←→", "a quarter of an hour"), ("Return", "save"), ("Esc", "cancel")],
            EDIT_BUTTONS => vec![("↑↓", "rows"), ("←→", "pick a button"), ("Return", "press"), ("Esc", "cancel")],
            _ if id.starts_with("machines.edit.day.") => vec![("↑↓", "rows"), ("Return", "turn on or off"), ("Esc", "cancel")],
            _ => vec![("↑↓", "rows"), ("Return", "do it"), ("Esc", "cancel")],
        });
    }
    if id == "machines.time.add" {
        return Some(vec![("↑↓", "rows"), ("Return", "add a time"), ("1–4", "mode"), ("Esc", "back")]);
    }
    if id == UNDO {
        return Some(vec![("↑↓", "rows"), ("Return", "undo"), ("1–4", "mode"), ("Esc", "back")]);
    }
    id.strip_prefix("machines.time.").map(|_| vec![("↑↓", "rows"), ("Return", "change"), ("⌫", "remove"), ("1–4", "mode"), ("Esc", "back")])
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
    // ---- VEL-105 step 5a, dd-awake: Times
    /// a time's editor opened under its row: that time, or None for a new one under "Add a time…"
    Open(Option<usize>),
    /// the editor's day, 1 (Monday) to 7, turned on or off
    Day(u8, bool),
    /// the editor's From (or To) a quarter of an hour on (1) or back (-1)
    Step { to: bool, by: i32 },
    /// the editor's From (or To) as typed: VoiceOver's value
    At { to: bool, at: String },
    /// the editor folded away unsaved (Esc, Cancel)
    Close,
    /// the times saved as they are now (Save), the editor folded, the keys on this row
    Times(Vec<Window>, String),
    /// the editor's buttons' pick one on (1) or back (-1), past the ones that can't be pressed
    Pick(i32),
    /// the nth time removed at once (Delete Time, ⌫ on it), its Undo line in its place
    Remove(usize),
    /// the time just removed put back where it was
    Undo,
}

/// A session from now for `hours`, by you.
fn session_for(data: &Data, hours: i64, awake: bool) -> Edit {
    Edit::Session(Some(Session { awake, until: Some(data.awake.now + hours * 3600), by: Some(data.me.clone()).filter(|m| !m.is_empty()) }))
}

/// Return (or a click) on a row of the page.
pub fn activate(data: &Data, id: &str) -> Option<Act> {
    if id.starts_with("machines.time.") || id.starts_with("machines.edit.") {
        return times_activate(data, id);
    }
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

/// A key of the page's own, from any row: 1–4, S, Z. They rest while a time's editor is open.
pub fn key(data: &Data, key: &str) -> Option<Act> {
    if editing(data).is_some() {
        return None;
    }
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

/// A switch on the page turned: a setting, or a day of the time's editor.
pub fn toggle(id: &str, on: bool) -> Option<Act> {
    match id {
        "machines.battery" => Some(Act::Save(Edit::OnBattery(on))),
        "machines.display" => Some(Act::Save(Edit::Display(on))),
        _ => id.strip_prefix("machines.edit.day.").and_then(|d| d.parse::<u8>().ok()).filter(|d| (1..=7).contains(d)).map(|d| Act::Day(d, on)),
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
