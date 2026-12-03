//! An agent arranges this Mac's screen (VEL-85; docs/dev/panes.md, "Agents drive panes"; Swift's LayoutSync). What
//! it opens in this device's layout (open_pane: a web page, a thread, a project, one of the lists, a shell, an
//! extension's pane, a file, a task) opens here in a panel of its own beside the panels, beside the thread it names
//! when a panel shows that thread; what it closes (close_pane) closes that panel. The panel you're in keeps the focus
//! and the keys. A panel an agent opened that you close goes from core's layout too (`Board::arranged_closed`), so
//! the agent's read_pane_layout says what's on your screen. Your settings say whether agents may at all (next-live
//! holds back what they don't allow).
//!
//! Which panel was opened for which pane is this window's, kept beside it (`Opened`), not saved: after a relaunch the
//! kept panels whose spec says an agent opened them are taken as this window's again (`adopt_kept`, MB-1065), so the
//! launch's layout read doesn't open them twice and closing one takes it from core's layout.

use std::collections::{HashMap, HashSet};

use gpui::{Context, Entity, Global, Window, WindowId};
use next_board::arranged::{self as layout, Arranged};
use serde_json::{Map, Value, json};

use super::*;
use crate::page::{PageEvent, PagePanel, PageSpec, web_link};

/// One panel opened here for an agent's pane.
#[derive(Clone, Debug)]
struct Entry {
    /// what the pane is (`arranged::key`)
    key: String,
    /// its panel's key (`panel:7`)
    panel: String,
    /// the pane as the layout had it
    spec: Map<String, Value>,
}

/// The panels opened for agents' panes, window by window.
#[derive(Default)]
struct Opened(HashMap<WindowId, Vec<Entry>>);

impl Global for Opened {}

/// What an agent's pane opens as here.
#[derive(Clone, Debug, PartialEq)]
pub enum Opens {
    /// a web page: `{kind: "page", url, thread?}`
    Page(Map<String, Value>),
    /// one of the app's own panels, as the Mac app keeps its content (kept.rs reads it)
    Own(Map<String, Value>),
    /// an extension's pane: its spec (extension, open, target)
    Extension(Map<String, Value>),
    /// a file on the board: its spec (asset, version, seek, thread)
    File(Map<String, Value>),
    /// a task's card: its id or ref
    Item(String),
    /// nothing Next opens yet: what it is, in words
    Not(String),
}

fn word<'a>(spec: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    spec.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// a number a layout gives as `ch_40`, `40` or 40
fn number(spec: &Map<String, Value>, k: &str, prefix: &str) -> Option<i64> {
    match spec.get(k)? {
        Value::String(s) => s.strip_prefix(prefix).unwrap_or(s).parse().ok(),
        v => v.as_i64(),
    }
}

/// The channel a pane names (`ch_40`), for where it goes.
pub fn thread_of(spec: &Map<String, Value>) -> Option<String> {
    // a layout's `channel`, or a kept panel's number (its `thread`, kept.rs)
    number(spec, "channel", "ch_").or_else(|| number(spec, "thread", "ch_")).map(|n| format!("ch_{n}"))
}

/// What a layout's pane opens as here, as Swift's PanelLayoutBridge.mapped reads it.
pub fn opens(spec: &Map<String, Value>) -> Opens {
    let kind = word(spec, "kind").unwrap_or(if spec.contains_key("extension") { "extension" } else { "" });
    let own = |v: Value| Opens::Own(v.as_object().cloned().unwrap_or_default());
    // MB-1007: a trace is core's, and so is the retired Trace extension's pane an agent may still name
    if let Some(c) = crate::kept::core_trace(spec).as_ref().and_then(crate::kept::content) {
        return Opens::Own(c);
    }
    match kind {
        "page" => match word(spec, "url").and_then(web_link) {
            Some(_) => Opens::Page(spec.clone()),
            None => Opens::Not("a page that isn't a web link".into()),
        },
        // github's view pane is gone (github 0.6.0): its link opens as a page
        "extension" if word(spec, "extension") == Some("github") && word(spec, "open") == Some("view") => {
            match spec.get("target").and_then(|t| t.get("url")).and_then(Value::as_str).and_then(web_link) {
                Some(url) => {
                    let mut p = json!({"kind": "page", "url": url});
                    if let Some(t) = spec.get("channel") {
                        p["channel"] = t.clone();
                    }
                    Opens::Page(p.as_object().cloned().unwrap_or_default())
                }
                None => Opens::Extension(spec.clone()),
            }
        }
        "extension" => Opens::Extension(spec.clone()),
        "asset" => Opens::File(spec.clone()),
        "item" => match word(spec, "item") {
            Some(i) => Opens::Item(i.to_string()),
            None => Opens::Not("a task".into()),
        },
        // a panel keeps a channel as its `thread` and a thread in it as its `root` (kept.rs)
        "channel" => match (number(spec, "channel", "ch_"), number(spec, "thread", "post_")) {
            (Some(t), Some(r)) => own(json!({"kind": "thread", "thread": t, "root": r})),
            (Some(t), None) => own(json!({"kind": "thread", "thread": t})),
            _ => Opens::Not("a channel".into()),
        },
        "project" if spec.get("roadmap") == Some(&Value::Bool(true)) => own(json!({"kind": "project", "roadmap": true})),
        "project" => match word(spec, "project") {
            Some(p) => own(json!({"kind": "project", "project": p})),
            None => own(json!({"kind": "project"})),
        },
        "inbox" if word(spec, "list") == Some("usage") => Opens::Not("Telemetry".into()),
        "inbox" => match word(spec, "list") {
            Some(l) => own(json!({"kind": "inbox", "list": l})),
            None => own(json!({"kind": "inbox"})),
        },
        "extensions" => match word(spec, "listing") {
            Some(l) => own(json!({"kind": "extensions", "listing": l})),
            None => own(json!({"kind": "extensions"})),
        },
        "terminal" => own(json!({"kind": "terminal", "pane": spec})),
        "" => Opens::Not("a pane".into()),
        k => Opens::Not(format!("a {k} pane")),
    }
}

