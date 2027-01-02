//! The sidebar's rows, as today's Mac app has them (macos/MessageBoardMac/Views/MainWindow.swift, Sidebar): your
//! sidebar's items in your order (`app.sidebar.items`): Today, Needs you, Inbox, Extensions, Pinned, Workflows,
//! Machines, Telemetry, Projects (each project, folding) and Board (MB-821: your groups, folding, with their channels,
//! Channels for those in none, Direct messages, and Browse channels). A pure model: the view draws it, the keys and the accessibility tree read it.

use std::collections::{HashMap, HashSet};

use next_board::sidebar_groups as sg;
use next_board::{Board, Channel, ListLoad, is_dm, title};

/// Where the sidebar can take the middle column.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Inbox,
    NeedsYou,
    /// the trace navigator (agents' work, by thread)
    Traces,
    /// the telemetry board
    Telemetry,
    /// the projects screens (next-projects): the list, a board, a task, the Gantt
    Projects,
    /// the threads you follow (MB-972), newest reply first
    Threads,
    /// the files screens (next-files): a thread's files, the Mac's folder, a file's page
    Files,
    /// the terminals open on your machines (next-terminal)
    Terminals,
    /// a project's key
    Project(String),
    /// a channel or DM's id
    Channel(String),
}

/// A panel a sidebar row opens (the Mac app's `panelRow`, SidebarPanel's lists): it doesn't change the middle column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SidePanel {
    /// VEL-208: Today, in a panel beside what's open (it was the middle column)
    Today,
    /// your pinned posts and side threads (MB-624)
    Pinned,
    /// MB-1252: your todos alone
    Todos,
    /// your machines, red while something's wrong with one
    Machines,
    /// the extensions manager
    Extensions,
    /// the workflows (next-workflows; the Mac app's `.list(.workflows)`)
    Workflows,
    /// the Inbox's list, in a panel (the Mac app's `.list(.inbox)`)
    Inbox,
    /// Needs you's list, in a panel (`.list(.needsYou)`), red while something waits on you
    NeedsYou,
    /// the channels you're not in, to join (MB-821): a sheet, not a panel (sheets.rs)
    Browse,
    /// dd-tasks (VEL-104): every open project's plan, in a Project panel (the Mac app's `panelRow(.roadmap)`)
    Roadmap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    /// red: it's waiting on you
    NeedsYou,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// `new`: a channel or DM, and whether it has something new (SidebarChannelRow: semibold and primary, else quiet);
    /// None for any other row. `mentions`: mentions of you there, drawn "@N" in red in place of the count (CountBadge)
    /// `icon`: an SF Symbol's name, as the Mac app's row has it; a project's key; or "@", a DM's avatar
    Item { place: Place, title: String, badge: Option<u32>, tone: Tone, icon: String, indent: u8, new: Option<bool>, mentions: u32 },
    /// opens its panel (brought forward, else opened where there's room) on ↩ or a click; ↑ ↓ only point at it, as the
    /// Mac app's panel rows
    Panel { panel: SidePanel, title: String, badge: Option<u32>, tone: Tone, icon: String },
    /// Projects, Board, a group: folds. A group's `unread` and `mentions` are its channels' (its badge while folded)
    Heading { id: String, title: String, folded: bool, count: Option<usize>, unread: u32, mentions: u32 },
    /// "Direct messages": a label, not a row you can be on
    Label(String),
}

impl Row {
    #[allow(dead_code)]
    pub fn title(&self) -> &str {
        match self {
            Row::Item { title, .. } | Row::Panel { title, .. } | Row::Heading { title, .. } | Row::Label(title) => title,
        }
    }

    /// whether the keys can be on it
    pub fn selectable(&self) -> bool {
        !matches!(self, Row::Label(_))
    }

    pub fn place(&self) -> Option<&Place> {
        match self {
            Row::Item { place, .. } => Some(place),
            _ => None,
        }
    }

    pub fn panel(&self) -> Option<SidePanel> {
        match self {
            Row::Panel { panel, .. } => Some(*panel),
            _ => None,
        }
    }
}

