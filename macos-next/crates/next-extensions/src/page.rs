//! An extension's page as plain lines (VEL-189): its sections, what each line says, and what can be done on it. The view
//! (lib.rs) draws them and moves the keys through what they do; nothing here knows GPUI.

use next_board::agents_writes::{Change, addable, installed_on, runs_in_core};
use next_board::extensions::{OnMachine, kind_word, list, on_machines, update_to, version};
use next_board::marketplace as mk;
use next_board::{Extension, Pane, pb};
use serde_json::{Map, Value};

/// What a line's button does.
#[derive(Clone, Debug, PartialEq)]
pub enum Stop {
    /// sent at once
    Change(Change),
    /// asked first, on the page
    Remove(Option<Vec<String>>),
    /// from the marketplace, onto every machine (None) or these; asked first where its publisher isn't verified
    Install(Option<Vec<String>>),
    /// a pane in a panel of its own, by its spec
    Pane(Map<String, Value>),
}

/// A button: its words and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub words: String,
    pub stop: Stop,
    /// the page's main one, filled in the accent
    pub main: bool,
}

impl Button {
    fn new(words: impl Into<String>, stop: Stop) -> Button {
        Button { words: words.into(), stop, main: false }
    }
}

/// A line of the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Heading(&'static str),
    /// a row: its words, dimmer words under them (in the alert's colour when something's wrong), its buttons
    Row { title: String, detail: String, alert: bool, buttons: Vec<Button> },
    /// buttons of the page's own, under its name
    Actions(Vec<Button>),
    Note(String),
}

pub const MEMBERS: &str = "Only the workspace's owners and admins change extensions.";
pub const NOT_HERE: &str = "Not here";
/// Remove's question is next_board::agents_writes' own (remove_ask, REMOVE_WHY).
pub const MACHINES: &str = "Machines";
pub const PANES: &str = "Panes";
pub const COMMANDS: &str = "Commands";
pub const AGENTS: &str = "Agents";
pub const CAN: &str = "What it can do";
pub const NO_MACHINE: &str = "None of your machines is online to install it on.";

/// What the page is drawn from.
pub struct Given<'a> {
    pub e: &'a Extension,
    pub online: &'a [String],
    pub panes: &'a [Pane],
    /// you're the workspace's owner or an admin
    pub edits: bool,
    /// a change of it is on its way: its buttons wait
    pub busy: bool,
    /// where Add puts it: every machine, or this one (`extensions.machine`)
    pub target: Option<&'a str>,
    /// its card, where it's the marketplace's alone
    pub card: Option<&'a mk::Card>,
    /// what it can do, or how reading that's got
    pub can: &'a Result<Vec<mk::Can>, String>,
}

/// The machines Remove takes it from: for a coding client, those Pointman added it to (a person's own is left alone).
fn removable(e: &Extension) -> Vec<String> {
    if runs_in_core(e) {
        return vec![];
    }
    if e.kind != pb::extension::Kind::KIND_CLIENT {
        return installed_on(e);
    }
    on_machines(e).into_iter().filter(|o| e.nodes.iter().any(|n| n.how.as_deref() == Some("pointman") && named(n) == o.machine)).map(|o| o.machine).collect()
}

fn named(n: &pb::extension::OnNode) -> String {
    n.machine.as_option().map(|m| m.name.clone()).unwrap_or_default()
}

/// Add's change: to the machine picked, else to every one.
pub fn add(e: &Extension, online: &[String], target: Option<&str>) -> Option<Change> {
    let can = addable(e, online);
    match target {
        Some(t) => can.iter().any(|m| m == t).then(|| Change::Add(Some(vec![t.to_string()]))),
        None => (!can.is_empty()).then_some(Change::Add(None)),
    }
}

/// Update's change: the machines with an older one.
pub fn update(e: &Extension) -> Option<Change> {
    let to = update_to(e)?;
    let older: Vec<String> =
        on_machines(e).into_iter().filter(|o| o.version.as_deref().is_some_and(|v| next_board::extensions::older(v, &to))).map(|o| o.machine).collect();
    Some(Change::Update(older))
}

/// Remove's machines: every one (None), where there's one it can be taken from; a coding client's, only those named.
pub fn remove(e: &Extension) -> Option<Option<Vec<String>>> {
    let from = removable(e);
    if from.is_empty() {
        return None;
    }
    Some((e.kind == pb::extension::Kind::KIND_CLIENT).then_some(from))
}

/// "Extension · 0.9.1", "MCP server".
pub fn under_name(e: &Extension) -> String {
    [Some(kind_word(e).to_string()), version(e)].into_iter().flatten().collect::<Vec<_>>().join(" \u{b7} ")
}