impl Root {
    fn opened<'a>(&self, cx: &'a mut gpui::App) -> &'a mut Vec<Entry> {
        cx.default_global::<Opened>().0.entry(self.window_id).or_default()
    }

    /// VEL-103: the agent's pane panel `panel` was opened for, as the layout had it (who opened it with it), so this
    /// device's saves keep it and core doesn't read the agent's pane as gone.
    pub(super) fn arranged_spec(&self, panel: &str, cx: &gpui::App) -> Option<Map<String, Value>> {
        cx.try_global::<Opened>()?.0.get(&self.window_id)?.iter().find(|e| e.panel == panel).map(|e| e.spec.clone())
    }

    /// MB-1065: the panels kept from before a relaunch (`tree`, as kept) that an agent opened, by their kept spec: this
    /// window's, as if opened now. The launch's first layout read takes the one already on a pane rather than opening it
    /// again (`open_arranged`), and closing one takes it from core's layout (`sync_arranged`), as for one opened now.
    pub(super) fn adopt_kept(&mut self, tree: &SNode, cx: &mut gpui::App) {
        let mut kept = vec![];
        crate::layout_bridge::leaves(tree, &mut kept);
        let found: Vec<Entry> = self
            .panels
            .tiles
            .leaves()
            .iter()
            .filter_map(|t| {
                let id = self.panels.ids.get(&t.id)?;
                let spec = crate::layout_bridge::spec(Some(kept.iter().find(|p| &p.id == id)?.content.as_ref()?));
                layout::opened_by(&spec)?;
                Some(Entry { key: layout::key(&spec), panel: t.content.key()?, spec })
            })
            .collect();
        let list = self.opened(cx);
        for e in found {
            if !list.iter().any(|o| o.panel == e.panel) {
                list.push(e);
            }
        }
    }

    /// Every poll, with the window (main.rs): a panel an agent opened that you closed since goes from core's layout;
    /// what agents changed on this Mac's screen, followed.
    pub fn sync_arranged(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown: HashSet<String> = self.panels.tiles.leaves().iter().filter_map(|t| t.content.key()).collect();
        let gone: Vec<Entry> = {
            let list = self.opened(cx);
            let (gone, kept): (Vec<Entry>, Vec<Entry>) = list.drain(..).partition(|e| !shown.contains(&e.panel));
            *list = kept;
            gone
        };
        for e in gone {
            self.board.borrow_mut().arranged_closed(&e.spec);
        }
        // an agent's shell the board has opened since: its panel shows it
        let entries = self.opened(cx).clone();
        for e in entries {
            let Some(id) = self.board.borrow().agent_shell(&e.spec) else { continue };
            let v = match self.panels.held.get(&e.panel) {
                Some(Panel::Terminal(v, _)) => v.clone(),
                _ => continue,
            };
            terminals::panel_wait_for(&v, &id, cx);
        }
        let changes = self.board.borrow_mut().take_arranged();
        if changes.is_empty() {
            return;
        }
        for c in changes {
            match c {
                Arranged::Open { spec, by } => {
                    self.open_arranged(&spec, &by, window, cx);
                }
                Arranged::Close { spec } => self.close_arranged(&spec, window, cx),
            }
        }
        cx.notify();
    }

    /// A page panel shown on the link `spec` names: its tile and key.
    fn page_tile(&self, spec: &Map<String, Value>, cx: &gpui::App) -> Option<(TileId, String)> {
        let url = word(spec, "url").and_then(web_link)?;
        self.panels.tiles.leaves().iter().find_map(|t| {
            let key = t.content.key()?;
            match self.panels.held.get(&key) {
                Some(Panel::Page(v)) if v.read(cx).url() == url => Some((t.id, key)),
                _ => None,
            }
        })
    }

    /// The tile showing panel `key`.
    fn tile_of(&self, key: &str) -> Option<TileId> {
        self.panels.tiles.leaves().iter().find(|t| t.content.key().as_deref() == Some(key)).map(|t| t.id)
    }

    /// A panel showing thread `thread`: the window's own thread panel while it's on it, or one of its own.
    pub(super) fn thread_tile(&self, thread: &str) -> Option<TileId> {
        let window_on = self.current_thread().as_deref() == Some(thread);
        self.panels.tiles.leaves().iter().find_map(|t| {
            let on = match t.content.key().and_then(|k| self.panels.held.get(&k)) {
                Some(Panel::Thread(None)) => window_on,
                Some(Panel::Thread(Some(s))) => s.thread.as_deref() == Some(thread),
                _ => false,
            };
            on.then_some(t.id)
        })
    }

    /// `panel` in a new tile beside the focused one, on its roomier side: its tile and key. (Crate-wide: a run row's
    /// terminal button opens its agent's session beside the thread, thread_writes.rs.)
    pub(crate) fn put_beside(&mut self, panel: Panel) -> (TileId, String) {
        let axis = self.room_for_new();
        let tile = self.panels.tiles.split(axis);
        let key = self.panels.fresh_key();
        self.panels.held.insert(key.clone(), panel);
        self.panels.tiles.set_content(tile, Content::Host(key.clone()));
        self.panels.pickers.remove(&tile);
        (tile, key)
    }

    /// A page panel for `spec`: a click in its page gives it the focus and the keys.
    pub(super) fn page_panel(&mut self, spec: &Map<String, Value>, window: &mut Window, cx: &mut Context<Self>) -> Option<Panel> {
        let s = PageSpec::of(spec)?;
        let v: Entity<PagePanel> = cx.new(|cx| PagePanel::new(s, cx));
        next_ui::a11y::add_screen_for(cx, self.window_id, &v);
        cx.subscribe_in(&v, window, |r: &mut Root, v, e: &PageEvent, window, cx| match e {
            // into the reply of the thread it was opened from, else the window's (page_links.rs)
            PageEvent::AddToChat { pick, page } => {
                let thread = v.read(cx).thread().map(str::to_string).or_else(|| r.current_thread());
                r.add_to_reply(thread, pick, page, window, cx);
            }
            PageEvent::Clicked => {
                let tile = r.panels.tiles.leaves().iter().find(|t| matches!(t.content.key().and_then(|k| r.panels.held.get(&k)), Some(Panel::Page(p)) if p == v)).map(|t| t.id);
                if let Some(tile) = tile
                    && r.panels.tiles.focused != tile
                {
                    r.panels.tiles.focus(tile);
                    r.enter_panel(false, window, cx);
                    cx.notify();
                }
            }
        })
        .detach();
        Some(Panel::Page(v))
    }

    /// One of the app's own panels for what a layout says it holds (kept_tree's, for the kinds an agent opens).
    fn own_panel(&mut self, content: Map<String, Value>, window: &mut Window, cx: &mut Context<Self>) -> Option<(Panel, Option<String>, What)> {
        let what = kept::what(Some(&content));
        let panel = match &what {
            What::Thread(t) => Panel::Thread(Some(self.kept_slot(t.clone(), window, cx))),
            What::Side(t, r) => Panel::Side(self.make_side(t, r, window, cx)),
            What::Project(p) => {
                let made = self.make_panel(Kind::Project, window, cx)?;
                if let (Panel::Project(v), Some(p)) = (&made, p) {
                    v.update(cx, |v, cx| v.open_project(p, cx));
                    if v.read(cx).open_key().is_none() {
                        // its board hasn't loaded yet: it opens when it has (sync_board)
                        return Some((made, Some(p.clone()), what.clone()));
                    }
                }
                made
            }
            // dd-tasks (VEL-104): a Project panel on the Roadmap
            What::Roadmap => {
                let made = self.make_panel(Kind::Project, window, cx)?;
                if let Panel::Project(v) = &made {
                    v.update(cx, |v, cx| v.open_roadmap(cx));
                }
                made
            }
            What::Workflows => self.make_panel(Kind::Workflows, window, cx)?,
            What::Today if self.today_tile().is_some() => return None,
            What::Today => self.make_panel(Kind::Today, window, cx)?,
            What::Extensions(listing) => {
                let made = self.make_panel(Kind::Extensions, window, cx)?;
                if let (Panel::Extensions(v), Some(l)) = (&made, listing) {
                    v.update(cx, |v, cx| v.open_listing(l, cx));
                }
                made
            }
            What::Pinned => self.make_panel(Kind::Pinned, window, cx)?,
            What::Machines => self.make_panel(Kind::Machines, window, cx)?,
            What::Telemetry => self.make_panel(Kind::Usage, window, cx)?,
            What::Rota(src) => self.pane_panel(super::rota_spec(src.as_deref()), None, window, cx),
            What::Inbox => self.make_panel(Kind::Inbox, window, cx)?,
            What::NeedsYou => self.make_panel(Kind::NeedsYou, window, cx)?,
            What::Terminal(_) => self.terminal_panel(Some(content), window, cx)?,
            _ => return None,
        };
        Some((panel, None, what))
    }

    /// Opens what an agent (`by`) put on this Mac's screen, beside the thread it names if a panel shows it, else beside
    /// the focused panel; the focused panel stays so. Its tile, or None when Next doesn't open that yet (the status line
    /// says so).
    pub fn open_arranged(&mut self, spec: &Map<String, Value>, by: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<TileId> {
        let key = layout::key(spec);
        if let Some(e) = self.opened(cx).iter().find(|e| e.key == key).cloned()
            && let Some(tile) = self.tile_of(&e.panel)
        {
            return Some(tile);
        }
        let thread = thread_of(spec);
        let before = self.panels.tiles.focused;
        let keys = window.focused(cx);
        // why something of it didn't go, said in place of "arranged your panes"
        let mut why: Option<String> = None;
        if let Some(t) = thread.as_deref().and_then(|t| self.thread_tile(t)) {
            self.panels.tiles.focus(t);
        }
        let made: Option<(TileId, String)> = match opens(spec) {
            // a page panel already on that link (one kept from before, or opened by hand) is the one: no second
            Opens::Page(s) if crate::page::panes_on() => match self.page_tile(&s, cx) {
                Some(shown) => Some(shown),
                None => self.page_panel(&s, window, cx).map(|p| self.put_beside(p)),
            },
            // page panels switched off: the page opens in your browser
            Opens::Page(s) => {
                if let Some(url) = word(&s, "url") {
                    cx.open_url(url);
                    self.status = format!("@{by} opened {} for you, in your browser", crate::page::host(url).unwrap_or_else(|| url.to_string()));
                }
                None
            }
            Opens::Own(c) => {
                // a shell an agent asked to type in: opened here at once, signed by this Mac (its panel shows it once
                // it's open); one that can't be says why
                if spec.get("kind").and_then(Value::as_str) == Some("terminal")
                    && spec.get("terminal").and_then(|t| t.get("driver")).is_some()
                    && let Err(e) = self.board.borrow_mut().open_agent_shell(spec)
                {
                    why = Some(format!("@{by}'s shell: {e}"));
                }
                self.own_panel(c, window, cx).map(|(p, wants, what)| {
                let (tile, k) = self.put_beside(p);
                if let Some(project) = wants {
                    self.panels.wants.insert(k.clone(), project);
                }
                // a thread's or project's spec, kept as a kept layout's is: a workflow's instructions show over it
                if matches!(what, What::Thread(_) | What::Project(_)) {
                    self.panels.specs.insert(k.clone(), (what, spec.clone()));
                }
                (tile, k)
            })
            }
            Opens::Extension(s) => self.extension_arranged(&s, thread.as_deref(), window, cx),
            Opens::File(s) => self.file_arranged(&s, thread.as_deref(), window, cx),
            Opens::Item(i) => self.item_arranged(&i, window, cx),
            Opens::Not(what) => {
                self.status = format!("@{by} opened {what} for you: Pointman Next can't show that yet");
                None
            }
        };
        // the panel you were in keeps the focus, and whatever had the keys has them again (a panel's opener may take them)
        if self.panels.tiles.leaves().iter().any(|t| t.id == before) {
            self.panels.tiles.focus(before);
        }
        if let Some(k) = keys
            && !k.is_focused(window)
        {
            window.focus(&k);
        }
        let (tile, panel) = made?;
        self.opened(cx).push(Entry { key, panel, spec: spec.clone() });
        self.status = why.unwrap_or_else(|| format!("@{by} arranged your panes"));
        Some(tile)
    }

    /// Closes the panel an agent's pane opened here. One this window didn't open (kept from before a relaunch): a page
    /// panel on the same link.
    pub fn close_arranged(&mut self, spec: &Map<String, Value>, window: &mut Window, cx: &mut Context<Self>) {
        let key = layout::key(spec);
        let entry = {
            let list = self.opened(cx);
            list.iter().position(|e| e.key == key).map(|i| list.remove(i))
        };
        let tile = match entry {
            Some(e) => self.tile_of(&e.panel),
            None => {
                let url = match opens(spec) {
                    Opens::Page(s) => word(&s, "url").map(str::to_string),
                    _ => None,
                };
                url.and_then(|u| {
                    self.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
                        Some(Panel::Page(v)) if v.read(cx).url() == u => Some(t.id),
                        _ => None,
                    })
                })
            }
        };
        let Some(tile) = tile else { return };
        if !self.close_panel(Some(tile), window, cx) {
            // the window's last panel: What goes here? again, as Esc leaves an empty one
            if let Some(k) = self.panels.key_of(tile) {
                self.panels.held.remove(&k);
            }
            self.panels.tiles.set_content(tile, Content::Empty);
            self.panels.pickers.insert(tile, Picker::default());
        }
    }

    /// An extension's pane: a pane panel (VEL-89's), which asks core to open the pane (`Board::open_pane`) while the
    /// board lists none that's it.
    fn extension_arranged(&mut self, spec: &Map<String, Value>, thread: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Option<(TileId, String)> {
        let tile = self.open_pane_panel(spec, thread, window, cx)?;
        Some((tile, self.panels.key_of(tile)?))
    }

    /// A file on the board, at the version and place the layout says (`asset: 2610`, `version: 70`, `seek`): a file
    /// panel (VEL-86's).
    fn file_arranged(&mut self, spec: &Map<String, Value>, thread: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Option<(TileId, String)> {
        let (file, version, seek) = file_of(spec)?;
        let tile = self.open_file_panel(&file, version, seek, thread, window, cx)?;
        Some((tile, self.panels.key_of(tile)?))
    }

    /// A task's card (`item: "VEL-51"`): a task panel (VEL-86's).
    fn item_arranged(&mut self, item: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<(TileId, String)> {
        let tile = self.open_item_panel(item, window, cx)?;
        Some((tile, self.panels.key_of(tile)?))
    }
}

/// A layout's file pane as a file panel opens it: Next's file id (`file_2610`, from `asset_2610` or 2610), its version
/// (`ver_70`, from 70) and where in it (seconds).
pub fn file_of(spec: &Map<String, Value>) -> Option<(String, Option<String>, Option<f64>)> {
    let n = number(spec, "asset", "asset_").or_else(|| number(spec, "asset", "file_"))?;
    let version = number(spec, "version", "ver_").map(|v| format!("ver_{v}"));
    let seek = spec.get("seek").and_then(Value::as_f64).filter(|s| s.is_finite() && *s >= 0.);
    Some((format!("file_{n}"), version, seek))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn each_kind_of_pane_opens_as_the_mac_app_maps_it() {
        let page = m(json!({"kind": "page", "url": "https://github.com/pointman-ai/pointman/pull/42", "channel": "ch_28818", "opened_by": "velocity"}));
        assert_eq!(opens(&page), Opens::Page(page.clone()));
        assert_eq!(opens(&m(json!({"kind": "page", "url": "file:///etc/hosts"}))), Opens::Not("a page that isn't a web link".into()));
        let gh = m(json!({"kind": "extension", "extension": "github", "open": "view", "target": {"url": "https://github.com/a/b"}, "channel": "ch_9"}));
        assert_eq!(opens(&gh), Opens::Page(m(json!({"kind": "page", "url": "https://github.com/a/b", "channel": "ch_9"}))), "github's view pane is a page now");
        let linear = m(json!({"kind": "extension", "extension": "linear", "open": "board", "target": {"project": "ALA"}}));
        assert_eq!(opens(&linear), Opens::Extension(linear.clone()));
        let bare = m(json!({"extension": "linear", "open": "board"}));
        assert_eq!(opens(&bare), Opens::Extension(bare.clone()), "an extension's pane with no kind");
        let asset = m(json!({"kind": "asset", "asset": "asset_2610", "version": 70}));
        assert_eq!(opens(&asset), Opens::File(asset.clone()));
        assert_eq!(opens(&m(json!({"kind": "item", "item": "VEL-51"}))), Opens::Item("VEL-51".into()));
        assert_eq!(opens(&m(json!({"kind": "channel", "channel": "ch_28818"}))), Opens::Own(m(json!({"kind": "thread", "thread": 28818}))));
        assert_eq!(opens(&m(json!({"kind": "channel", "channel": "ch_28818", "thread": "post_46602"}))), Opens::Own(m(json!({"kind": "thread", "thread": 28818, "root": 46602}))), "a thread in it");
        assert_eq!(opens(&m(json!({"kind": "project", "project": "VEL", "state": {"view": "board"}}))), Opens::Own(m(json!({"kind": "project", "project": "VEL"}))));
        assert_eq!(opens(&m(json!({"kind": "project", "roadmap": true}))), Opens::Own(m(json!({"kind": "project", "roadmap": true}))), "a Project panel on the Roadmap");
        assert_eq!(opens(&m(json!({"kind": "inbox", "list": "needs_you"}))), Opens::Own(m(json!({"kind": "inbox", "list": "needs_you"}))));
        assert_eq!(opens(&m(json!({"kind": "inbox"}))), Opens::Own(m(json!({"kind": "inbox"}))));
        assert_eq!(opens(&m(json!({"kind": "inbox", "list": "usage"}))), Opens::Not("Telemetry".into()));
        let shell = m(json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4", "folder": "~/vel29", "driver": "velocity"}, "ref": "r1"}));
        assert_eq!(opens(&shell), Opens::Own(m(json!({"kind": "terminal", "pane": shell}))));
        assert_eq!(opens(&m(json!({"kind": "profile", "handle": "cairn"}))), Opens::Not("a profile pane".into()));
        // MB-1007: core's trace panes (open_pane, /trace) and the retired Trace extension's open as core's own
        let trace = json!({"kind": "pane", "pane": {"kind": "trace", "channel": "ch_28818"}});
        assert_eq!(opens(&m(json!({"kind": "trace", "channel": "ch_28818"}))), Opens::Own(m(trace.clone())));
        assert_eq!(opens(&m(json!({"kind": "extension", "extension": "trace", "open": "trace", "target": {"channel": 28818}}))), Opens::Own(m(trace.clone())));
        assert_eq!(opens(&m(json!({"kind": "traces"}))), Opens::Own(m(json!({"kind": "pane", "pane": {"kind": "traces"}}))));
        assert_eq!(file_of(&asset), Some(("file_2610".into(), Some("ver_70".into()), None)));
        assert_eq!(file_of(&m(json!({"kind": "asset", "asset": 2610, "version": "ver_3", "seek": 12.5}))), Some(("file_2610".into(), Some("ver_3".into()), Some(12.5))));
        assert_eq!(file_of(&m(json!({"kind": "asset", "asset": "file_9", "seek": -1}))), Some(("file_9".into(), None, None)), "a place before its start is left out");
        assert_eq!(file_of(&m(json!({"kind": "asset"}))), None);
        assert_eq!(thread_of(&page).as_deref(), Some("ch_28818"));
        assert_eq!(thread_of(&m(json!({"thread": 40}))).as_deref(), Some("ch_40"));
    }

    #[test]
    fn a_page_panel_the_mac_app_kept_opens_as_a_page_again() {
        let c = m(json!({"kind": "page", "url": "https://spacesheep.dev/@james/x", "thread": 40}));
        assert_eq!(kept::what(Some(&c)), What::Page(c.clone()));
        assert_eq!(kept::content(&What::Page(c.clone())), Some(c));
        assert_eq!(kept::what(Some(&m(json!({"kind": "page", "url": "file:///etc/hosts"})))), What::Kept("Page".into()), "not a web link: kept as it came");
    }

    use gpui::{TestAppContext, VisualTestContext};
    use next_theme::settings::Settings;

    fn open(cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "Pointman Next");
            Root::new(next_board::fixture(), Settings::default(), window, cx)
        });
        cx.update(|_, cx| next_ui::a11y::add_screen(cx, &root));
        draw(cx);
        (root, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    /// the window's poll
    fn sync(root: &Entity<Root>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| root.update(cx, |r, cx| r.sync_arranged(window, cx)));
        draw(cx);
    }

    fn pages(root: &Entity<Root>, cx: &mut VisualTestContext) -> Vec<String> {
        root.read_with(cx, |r, cx| {
            r.panels
                .tiles
                .leaves()
                .iter()
                .filter_map(|t| match t.content.key().and_then(|k| r.panels.held.get(&k)) {
                    Some(Panel::Page(v)) => Some(v.read(cx).url().to_string()),
                    _ => None,
                })
                .collect()
        })
    }

    #[gpui::test]
    fn an_agents_page_opens_beside_the_panels_you_keep_your_focus_and_its_close_closes_it(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(true));
        let (root, cx) = open(cx);
        let (count, focused) = root.read_with(cx, |r, _| (r.panels.count(), r.panels.tiles.focused));
        let page = m(json!({"kind": "page", "url": "https://github.com/pointman-ai/pointman/pull/42", "opened_by": "velocity"}));
        layout::fixture_arrange(Arranged::Open { spec: page.clone(), by: "velocity".into() });
        sync(&root, cx);
        assert_eq!(pages(&root, cx), ["https://github.com/pointman-ai/pointman/pull/42"]);
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), count + 1);
            assert_eq!(r.panels.tiles.focused, focused, "the panel you were in keeps the focus");
            assert_eq!(r.status, "@velocity arranged your panes");
        });
        // the same pane again (core's layout unread at launch): not a second panel
        layout::fixture_arrange(Arranged::Open { spec: page.clone(), by: "velocity".into() });
        sync(&root, cx);
        assert_eq!(pages(&root, cx).len(), 1);
        // close_pane: it goes, and core isn't told again
        layout::fixture_arrange(Arranged::Close { spec: page });
        sync(&root, cx);
        assert_eq!(pages(&root, cx), Vec::<String>::new());
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), count);
        sync(&root, cx);
        assert!(layout::fixture_closed().is_empty(), "the agent closed it: its layout says so already");
    }

    #[gpui::test]
    fn a_page_you_close_goes_from_cores_layout_and_a_thread_opens_beside_its_own(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(true));
        let (root, cx) = open(cx);
        let other = root.read_with(cx, |r, _| {
            let now = r.current_thread();
            r.board.borrow().channels().into_iter().map(|c| c.id).find(|t| Some(t) != now.as_ref()).expect("another thread")
        });
        let thread = m(json!({"kind": "channel", "channel": other, "opened_by": "cairn"}));
        layout::fixture_arrange(Arranged::Open { spec: thread, by: "cairn".into() });
        sync(&root, cx);
        let on: Vec<String> = root.read_with(cx, |r, _| {
            r.panels.held.values().filter_map(|p| match p { Panel::Thread(Some(s)) => s.thread.clone(), _ => None }).collect()
        });
        assert_eq!(on, std::slice::from_ref(&other), "a thread panel of its own, on that thread");
        // a page beside it: it goes next to that thread's panel
        let page = m(json!({"kind": "page", "url": "https://a.test/", "channel": other, "opened_by": "cairn"}));
        let beside = root.read_with(cx, |r, _| r.thread_tile(&other)).expect("its panel");
        layout::fixture_arrange(Arranged::Open { spec: page.clone(), by: "cairn".into() });
        sync(&root, cx);
        let tile = root.read_with(cx, |r, cx| {
            r.panels.tiles.leaves().iter().find(|t| matches!(t.content.key().and_then(|k| r.panels.held.get(&k)), Some(Panel::Page(v)) if v.read(cx).url() == "https://a.test/")).map(|t| t.id)
        });
        let tile = tile.expect("the page's panel");
        let order: Vec<TileId> = root.read_with(cx, |r, _| r.panels.tiles.leaves().iter().map(|t| t.id).collect());
        let at = |id: TileId| order.iter().position(|t| *t == id).unwrap();
        assert_eq!(at(tile), at(beside) + 1, "right after the thread it names: {order:?}");
        // you close it: core's layout is told, once
        cx.update(|window, cx| root.update(cx, |r, cx| r.close_panel(Some(tile), window, cx)));
        sync(&root, cx);
        sync(&root, cx);
        assert_eq!(layout::fixture_closed(), vec![page]);
    }

    #[gpui::test]
    fn an_agents_extension_pane_opens_in_a_pane_panel_and_closes_with_its_close(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let (count, focused) = root.read_with(cx, |r, _| (r.panels.count(), r.panels.tiles.focused));
        let linear = m(json!({"kind": "extension", "extension": "linear", "open": "board", "target": {"project": "ALA"}, "opened_by": "cairn"}));
        layout::fixture_arrange(Arranged::Open { spec: linear.clone(), by: "cairn".into() });
        sync(&root, cx);
        let panes = |root: &Entity<Root>, cx: &mut VisualTestContext| root.read_with(cx, |r, _| {
            r.panels.tiles.leaves().iter().filter(|t| matches!(t.content.key().and_then(|k| r.panels.held.get(&k)), Some(Panel::Pane(..)))).count()
        });
        assert_eq!(panes(&root, cx), 1, "a pane panel of its own");
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), count + 1);
            assert_eq!(r.panels.tiles.focused, focused, "the panel you were in keeps the focus");
        });
        layout::fixture_arrange(Arranged::Close { spec: linear });
        sync(&root, cx);
        assert_eq!(panes(&root, cx), 0);
    }

    #[gpui::test]
    fn an_agents_task_pane_opens_its_card_and_your_keys_stay_where_they_were(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        // the keys on the window, as the app always has them somewhere (a test window starts with none)
        cx.update(|window, cx| root.update(cx, |r, _| window.focus(&r.focus)));
        let had = cx.update(|window, cx| window.focused(cx));
        assert!(had.is_some());
        let count = root.read_with(cx, |r, _| r.panels.count());
        let item = m(json!({"kind": "item", "item": "VEL-37", "opened_by": "velocity"}));
        layout::fixture_arrange(Arranged::Open { spec: item.clone(), by: "velocity".into() });
        sync(&root, cx);
        let cards = |root: &Entity<Root>, cx: &mut VisualTestContext| root.read_with(cx, |r, _| {
            r.panels.tiles.leaves().iter().filter(|t| matches!(t.content.key().and_then(|k| r.panels.held.get(&k)), Some(Panel::Card(_)))).count()
        });
        assert_eq!(cards(&root, cx), 1, "its card in a panel");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), count + 1);
        assert_eq!(cx.update(|window, cx| window.focused(cx)), had, "the keys stay where they were");
        layout::fixture_arrange(Arranged::Close { spec: item });
        sync(&root, cx);
        assert_eq!(cards(&root, cx), 0);
    }

    /// What GPUI draws over the panels marks where it is (next-terminal's covers), so a terminal is masked and a web
    /// page hidden under it: the window's scrim behind New Thread (and Keyboard Shortcuts, References and the update
    /// prompt, which share it), the thread's menu, and a notice. Nothing's marked while none is up.
    #[gpui::test]
    fn overlays_over_the_panels_mark_their_covers_while_theyre_up(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        root.update(cx, |r, _| {
            let channel = crate::sidebar::channel_order(&r.rows).into_iter().next().expect("a channel");
            r.open_place(crate::sidebar::Place::Channel(channel));
            r.area = Area::Thread;
        });
        draw(cx);
        let wid = cx.update(|window, _| window.window_handle().window_id());
        let size = cx.update(|window, _| window.viewport_size());
        let covers = |cx: &mut VisualTestContext| {
            next_terminal::clear_covers(wid);
            draw(cx);
            next_terminal::covers(wid)
        };
        assert_eq!(covers(cx), vec![], "nothing up");
        cx.update(|window, cx| root.update(cx, |r, cx| r.run("new.thread", window, cx)));
        let c = covers(cx);
        assert!(c.iter().any(|b| b.size.width >= size.width && b.size.height >= size.height), "New Thread's scrim covers the window: {c:?}");
        root.update(cx, |r, cx| {
            r.sheet = None;
            r.keymap = true;
            cx.notify();
        });
        assert!(covers(cx).iter().any(|b| b.size.width >= size.width), "Keyboard Shortcuts' too");
        root.update(cx, |r, cx| {
            r.keymap = false;
            r.thread_menu = true;
            cx.notify();
        });
        let c = covers(cx);
        assert!(!c.is_empty() && c.iter().all(|b| b.size.width < size.width / 2.), "the thread's menu, its own size: {c:?}");
        root.update(cx, |r, cx| {
            r.thread_menu = false;
            r.status = "Saved".into();
            cx.notify();
        });
        let c = covers(cx);
        assert!(!c.is_empty() && c.iter().all(|b| b.size.width < size.width / 2.), "a notice, its pill only: {c:?}");
    }

    /// A workflow's panel step (`opened_by: "board"`) opens a thread with instructions: they show over its panel, as a
    /// kept layout's do.
    #[gpui::test]
    fn a_workflows_thread_pane_shows_its_instructions(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let other = root.read_with(cx, |r, _| {
            let now = r.current_thread();
            r.board.borrow().channels().into_iter().map(|c| c.id).find(|t| Some(t) != now.as_ref()).expect("another thread")
        });
        let spec = m(json!({"kind": "channel", "channel": other, "opened_by": "board", "instructions": "Ship what's green."}));
        layout::fixture_arrange(Arranged::Open { spec, by: "board".into() });
        sync(&root, cx);
        let tile = root.read_with(cx, |r, _| r.thread_tile(&other)).expect("its panel");
        let i = cx.update(|_, cx| root.read(cx).instructions_of(tile, cx)).expect("its instructions");
        assert_eq!((i.text.as_str(), i.by.as_deref()), ("Ship what's green.", Some("board")));
    }

    /// Page panels switched off (the default until VEL-92): an agent's page opens in your browser, with no panel and
    /// a line saying so; a page panel the window kept from before comes back as a kept panel, not a page.
    #[gpui::test]
    fn with_page_panels_off_a_page_opens_in_the_browser_and_none_is_restored(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(false));
        let (root, cx) = open(cx);
        let count = root.read_with(cx, |r, _| r.panels.count());
        let page = m(json!({"kind": "page", "url": "https://github.com/pointman-ai/pointman/pull/42", "opened_by": "velocity"}));
        layout::fixture_arrange(Arranged::Open { spec: page, by: "velocity".into() });
        sync(&root, cx);
        assert_eq!(pages(&root, cx), Vec::<String>::new());
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), count);
        assert_eq!(cx.opened_url().as_deref(), Some("https://github.com/pointman-ai/pointman/pull/42"));
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "@velocity opened github.com for you, in your browser");
        // a window kept with a page panel in it (the Mac app's, or one from before the switch)
        let content = m(json!({"kind": "page", "url": "https://example.com/"}));
        let id = "33333333-3333-4333-8333-333333333333".to_string();
        let saved = kept::Saved {
            tree: SNode::Leaf { panel: SPanel { id: id.clone(), content: Some(content.clone()) } },
            focused: id,
            layouts: vec![kept::chat()],
            current: Some(0),
            sides: None,
        };
        let file = std::env::temp_dir().join(format!("next-arranged-off-{}.json", std::process::id()));
        std::fs::write(&file, saved.bytes()).unwrap();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(file), window, cx)));
        draw(cx);
        assert_eq!(pages(&root, cx), Vec::<String>::new(), "not a page panel");
        let kept_as_it_came = root.read_with(cx, |r, _| r.panels.held.values().any(|p| matches!(p, Panel::Kept(c) if *c == content)));
        assert!(kept_as_it_came, "kept as it came, so saving the window keeps it");
    }

    /// A page panel already on the link (kept from an earlier launch, say) is the one an agent's page opens: no second,
    /// and the agent's close closes it.
    #[gpui::test]
    fn an_agents_page_on_a_link_already_shown_takes_that_panel(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(true));
        let (root, cx) = open(cx);
        let first = m(json!({"kind": "page", "url": "https://example.com/", "opened_by": "cairn"}));
        layout::fixture_arrange(Arranged::Open { spec: first, by: "cairn".into() });
        sync(&root, cx);
        assert_eq!(pages(&root, cx), ["https://example.com/"]);
        // another agent's pane on the same link (a different spec): the same panel
        let second = m(json!({"kind": "page", "url": " https://example.com/ ", "opened_by": "velocity", "channel": "ch_28818"}));
        layout::fixture_arrange(Arranged::Open { spec: second.clone(), by: "velocity".into() });
        sync(&root, cx);
        assert_eq!(pages(&root, cx), ["https://example.com/"], "one panel for one link");
        layout::fixture_arrange(Arranged::Close { spec: second });
        sync(&root, cx);
        assert_eq!(pages(&root, cx), Vec::<String>::new());
    }

    /// MB-1065: a page panel an agent opened, kept from before a relaunch, is that agent's pane still: the launch's
    /// layout read (every agent's pane in the front tab, as new) opens no second, and closing it takes it from core's
    /// layout. A thread panel kept with its agent's spec is taken the same way, by its spec.
    #[gpui::test]
    fn panels_an_agent_opened_kept_from_before_a_relaunch_open_no_second_and_their_close_reaches_core(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(true));
        let (root, cx) = open(cx);
        let other = root.read_with(cx, |r, _| {
            let now = r.current_thread();
            r.board.borrow().channels().into_iter().map(|c| c.id).find(|t| Some(t) != now.as_ref()).expect("another thread")
        });
        let page = m(json!({"kind": "page", "url": "https://spacesheep.dev/@james/plan", "opened_by": "boardsmith"}));
        let thread = m(json!({"kind": "channel", "channel": other, "opened_by": "cairn"}));
        let n: i64 = other.trim_start_matches("ch_").parse().unwrap();
        let (a, b) = ("44444444-4444-4444-8444-444444444444".to_string(), "55555555-5555-4555-8555-555555555555".to_string());
        let saved = kept::Saved {
            tree: SNode::Split {
                axis: kept::SAxis::H,
                ratio: 0.5,
                first: Box::new(SNode::Leaf { panel: SPanel { id: a.clone(), content: Some(m(json!({"kind": "thread", "thread": n, "pane": thread.clone()}))) } }),
                second: Box::new(SNode::Leaf { panel: SPanel { id: b, content: Some(m(json!({"kind": "page", "url": "https://spacesheep.dev/@james/plan", "pane": page.clone()}))) } }),
            },
            focused: a,
            layouts: vec![kept::chat()],
            current: Some(0),
            sides: None,
        };
        let file = std::env::temp_dir().join(format!("next-arranged-kept-{}.json", std::process::id()));
        std::fs::write(&file, saved.bytes()).unwrap();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(file), window, cx)));
        draw(cx);
        let count = root.read_with(cx, |r, _| r.panels.count());
        layout::fixture_arrange(Arranged::Open { spec: thread.clone(), by: "cairn".into() });
        layout::fixture_arrange(Arranged::Open { spec: page.clone(), by: "boardsmith".into() });
        sync(&root, cx);
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), count, "nothing opens twice");
        assert_eq!(pages(&root, cx), ["https://spacesheep.dev/@james/plan"]);
        let tile = root.read_with(cx, |r, cx| r.page_tile(&page, cx)).map(|(t, _)| t).expect("the kept page");
        cx.update(|window, cx| root.update(cx, |r, cx| r.close_panel(Some(tile), window, cx)));
        sync(&root, cx);
        assert_eq!(layout::fixture_closed(), vec![page], "core's layout is told");
    }

    #[gpui::test]
    fn a_pane_next_cant_show_yet_says_so_and_opens_nothing(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let count = root.read_with(cx, |r, _| r.panels.count());
        layout::fixture_arrange(Arranged::Open { spec: m(json!({"kind": "profile", "handle": "cairn", "opened_by": "velocity"})), by: "velocity".into() });
        sync(&root, cx);
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), count);
            assert_eq!(r.status, "@velocity opened a profile pane for you: Pointman Next can't show that yet");
        });
    }
}