/// The rows, top to bottom, for what's folded: your sidebar's items in your order (`app.sidebar.items`; the Mac app's
/// `ForEach(layout.shown) { part($0) }`, MainWindow.swift:612), Swift's default ones when you haven't said, Today alone
/// for none. Until the board has read your settings, the items `kept` from the last launch that read them, so the
/// sidebar doesn't open on the defaults and change a few seconds in. Projects and Board are headings with what's under
/// them. `machines` is Machines' count (next_machines::badge_of: what's wrong now, failed runs since you last looked),
/// red as the Mac app's.
pub const CHANNEL_ICON: &str = "number";
/// A group's (or Channels') list longer than this shows only its unread channels and those active in the last 7 days,
/// with "Show all" for the rest (the spec's Questions 1); a shorter one shows whole.
pub const SHORT: usize = 8;

pub fn rows(board: &dyn Board, kept: Option<&[String]>, folded: &HashSet<String>, machines: u32) -> Vec<Row> {
    let counts = board.counts();
    let badge = |n: u32| (n > 0).then_some(n);
    let item = |place: Place, title: &str, badge: Option<u32>, tone: Tone, icon: &str| Row::Item {
        place,
        title: title.into(),
        badge,
        tone,
        icon: icon.into(),
        indent: 0,
        new: None,
        mentions: 0,
    };
    let panel = |panel: SidePanel, title: &str, badge: Option<u32>, tone: Tone, icon: &str| Row::Panel { panel, title: title.into(), badge, tone, icon: icon.into() };
    let mut items = match (board.config_load(), kept) {
        (ListLoad::Loaded, _) | (_, None) => board.sidebar_items(),
        (_, Some(kept)) => kept.to_vec(),
    };
    if items.is_empty() {
        items.push("today".into()); // SidebarLayout.shown
    }
    let mut out = vec![];
    for name in &items {
        match name.as_str() {
            // VEL-208: Today opens in a panel beside what's open, as Workflows does
            "today" => out.push(panel(SidePanel::Today, "Today", badge(counts.today_waiting), Tone::NeedsYou, "sun.horizon")),
            // their lists in panels, with their counts (MainWindow.swift:733-744's panelRows)
            "needs_you" => out.push(panel(SidePanel::NeedsYou, "Needs you", badge(crate::root::notify::needs_badge(board)), Tone::NeedsYou, "hand.point.up.left")),
            "inbox" => out.push(panel(SidePanel::Inbox, "Inbox", badge(counts.inbox_unread), Tone::Plain, "tray")),
            // the extensions manager, in a panel (PanelKind.extensions)
            "extensions" => out.push(panel(SidePanel::Extensions, "Extensions", None, Tone::Plain, "puzzlepiece.extension")),
            "pinned" => out.push(panel(SidePanel::Pinned, "Pinned", None, Tone::Plain, "pin")),
            "workflows" => out.push(panel(SidePanel::Workflows, "Workflows", None, Tone::Plain, "arrow.triangle.branch")),
            "machines" => out.push(panel(SidePanel::Machines, "Machines", badge(machines), Tone::NeedsYou, "desktopcomputer")),
            "usage" => out.push(item(Place::Telemetry, "Telemetry", None, Tone::Plain, "chart.bar.xaxis")),
            "projects" => projects_part(board, folded, &mut out),
            "board" => board_part(board, folded, &mut out),
            // Next's own screens, which the Mac app's sidebar doesn't have: only where your setting lists them
            "traces" => out.push(item(Place::Traces, "Traces", None, Tone::Plain, "point.3.connected.trianglepath.dotted")),
            "project_boards" => out.push(item(Place::Projects, "Project boards", None, Tone::Plain, "chart.bar.doc.horizontal")),
            "files" => out.push(item(Place::Files, "Files", None, Tone::Plain, "folder")),
            "terminals" => out.push(item(Place::Terminals, "Terminals", None, Tone::Plain, "apple.terminal")),
            // a word another app of yours knows and Next doesn't: left out, as the Mac app leaves out one it can't read
            _ => {}
        }
    }
    out
}