/// The page's lines, under its name.
pub fn lines(g: &Given) -> Vec<Line> {
    let e = g.e;
    let mut out = vec![];
    let can = g.edits && !g.busy;
    if let Some(card) = g.card {
        if can && (!g.online.is_empty() || card.kind == "core") {
            let words = g.target.map_or("Install on Every Machine".into(), |t| format!("Install on {t}"));
            let stop = Stop::Install(g.target.map(|t| vec![t.to_string()]));
            out.push(Line::Actions(vec![Button { main: true, ..Button::new(words, stop) }]));
        } else if can {
            out.push(Line::Note(NO_MACHINE.into()));
        }
        if card.unverified() {
            out.push(Line::Note(mk::UNVERIFIED_NOTE.into()));
        }
        if !g.edits {
            out.push(Line::Note(MEMBERS.into()));
        }
        out.extend(can_lines(g.can));
        return out;
    }

    let mut actions = vec![];
    if can {
        if let (Some(to), Some(change)) = (update_to(e), update(e)) {
            actions.push(Button { main: true, ..Button::new(format!("Update to {to}"), Stop::Change(change)) });
        }
        if let Some(change) = add(e, g.online, g.target) {
            let words = match g.target {
                Some(t) => format!("Add on {t}"),
                None => "Add on Every Machine".into(),
            };
            let main = actions.is_empty() && installed_on(e).is_empty();
            actions.push(Button { main, ..Button::new(words, Stop::Change(change)) });
        }
        if let Some(from) = remove(e) {
            actions.push(Button::new("Remove\u{2026}", Stop::Remove(from)));
        }
    }
    if !actions.is_empty() {
        out.push(Line::Actions(actions));
    }
    if !g.edits && !runs_in_core(e) {
        out.push(Line::Note(MEMBERS.into()));
    }

    let on = on_machines(e);
    let off = addable(e, g.online);
    if !on.is_empty() || !off.is_empty() {
        out.push(Line::Heading(MACHINES));
        let several = on.len() > 1;
        let takes = removable(e);
        for o in &on {
            let buttons = if can && several && takes.contains(&o.machine) {
                vec![Button::new("Remove\u{2026}", Stop::Remove(Some(vec![o.machine.clone()])))]
            } else {
                vec![]
            };
            out.push(Line::Row { title: o.machine.clone(), detail: machine_words(o, g.online), alert: o.failed(), buttons });
        }
        for m in off {
            let buttons = if can { vec![Button::new("Add", Stop::Change(Change::Add(Some(vec![m.clone()]))))] } else { vec![] };
            out.push(Line::Row { title: m, detail: NOT_HERE.into(), alert: false, buttons });
        }
    }

    let open = g.panes.iter().filter(|p| !next_panes::content::is_closed(p) && p.extension.as_option().is_some_and(|x| x.id == e.id));
    let open: Vec<&Pane> = open.collect();
    if !open.is_empty() || !e.panes.is_empty() {
        out.push(Line::Heading(PANES));
        for p in &open {
            let stop = Stop::Pane(next_panes::one::spec_of(p));
            out.push(Line::Row { title: next_panes::content::title(p), detail: "Open now".into(), alert: false, buttons: vec![Button::new("Show", stop)] });
        }
        for p in e.panes.iter().filter(|p| !open.iter().any(|o| o.open == p.id)) {
            // picked by hand, with no target: it opens here
            let by_hand = p.opens.iter().any(|o| o.as_known() == Some(pb::package::pane::Opens::OPENS_MENU));
            let runs = !on.is_empty() || runs_in_core(e);
            let buttons = if by_hand && runs { vec![Button::new("Open", Stop::Pane(spec(&e.id, &p.id)))] } else { vec![] };
            out.push(Line::Row { title: p.title.clone(), detail: opens_words(p), alert: false, buttons });
        }
    }

    if !e.commands.is_empty() {
        out.push(Line::Heading(COMMANDS));
        for c in &e.commands {
            out.push(Line::Row { title: c.kind.clone(), detail: c.title.clone(), alert: false, buttons: vec![] });
        }
    }

    if !e.agents.is_empty() {
        out.push(Line::Heading(AGENTS));
        for a in &e.agents {
            out.push(Line::Row { title: format!("@{}", a.name), detail: String::new(), alert: false, buttons: vec![] });
        }
    }
    out.extend(can_lines(g.can));
    out
}

/// What it can do, as the marketplace says; why it can't be read, or nothing.
fn can_lines(can: &Result<Vec<mk::Can>, String>) -> Vec<Line> {
    let rest: Vec<Line> = match can {
        Ok(list) => list.iter().map(|c| Line::Row { title: c.title.clone(), detail: c.detail.clone(), alert: c.strong, buttons: vec![] }).collect(),
        Err(why) => vec![Line::Note(why.clone())],
    };
    if rest.is_empty() { vec![] } else { std::iter::once(Line::Heading(CAN)).chain(rest).collect() }
}

/// A machine's line: its version and state, and that it's off when it is.
fn machine_words(o: &OnMachine, online: &[String]) -> String {
    let words = o.words();
    if online.contains(&o.machine) {
        return words;
    }
    if words.is_empty() { "Offline".into() } else { format!("{words} \u{b7} offline") }
}

/// A pane's spec with no target, as What goes here? opens one.
fn spec(ext: &str, open: &str) -> Map<String, Value> {
    let mut s = Map::new();
    s.insert("extension".into(), Value::from(ext));
    s.insert("open".into(), Value::from(open));
    s.insert("target".into(), Value::Object(Map::new()));
    s
}

/// What opens a pane: "Opens from a link or a command".
fn opens_words(p: &pb::package::Pane) -> String {
    use pb::package::pane::Opens::*;
    let by: Vec<String> = p
        .opens
        .iter()
        .filter_map(|o| match o.as_known() {
            Some(OPENS_LINK) => Some("a link"),
            Some(OPENS_ITEM) => Some("a task"),
            Some(OPENS_COMMAND) => Some("a command"),
            _ => None,
        })
        .map(str::to_string)
        .collect();
    if by.is_empty() { String::new() } else { format!("Opens from {}", list(&by)) }
}
