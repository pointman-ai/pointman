//! The sidebar's rows, as today's Mac app has them (macos/MessageBoardMac/Views/MainWindow.swift, Sidebar): Today,
//! Inbox, Needs you, Pinned, the screens, Machines, then Projects (each project, folding), then Board: your groups
//! (folding) with their channels, the channels in none, and Direct messages. A pure model: the view draws it, the keys
//! and the accessibility tree read it.

use std::collections::HashSet;

use next_board::{Board, is_dm, title};

/// Where the sidebar can take the middle column.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Today,
    Inbox,
    NeedsYou,
    /// the trace navigator (agents' work, by thread)
    Traces,
    /// the telemetry board
    Telemetry,
    /// the projects screens (next-projects): the list, a board, a task, the Gantt
    Projects,
    /// the files screens (next-files): a thread's files, the Mac's folder, a file's page
    Files,
    /// the workflows screens (next-workflows)
    Workflows,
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
    /// your pinned posts and side threads (MB-624)
    Pinned,
    /// your machines, red while something's wrong with one
    Machines,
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

/// The rows, top to bottom, for what's folded. `machines` is Machines' count (next_machines::badge_of: what's wrong now,
/// failed runs since you last looked), red as the Mac app's.
pub fn rows(board: &dyn Board, folded: &HashSet<String>, machines: u32) -> Vec<Row> {
    let counts = board.counts();
    let badge = |n: u32| (n > 0).then_some(n);
    let mut out = vec![
        Row::Item { place: Place::Today, title: "Today".into(), badge: badge(counts.today_waiting), tone: Tone::NeedsYou, icon: "sun.horizon".into(), indent: 0, new: None, mentions: 0 },
        Row::Item { place: Place::Inbox, title: "Inbox".into(), badge: badge(counts.inbox_unread), tone: Tone::Plain, icon: "tray".into(), indent: 0, new: None, mentions: 0 },
        Row::Item { place: Place::NeedsYou, title: "Needs you".into(), badge: badge(counts.needs_you), tone: Tone::NeedsYou, icon: "hand.point.up.left".into(), indent: 0, new: None, mentions: 0 },
        Row::Panel { panel: SidePanel::Pinned, title: "Pinned".into(), badge: None, tone: Tone::Plain, icon: "pin".into() },
        Row::Item { place: Place::Traces, title: "Traces".into(), badge: None, tone: Tone::Plain, icon: "point.3.connected.trianglepath.dotted".into(), indent: 0, new: None, mentions: 0 },
        Row::Item { place: Place::Telemetry, title: "Telemetry".into(), badge: None, tone: Tone::Plain, icon: "chart.bar.xaxis".into(), indent: 0, new: None, mentions: 0 },
        Row::Item { place: Place::Projects, title: "Project boards".into(), badge: None, tone: Tone::Plain, icon: "chart.bar.doc.horizontal".into(), indent: 0, new: None, mentions: 0 },
        Row::Item { place: Place::Files, title: "Files".into(), badge: None, tone: Tone::Plain, icon: "folder".into(), indent: 0, new: None, mentions: 0 },
        Row::Item { place: Place::Workflows, title: "Workflows".into(), badge: None, tone: Tone::Plain, icon: "arrow.triangle.branch".into(), indent: 0, new: None, mentions: 0 },
        Row::Item { place: Place::Terminals, title: "Terminals".into(), badge: None, tone: Tone::Plain, icon: "apple.terminal".into(), indent: 0, new: None, mentions: 0 },
        Row::Panel { panel: SidePanel::Machines, title: "Machines".into(), badge: badge(machines), tone: Tone::NeedsYou, icon: "desktopcomputer".into() },
    ];
    let projects = board.projects();
    if !projects.is_empty() {
        let f = folded.contains("projects");
        out.push(Row::Heading { id: "projects".into(), title: "Projects".into(), folded: f, count: None, unread: 0, mentions: 0 });
        if !f {
            for p in &projects {
                let name = p.work.as_option().map(|w| w.title.clone()).unwrap_or_else(|| p.key.clone());
                out.push(Row::Item { place: Place::Project(p.key.clone()), title: name, badge: None, tone: Tone::Plain, icon: p.key.clone(), indent: 1, new: None, mentions: 0 });
            }
        }
    }
    let f = folded.contains("board");
    out.push(Row::Heading { id: "board".into(), title: "Board".into(), folded: f, count: None, unread: 0, mentions: 0 });
    if !f {
        let channels = board.channels();
        let item = |c: &next_board::Channel, indent: u8| Row::Item {
            place: Place::Channel(c.id.clone()),
            title: title(c),
            badge: badge(c.unread.max(0) as u32),
            tone: if c.mentions > 0 { Tone::NeedsYou } else { Tone::Plain },
            // an SF Symbol's name (Swift's), or "@" for a DM: the other member's avatar
            icon: if is_dm(c) { "@".into() } else { "number".into() },
            indent,
            new: Some(c.unread > 0),
            mentions: c.mentions.max(0) as u32,
        };
        let mut grouped: HashSet<&str> = HashSet::new();
        for g in board.groups() {
            let members: Vec<&next_board::Channel> =
                g.channels.iter().filter_map(|id| channels.iter().find(|c| &c.id == id)).collect();
            for m in &members {
                grouped.insert(&m.id);
            }
            let gid = format!("group:{}", g.name);
            let gf = folded.contains(&gid);
            let unread = members.iter().map(|c| c.unread.max(0) as u32).sum();
            let mentions = members.iter().map(|c| c.mentions.max(0) as u32).sum();
            out.push(Row::Heading { id: gid, title: g.name.clone(), folded: gf, count: Some(members.len()), unread, mentions });
            if !gf {
                out.extend(members.iter().map(|c| item(c, 1)));
            }
        }
        out.extend(channels.iter().filter(|c| !is_dm(c) && !grouped.contains(c.id.as_str())).map(|c| item(c, 0)));
        let dms: Vec<&next_board::Channel> = channels.iter().filter(|c| is_dm(c)).collect();
        if !dms.is_empty() {
            out.push(Row::Label("Direct messages".into()));
            out.extend(dms.into_iter().map(|c| item(c, 0)));
        }
    }
    out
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
        let r = rows(&b, &HashSet::new(), 0);
        assert_eq!(
            titles(&r),
            [
                "Today", "Inbox", "Needs you", "Pinned", "Traces", "Telemetry", "Project boards", "Files", "Workflows", "Terminals", "Machines", "Projects", "Velocity", "Message Board", "Agent clients", "Go to market", "Board",
                "Work", "pm-velocity", "pm-pointman", "Team", "general", "random", "releases", "Direct messages",
                "james-briggs", "airlane"
            ]
        );
        assert!(matches!(r[0], Row::Item { badge: Some(_), tone: Tone::NeedsYou, .. }));
        assert!(r.iter().all(|x| x.selectable() || matches!(x, Row::Label(_))));
    }

    /// Pinned and Machines open panels (the Mac app's panel rows): no place of their own, so ↑ ↓ only point at them;
    /// Machines' count is the one given, red, and none at 0.
    #[test]
    fn pinned_and_machines_are_panel_rows_with_machines_red() {
        let b = FixtureBoard::new();
        let at = |r: &[Row], t: &str| r.iter().find(|x| x.title() == t).cloned().unwrap();
        let r = rows(&b, &HashSet::new(), 0);
        assert_eq!(at(&r, "Pinned").panel(), Some(SidePanel::Pinned));
        assert_eq!(at(&r, "Pinned").place(), None);
        assert!(matches!(at(&r, "Machines"), Row::Panel { panel: SidePanel::Machines, badge: None, .. }));
        let r = rows(&b, &HashSet::new(), 3);
        assert!(matches!(at(&r, "Machines"), Row::Panel { badge: Some(3), tone: Tone::NeedsYou, .. }));
        let pinned = r.iter().position(|x| x.title() == "Pinned").unwrap();
        assert_eq!(step(&r, pinned - 1, 1), pinned, "the keys can be on it");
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
        let b = FixtureBoard::new();
        let mut folded: HashSet<String> = ["projects".to_string(), "group:Team".to_string()].into();
        let t = titles(&rows(&b, &folded, 0));
        assert!(!t.contains(&"Velocity".to_string()) && !t.contains(&"general".to_string()));
        assert!(t.contains(&"Team".to_string()) && t.contains(&"pm-velocity".to_string()));
        folded.insert("board".into());
        assert_eq!(titles(&rows(&b, &folded, 0)).last().unwrap(), "Board");
    }

    #[test]
    fn stepping_skips_labels_and_stops_at_the_ends() {
        let b = FixtureBoard::new();
        let r = rows(&b, &HashSet::new(), 0);
        let dm = r.iter().position(|x| x.title() == "Direct messages").unwrap();
        assert_eq!(step(&r, dm - 1, 1), dm + 1);
        assert_eq!(step(&r, dm + 1, -1), dm - 1);
        assert_eq!(step(&r, 0, -1), 0);
        assert_eq!(step(&r, last(&r), 1), last(&r));
        assert_eq!(first(&r), 0);
    }

    #[test]
    fn channel_order_is_groups_first() {
        let b = FixtureBoard::new();
        assert_eq!(channel_order(&rows(&b, &HashSet::new(), 0)), ["ch_2", "ch_3", "ch_1", "ch_5", "ch_4", "ch_10", "ch_11"]);
    }
}