/// Projects: its heading, then each project (folding), while there are any, not indented: a `Label` row each, as the
/// places' (MainWindow.swift:768).
fn projects_part(board: &dyn Board, folded: &HashSet<String>, out: &mut Vec<Row>) {
    // dd-tasks (VEL-104, MB-537): archived boards under their own Archived heading, folded each time the app starts
    let (archived, projects): (Vec<_>, Vec<_>) = board.projects().into_iter().partition(next_board::project_writes::archived);
    if !projects.is_empty() || !archived.is_empty() {
        let f = folded.contains("projects");
        out.push(Row::Heading { id: "projects".into(), title: "Projects".into(), folded: f, count: None, unread: 0, mentions: 0 });
        if !f {
            // dd-tasks (VEL-104): the Roadmap first, as the Mac app has it (SidebarArrange.swift's projects rows)
            out.push(Row::Panel { panel: SidePanel::Roadmap, title: "Roadmap".into(), badge: None, tone: Tone::Plain, icon: "chart.bar.doc.horizontal".into() });
            let row = |p: &next_board::Project, indent: u8| {
                let name = p.work.as_option().map(|w| w.title.clone()).unwrap_or_else(|| p.key.clone());
                Row::Item { place: Place::Project(p.key.clone()), title: name, badge: None, tone: Tone::Plain, icon: p.key.clone(), indent, new: None, mentions: 0 }
            };
            out.extend(projects.iter().map(|p| row(p, 0)));
            if !archived.is_empty() {
                // its fold is the other way about: open once you've opened it (`archived` in `folded`)
                let open = folded.contains("archived");
                out.push(Row::Heading { id: "archived".into(), title: "Archived".into(), folded: !open, count: Some(archived.len()), unread: 0, mentions: 0 });
                if open {
                    out.extend(archived.iter().map(|p| row(p, 1)));
                }
            }
        }
    }
}

/// A list's channels as shown: all of a short one, or once "Show all" is on (`all:<id>` in `folded`); else its unread and
/// active ones. Then the row that shows the rest, or puts them away.
fn listed<'a>(id: &str, channels: Vec<&'a Channel>, folded: &HashSet<String>, now: i64) -> (Vec<&'a Channel>, Option<Row>) {
    let key = format!("all:{id}");
    let quiet = channels.iter().filter(|c| !sg::shows(c, now)).count();
    if channels.len() <= SHORT || quiet == 0 {
        return (channels, None);
    }
    let open = folded.contains(&key);
    let words = if open { "Show fewer".to_string() } else { format!("Show all {}", channels.len()) };
    let more = Row::Heading { id: key, title: words, folded: !open, count: None, unread: 0, mentions: 0 };
    let shown = if open { channels } else { channels.into_iter().filter(|c| sg::shows(c, now)).collect() };
    (shown, Some(more))
}

/// A channel's or a DM's row, `title` its name.
fn channel_row(c: &Channel, indent: u8, title: String) -> Row {
    let badge = |n: u32| (n > 0).then_some(n);
    Row::Item {
        place: Place::Channel(c.id.clone()),
        title,
        // a reply that mentions you counts in `mentions` alone: `unread` is the channel's own posts (VEL-195)
        badge: badge(c.unread.max(c.mentions).max(0) as u32),
        tone: if c.mentions > 0 { Tone::NeedsYou } else { Tone::Plain },
        // an SF Symbol's name, or "@" for a DM: the other member's avatar
        icon: if is_dm(c) { "@".into() } else { CHANNEL_ICON.into() },
        indent,
        new: Some(c.unread > 0 || c.mentions > 0),
        mentions: c.mentions.max(0) as u32,
    }
}

/// Home (James: what was Board; `board` in your settings): your groups (folding) with their channels, Channels (those in none), Direct messages and Browse channels, all
/// folding with it. A DM in a group is listed there.
fn board_part(board: &dyn Board, folded: &HashSet<String>, out: &mut Vec<Row>) {
    let badge = |n: u32| (n > 0).then_some(n);
    let f = folded.contains("board");
    out.push(Row::Heading { id: "board".into(), title: "Home".into(), folded: f, count: None, unread: 0, mentions: 0 });
    if f {
        return;
    }
    out.push(Row::Item {
        place: Place::Threads,
        title: "Threads".into(),
        badge: badge(next_board::followed::badge(&board.followed())),
        tone: Tone::Plain,
        icon: "bubble.left.and.bubble.right".into(),
        indent: 0,
        new: None,
        mentions: 0,
    });
    let now = next_board::unix_now();
    let channels = board.channels();
    let (me, people) = (board.me(), board.members());
    let item = |c: &Channel, indent: u8| channel_row(c, indent, if is_dm(c) { dm_title(c, &me, &people) } else { title(c) });
    let groups = board.groups();
    for g in &groups {
        let members: Vec<&Channel> =
            sg::ids(g).filter_map(|id| channels.iter().find(|c| c.id == id && c.archived_at.as_option().is_none())).collect();
        let unread = members.iter().map(|c| c.unread.max(0) as u32).sum();
        let mentions = members.iter().map(|c| c.mentions.max(0) as u32).sum();
        out.push(Row::Heading { id: format!("group:{}", g.id), title: g.name.clone(), folded: g.folded, count: Some(members.len()), unread, mentions });
        if !g.folded {
            let (shown, more) = listed(&g.id, members, folded, now);
            out.extend(shown.into_iter().map(|c| item(c, 1)));
            out.extend(more);
        }
    }
    let loose = sg::loose(&channels, &groups);
    if !loose.is_empty() {
        let lf = folded.contains("loose");
        out.push(Row::Heading { id: "loose".into(), title: "Channels".into(), folded: lf, count: Some(loose.len()), unread: 0, mentions: 0 });
        if !lf {
            let (shown, more) = listed("loose", loose, folded, now);
            out.extend(shown.into_iter().map(|c| item(c, 0)));
            out.extend(more);
        }
    }
    let dms: Vec<&Channel> = channels.iter().filter(|c| is_dm(c) && sg::group_of(&groups, &c.id).is_none()).collect();
    if !dms.is_empty() {
        out.push(Row::Label("Direct messages".into()));
        out.extend(dms.into_iter().map(|c| item(c, 0)));
    }
    out.push(Row::Panel { panel: SidePanel::Browse, title: "Browse channels".into(), badge: None, tone: Tone::Plain, icon: "magnifyingglass".into() });
}

/// A DM by who it's with, as the Mac app's SidebarChannelRow names it and draws their face (MainWindow.swift:978-984):
/// the other member by the board's name for them ("James Briggs", so the face reads JB), found by handle, else by id;
/// the channel's own title while the board doesn't know them.
fn dm_title(c: &Channel, me: &str, people: &[next_board::Member]) -> String {
    dm_member(c, me, people).map(|m| m.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| title(c))
}

/// a DM's other member, as the board knows them
fn dm_member<'a>(c: &Channel, me: &str, people: &'a [next_board::Member]) -> Option<&'a next_board::Member> {
    let r = c.members.iter().find(|m| m.name != me && m.id != me).or(c.members.first())?;
    people.iter().find(|m| !r.name.is_empty() && m.handle == r.name).or_else(|| people.iter().find(|m| !r.id.is_empty() && m.id == r.id))
}

/// Each DM's face by its channel's id: its other member's picture on this Mac (None: their initials, or it's on its
/// way: the board fetches it the first time it's asked) and whether they're an agent (a rounded square, as in posts).
/// Last, under "", yours. Read with the rows (`Root::refresh_rows`), never in a draw.
pub fn pictures(board: &dyn Board) -> HashMap<String, (Option<std::path::PathBuf>, bool)> {
    let (me, people) = (board.me(), board.members());
    let mine = people.iter().find(|m| !me.is_empty() && m.handle == me).map(|m| (String::new(), m));
    let dms = board.channels().into_iter().filter(|c| is_dm(c)).filter_map(|c| Some((c.id.clone(), dm_member(&c, &me, &people)?)));
    let agent = |m: &next_board::Member| matches!(m.kind.as_known(), Some(next_board::pb::member::Kind::KIND_AGENT | next_board::pb::member::Kind::KIND_ROBOT));
    dms.chain(mine).map(|(id, m)| (id, (next_board::files::member_picture(board, m.avatar_url.as_deref()), agent(m)))).collect()
}

/// This Mac's name among your machines once its node is set up here: agent.toml's top-level `name` (the Mac app's
/// ThisMacNode.machine(in:); its fallback to the host's name, for an agent.toml with none, isn't here). None without one.
pub fn machine_in(toml: Option<&str>) -> Option<String> {
    for line in toml?.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            return None; // past the top level
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        if key.trim() == "name" {
            let v = value.split('#').next().unwrap_or("").trim().trim_matches('"').trim();
            return (!v.is_empty()).then(|| v.to_string());
        }
    }
    None
}

/// This Mac's name, read from ~/.config/pointman/agent.toml (once, at launch, as the Mac app does).
pub fn machine_here() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    machine_in(std::fs::read_to_string(std::path::Path::new(&home).join(".config/pointman/agent.toml")).ok().as_deref())
}

/// The footer's "Mac online": this Mac's node is online (core's word, or the node's own over its local API).
pub fn mac_online(nodes: &[next_board::Node], here: Option<&str>) -> bool {
    let Some(here) = here else { return false };
    nodes.iter().any(|n| {
        let machine = n.machine.as_option().map(|m| m.name.as_str()).filter(|m| !m.is_empty()).unwrap_or(n.name.as_str());
        machine == here && n.online
    })
}

/// The next selectable row from `from` in a direction (clamped, never off the ends).
pub fn step(rows: &[Row], from: usize, by: i32) -> usize {
    let mut i = from as i32;
    loop {
        let n = i + by.signum();
        if n < 0 || n >= rows.len() as i32 {
            return i as usize;
        }
        i = n;
        if rows[i as usize].selectable() {
            return i as usize;
        }
    }
}

pub fn first(rows: &[Row]) -> usize {
    rows.iter().position(Row::selectable).unwrap_or(0)
}

pub fn last(rows: &[Row]) -> usize {
    rows.iter().rposition(Row::selectable).unwrap_or(0)
}

/// The sidebar's new scroll offset that shows a row, or None while it shows whole already (VEL-179: J past the
/// bottom left the selection out of sight). As Finder and Mail keep the selection in view: the least scroll that shows
/// it, with the row past it as context (`context`: the top of the row above it and the bottom of the row below, or its
/// own at the ends). All in the view's own unscrolled points: `view` its top and bottom, `row` the row's, `offset`
/// the scroll now (0 at the top, more negative further down), `max` how far it can scroll. A view too short for the
/// row and its context shows the row's top.
pub fn reveal(view: (f32, f32), row: (f32, f32), context: (f32, f32), offset: f32, max: f32) -> Option<f32> {
    let (top, bottom) = view;
    if row.0 + offset >= top && row.1 + offset <= bottom {
        return None;
    }
    let y = if context.1 - context.0 > bottom - top {
        top - row.0
    } else if row.0 + offset < top {
        top - context.0
    } else {
        bottom - context.1
    };
    Some(y.clamp(-max.max(0.), 0.))
}

/// The channels in the sidebar's order (your groups first), for ⌘1–9 and next/previous channel.
pub fn channel_order(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .filter_map(|r| match r {
            Row::Item { place: Place::Channel(id), .. } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::FixtureBoard;

    fn titles(rows: &[Row]) -> Vec<String> {
        rows.iter().map(|r| r.title().to_string()).collect()
    }

    #[test]
    fn the_rows_are_todays_sidebar() {
        let b = FixtureBoard::new();
        let r = rows(&b, None, &HashSet::new(), 0);
        assert_eq!(
            titles(&r),
            [
                "Today", "Inbox", "Needs you", "Pinned", "Traces", "Telemetry", "Project boards", "Files", "Workflows", "Terminals", "Machines", "Projects", "Roadmap", "Velocity", "Message Board", "Agent clients", "Go to market", "Home", "Threads",
                "pm-velocity", "Planning", "Updates", "VEL-29 shell: window and sidebar", "Spike results", "pm-pointman", "Release 18", "Node settings", "Ideas",
                "general", "Welcome", "Lunch", "random", "Every block", "Links", "Channels", "Release 17", "Release 16", "Direct messages",
                "James Briggs", "Airlane", "Browse channels"
            ]
        );
        // VEL-208: Today's row opens its panel, red while something waits on you
        assert!(matches!(r[0], Row::Panel { panel: SidePanel::Today, badge: Some(_), tone: Tone::NeedsYou, .. }));
        assert!(r.iter().all(|x| x.selectable() || matches!(x, Row::Label(_))));
    }

    /// The items are your `app.sidebar.items`, in your order (the Mac app's `ForEach(layout.shown)`): Swift's default
    /// ones when you haven't said, Today alone for none, and a word Next doesn't know left out.
    #[test]
    fn the_rows_are_your_sidebar_items_in_your_order() {
        let mut b = FixtureBoard::new();
        let top = |b: &FixtureBoard| {
            let r = rows(b, None, &HashSet::new(), 0);
            let board = r.iter().position(|x| x.title() == "Home").unwrap_or(r.len());
            titles(&r[..board]).into_iter().filter(|t| !["Velocity", "Message Board", "Agent clients", "Go to market"].contains(&t.as_str())).collect::<Vec<_>>()
        };
        b.sidebar_items = next_board::sidebar_from_config(None);
        assert_eq!(top(&b), ["Today", "Needs you", "Extensions", "Pinned", "Workflows"], "Swift's default (SidebarLayout.defaultItems)");
        assert!(matches!(rows(&b, None, &HashSet::new(), 0)[2], Row::Panel { panel: SidePanel::Extensions, .. }), "Extensions opens its panel");
        b.sidebar_items = ["today", "needs_you", "inbox", "pinned", "machines", "projects", "rota", "board"].map(String::from).to_vec();
        assert_eq!(top(&b), ["Today", "Needs you", "Inbox", "Pinned", "Machines", "Projects", "Roadmap"], "the looks set's, in its order; rota isn't Next's");
        b.sidebar_items = vec![];
        assert_eq!(titles(&rows(&b, None, &HashSet::new(), 0)), ["Today"]);
    }

    /// Until the board has read your settings, the sidebar opens on the items kept from the last launch that read them,
    /// not the defaults; once read, yours. With nothing kept (a first launch), the board's, the defaults until it reads.
    #[test]
    fn a_kept_list_opens_the_sidebar_until_your_settings_are_read() {
        let mut b = FixtureBoard::new();
        b.sidebar_items = next_board::sidebar_from_config(None);
        b.loads.insert("config".into(), ListLoad::Loading);
        let kept = ["today", "needs_you", "inbox", "pinned", "machines", "board"].map(String::from);
        let top = |b: &FixtureBoard, kept: Option<&[String]>| {
            let r = rows(b, kept, &HashSet::new(), 0);
            let board = r.iter().position(|x| x.title() == "Home").unwrap_or(r.len());
            titles(&r[..board])
        };
        assert_eq!(top(&b, Some(&kept)), ["Today", "Needs you", "Inbox", "Pinned", "Machines"], "the kept list, not the defaults");
        assert_eq!(top(&b, None), ["Today", "Needs you", "Extensions", "Pinned", "Workflows"], "a first launch: the defaults");
        b.loads.insert("config".into(), ListLoad::Failed { why: "offline".into(), offline: true });
        assert_eq!(top(&b, Some(&kept)), ["Today", "Needs you", "Inbox", "Pinned", "Machines"], "a failed read keeps the kept list");
        b.loads.remove("config");
        assert_eq!(top(&b, Some(&kept)), ["Today", "Needs you", "Extensions", "Pinned", "Workflows"], "read: yours, here the defaults");
    }

    /// Pinned and Machines open panels (the Mac app's panel rows): no place of their own, so ↑ ↓ only point at them;
    /// Machines' count is the one given, red, and none at 0.
    #[test]
    fn pinned_and_machines_are_panel_rows_with_machines_red() {
        let b = FixtureBoard::new();
        let at = |r: &[Row], t: &str| r.iter().find(|x| x.title() == t).cloned().unwrap();
        let r = rows(&b, None, &HashSet::new(), 0);
        assert_eq!(at(&r, "Pinned").panel(), Some(SidePanel::Pinned));
        assert_eq!(at(&r, "Pinned").place(), None);
        assert!(matches!(at(&r, "Machines"), Row::Panel { panel: SidePanel::Machines, badge: None, .. }));
        let r = rows(&b, None, &HashSet::new(), 3);
        assert!(matches!(at(&r, "Machines"), Row::Panel { badge: Some(3), tone: Tone::NeedsYou, .. }));
        let pinned = r.iter().position(|x| x.title() == "Pinned").unwrap();
        assert_eq!(step(&r, pinned - 1, 1), pinned, "the keys can be on it");
    }

    /// Inbox and Needs you open their lists in panels (MainWindow.swift:733-744, `panelRow(.list(.inbox))`), with their
    /// counts: the Inbox's unread plain, Needs you's red, one for each row its panel shows, its records too
    /// (AppModel.countNeedsYou, AppModel.swift:1425).
    #[test]
    fn inbox_and_needs_you_are_panel_rows_with_their_counts() {
        let b = FixtureBoard::new();
        let counts = b.counts();
        assert!(counts.inbox_unread > 0 && counts.needs_you > 0, "the fixture has some of each: {counts:?}");
        let needs = crate::root::notify::item_rows(&b, crate::root::list_panels::Which::NeedsYou).unwrap().len() as u32;
        assert!(needs > b.needs_items().len() as u32, "the fixture's Needs you has records beside its posts: {needs} rows");
        let r = rows(&b, None, &HashSet::new(), 0);
        let at = |t: &str| r.iter().find(|x| x.title() == t).cloned().unwrap();
        assert_eq!(at("Inbox"), Row::Panel { panel: SidePanel::Inbox, title: "Inbox".into(), badge: Some(counts.inbox_unread), tone: Tone::Plain, icon: "tray".into() });
        assert_eq!(
            at("Needs you"),
            Row::Panel { panel: SidePanel::NeedsYou, title: "Needs you".into(), badge: Some(needs), tone: Tone::NeedsYou, icon: "hand.point.up.left".into() },
            "as many as the panel's rows, not its posts alone"
        );
        assert_eq!(at("Inbox").place(), None, "no place of its own: ↑ ↓ only point at it");
    }

    /// The footer: this Mac's name from agent.toml's top level, and online while its node is.
    #[test]
    fn the_footer_names_this_mac_and_says_whether_its_node_is_online() {
        assert_eq!(machine_in(Some("server = \"https://pointman.ai\"\nname = \"mac-m4\"  # this Mac\n[agent]\nname = \"x\"")).as_deref(), Some("mac-m4"));
        assert_eq!(machine_in(Some("[agent]\nname = \"x\"")), None, "only the top level's");
        assert_eq!(machine_in(Some("name = \"  \"")), None);
        assert_eq!(machine_in(None), None, "no agent.toml");
        let b = FixtureBoard::new();
        let nodes = b.nodes();
        assert!(mac_online(&nodes, Some("mac-m4")));
        assert!(!mac_online(&nodes, Some("nixos")), "nixos is offline in the fixture");
        assert!(!mac_online(&nodes, None));
        assert!(!mac_online(&nodes, Some("elsewhere")));
    }

    #[test]
    fn folding_hides_what_is_under() {
        let mut b = FixtureBoard::new();
        b.fold_group("grp_3", true).unwrap();
        let mut folded: HashSet<String> = ["projects".to_string(), "loose".to_string()].into();
        let t = titles(&rows(&b, None, &folded, 0));
        assert!(!t.contains(&"Velocity".to_string()) && !t.contains(&"Release 17".to_string()) && !t.contains(&"Ideas".to_string()));
        assert!(t.contains(&"pm-pointman".to_string()) && t.contains(&"Planning".to_string()) && t.contains(&"Channels".to_string()));
        folded.insert("board".into());
        assert_eq!(titles(&rows(&b, None, &folded, 0)).last().unwrap(), "Home");
    }

    /// A long group shows its unread and active channels, then "Show all N", which shows the rest and then "Show fewer";
    /// a short one shows whole.
    #[test]
    fn a_long_group_shows_whats_new_and_show_all_shows_the_rest() {
        let now = 1_800_000_000;
        let ch = |n: i32, unread: i32, ago: i64| -> Channel {
            let mut c = FixtureBoard::new().channels()[0].clone();
            (c.id, c.unread, c.mentions) = (format!("ch_{n}"), unread, 0);
            if let Some(t) = c.last_post_at.as_option_mut() {
                t.seconds = now - ago;
            }
            c
        };
        let month = 30 * 24 * 3600;
        let all: Vec<Channel> = (0..12).map(|n| ch(n, (n == 3) as i32, if n < 2 { 60 } else { month })).collect();
        let (shown, more) = listed("grp_1", all.iter().collect(), &HashSet::new(), now);
        assert_eq!(shown.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["ch_0", "ch_1", "ch_3"], "active, and unread");
        assert_eq!(more.map(|r| r.title().to_string()).as_deref(), Some("Show all 12"));
        let (shown, more) = listed("grp_1", all.iter().collect(), &["all:grp_1".to_string()].into(), now);
        assert_eq!((shown.len(), more.map(|r| r.title().to_string()).as_deref()), (12, Some("Show fewer")));
        let (shown, more) = listed("grp_1", all.iter().take(SHORT).collect(), &HashSet::new(), now);
        assert_eq!((shown.len(), more), (SHORT, None), "a short one shows whole");
    }

    /// A reply that mentions you, in a channel with nothing new of its own: its row has the badge too, not only its
    /// group's (VEL-195), in a group or in none.
    #[test]
    fn a_mention_in_a_thread_alone_badges_the_channels_row() {
        let mut c = FixtureBoard::new().channels()[0].clone();
        (c.unread, c.mentions) = (0, 2);
        assert!(matches!(channel_row(&c, 1, String::new()), Row::Item { badge: Some(2), mentions: 2, tone: Tone::NeedsYou, new: Some(true), .. }));
        c.mentions = 0;
        assert!(matches!(channel_row(&c, 1, String::new()), Row::Item { badge: None, mentions: 0, new: Some(false), .. }));
    }

    /// A DM you've put in a group is listed there, not under Direct messages.
    #[test]
    fn a_dm_in_a_group_is_listed_there() {
        let mut b = FixtureBoard::new();
        b.move_channel("ch_35001", Some("grp_1"), None).unwrap();
        let t = titles(&rows(&b, None, &HashSet::new(), 0));
        let at = |w: &str| t.iter().position(|x| x == w).unwrap();
        assert_eq!(at("James Briggs"), at("general") + 1);
        assert_eq!(at("Airlane"), at("Direct messages") + 1);
    }

    #[test]
    fn stepping_skips_labels_and_stops_at_the_ends() {
        let b = FixtureBoard::new();
        let r = rows(&b, None, &HashSet::new(), 0);
        let dm = r.iter().position(|x| x.title() == "Direct messages").unwrap();
        assert_eq!(step(&r, dm - 1, 1), dm + 1);
        assert_eq!(step(&r, dm + 1, -1), dm - 1);
        assert_eq!(step(&r, 0, -1), 0);
        assert_eq!(step(&r, last(&r), 1), last(&r));
        assert_eq!(r[last(&r)].panel(), Some(SidePanel::Browse));
        assert_eq!(first(&r), 0);
    }

    /// VEL-179: rows of 32 in a view from 100 to 300, so rows 0–5 (0..192) show at the top: a row in view doesn't scroll,
    /// one past the bottom scrolls just enough to show it and the row below it, one past the top just enough for it and
    /// the row above, never past the ends; a view shorter than a row and its context shows the row's top.
    #[test]
    fn revealing_a_row_scrolls_the_least_with_a_row_of_context() {
        let row = |i: f32| (100. + 32. * i, 132. + 32. * i);
        let ctx = |i: f32| (row(i - 1.).0, row(i + 1.).1);
        let max = 32. * 20. - 200.;
        assert_eq!(reveal((100., 300.), row(5.), ctx(5.), 0., max), None, "in view");
        assert_eq!(reveal((100., 300.), row(0.), (row(0.).0, row(1.).1), 0., max), None, "the first, at the top");
        // row 6 (292..324) is cut by the bottom: show it and row 7 (to 356)
        assert_eq!(reveal((100., 300.), row(6.), ctx(6.), 0., max), Some(-56.));
        // scrolled down by 320, row 9 (388..420, shown at 68..100) is above the view: show it and row 8 (from 356)
        assert_eq!(reveal((100., 300.), row(9.), ctx(9.), -320., max), Some(-256.));
        // the last row and nothing below it: the end of the list, not past it
        assert_eq!(reveal((100., 300.), row(19.), (row(18.).0, row(19.).1), 0., max), Some(-440.));
        assert_eq!(reveal((100., 300.), row(10.), ctx(10.), 0., 10.), Some(-10.), "clamped to how far it scrolls");
        assert_eq!(reveal((100., 150.), row(6.), ctx(6.), 0., max), Some(-192.), "too short: the row's top");
    }

    /// A DM's row is who it's with, by the board's name for them (SidebarChannelRow), so its face has their initials;
    /// the channel's own title while the board doesn't know them.
    #[test]
    fn a_dms_row_is_named_for_who_its_with() {
        let b = FixtureBoard::new();
        let r = rows(&b, None, &HashSet::new(), 0);
        let at = r.iter().position(|x| x.title() == "Direct messages").unwrap();
        assert_eq!(titles(&r[at + 1..at + 3]), ["James Briggs", "Airlane"]);
        let airlane = b.channels().into_iter().find(|c| c.id == "ch_36001").unwrap();
        assert_eq!(dm_title(&airlane, &b.me(), &b.members()), "Airlane");
        assert_eq!(dm_title(&airlane, &b.me(), &[]), "airlane", "not on the board: the channel's own title");
    }

    /// A DM with an agent has the agent's rounded square, one with a person their circle (VEL-223).
    #[test]
    fn an_agents_dm_has_an_agents_face() {
        let p = pictures(&FixtureBoard::new());
        assert_eq!(p.get("ch_36001").map(|f| f.1), Some(true), "airlane");
        assert_eq!(p.get("ch_35001").map(|f| f.1), Some(false), "james");
    }

    #[test]
    fn channel_order_is_groups_first() {
        let b = FixtureBoard::new();
        assert_eq!(
            channel_order(&rows(&b, None, &HashSet::new(), 0)),
            ["ch_28818", "ch_17421", "ch_30001", "ch_30002", "ch_31001", "ch_31002", "ch_31003", "ch_32001", "ch_32002", "ch_30003", "ch_33001", "ch_34001", "ch_34002", "ch_35001", "ch_36001"]
        );
    }
}
