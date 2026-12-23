//! Task and file panels (VEL-86), as the Mac app opens them (Navigator.open's `.item` and `.asset`, MB-737): nothing
//! fills the window, each opens in a panel beside the thread. A task's card is its project's screen on the task, its
//! comments under it (next-projects' comments.rs); a file is the Files screen on that file, at a version and a place in
//! it. A panel already showing that task or file comes forward with the keys (Panels.show), else a new one opens
//! beside the focused panel on its roomier side. Both are kept as Swift keeps them: `{kind: "item", item}` and `{kind:
//! "file", asset, version?, seek?, title?, thread?}`, numbers where Swift has numbers.
//!
//! A task ref in a post (⌥⌘L's row, a link to `pointman://item/VEL-51`) opens its card here; a file's link and an
//! agent's pane call [`Root::open_file_panel`] and [`Root::open_item_panel`] too.
//!
//! A child module of panels.rs, so it reaches the window's and the panels' own fields.

use gpui::{AnyElement, AppContext, Context, Entity, Focusable, IntoElement, Window};
use next_files::FilesView;
use next_panes::tiles::{Content, TileId};
use next_projects::ProjectsView;
use next_projects::comments::CommentEvent;
use serde_json::{Map, Value, json};

use super::{Panel, Root};

/// someone's profile in a panel (a child of this module)
#[path = "profile_panel.rs"]
pub mod profile;
use profile::{ProfileEvent, ProfileView};
/// an agent's form in a panel (a child of this module)
#[path = "form_panel.rs"]
pub mod form;
use form::FormView;

/// What a task or file panel holds.
pub enum Card {
    /// a task's card: its project's screen on the task, and the task's id
    Item(Entity<ProjectsView>, String),
    /// a file: the Files screen on it, and where in it
    File(Entity<FilesView>, FileSpec),
    /// someone's profile (profile_panel.rs)
    Profile(Entity<ProfileView>),
    /// VEL-181: an agent's form (form_panel.rs)
    Form(Entity<FormView>),
}

/// A file panel's file, and where in it: its version (none: the newest), a place in a video or sound, the thread it was
/// opened from, its name for the strip before it loads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileSpec {
    pub file: String,
    pub version: Option<String>,
    pub seek: Option<f64>,
    pub thread: Option<String>,
    pub title: Option<String>,
}

/// `file_2610` → 2610, `ver_70` → 70, `ch_40` → 40: Swift keeps them as numbers.
fn number(id: &str) -> Option<i64> {
    id.rsplit('_').next().and_then(|n| n.parse().ok())
}

impl FileSpec {
    /// What Swift's PanelContent has for it.
    pub fn content(&self) -> Map<String, Value> {
        let mut c = Map::new();
        c.insert("kind".into(), json!("file"));
        match number(&self.file) {
            Some(n) => c.insert("asset".into(), json!(n)),
            None => c.insert("asset".into(), json!(self.file)),
        };
        if let Some(v) = self.version.as_deref().and_then(number) {
            c.insert("version".into(), json!(v));
        }
        if let Some(s) = self.seek {
            c.insert("seek".into(), json!(s));
        }
        if let Some(t) = self.thread.as_deref().and_then(number) {
            c.insert("thread".into(), json!(t));
        }
        if let Some(t) = &self.title {
            c.insert("title".into(), json!(t));
        }
        c
    }

    /// A kept file panel's file, as Swift wrote it (an asset number, or Next's own id); None for any other panel.
    pub fn of(c: &Map<String, Value>) -> Option<FileSpec> {
        if c.get("kind").and_then(Value::as_str) != Some("file") {
            return None;
        }
        let id = |k: &str, prefix: &str| match c.get(k) {
            Some(Value::Number(n)) => n.as_i64().map(|n| format!("{prefix}{n}")),
            Some(Value::String(s)) if !s.is_empty() => Some(if s.contains('_') { s.clone() } else { format!("{prefix}{s}") }),
            _ => None,
        };
        Some(FileSpec {
            file: id("asset", "file_")?,
            version: id("version", "ver_"),
            seek: c.get("seek").and_then(Value::as_f64).filter(|s| s.is_finite() && *s >= 0.),
            thread: id("thread", "ch_"),
            title: c.get("title").and_then(Value::as_str).map(str::to_string),
        })
    }
}

/// A kept task panel's task (`{kind: "item", item}`); None for any other panel.
pub fn item_of(c: &Map<String, Value>) -> Option<String> {
    (c.get("kind").and_then(Value::as_str) == Some("item")).then(|| c.get("item").and_then(Value::as_str).map(str::to_string)).flatten().filter(|i| !i.is_empty())
}

/// VEL-234: a file panel's name over its file, as a thread panel's own header: its kind's symbol and its name on one line,
/// a long one cut before its extension ("03-Rail….mp3"), the whole of it in its help tag. As tall as a one-line bar, so
/// the bar shown on hover covers it.
pub(super) fn file_name(tile: TileId, name: &str, p: &next_theme::Palette) -> AnyElement {
    use gpui::{div, prelude::*};
    use next_theme::tokens::{Parts, Radius, Space, TypeStyle, Typed, pt};
    let (stem, ext) = name_parts(name);
    div()
        .id(("panel-file-name", tile as usize))
        .flex()
        .flex_none()
        .items_center()
        .gap(pt(Space::S))
        .px(pt(Space::M))
        .py(pt(Space::S))
        .min_h(pt(Parts::HOVER_TARGET + 2. * Space::S))
        .rounded_t(pt(Radius::CARD))
        .bg(p.top)
        .border_b_1()
        .border_color(p.edge)
        .tooltip(next_ui::tip(name.to_string()))
        .child(next_theme::icon("doc").color(p.dim))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .typed(TypeStyle::Title3, p)
                .text_color(p.text)
                .child(div().min_w_0().overflow_hidden().text_ellipsis().child(stem.to_string()))
                .child(div().flex_none().child(ext.to_string())),
        )
        .into_any_element()
}

/// A file's name and its extension with the dot: ("03-Rail-Crawl", ".mp3"); no extension for a dotfile, or a last part
/// too long to be one
fn name_parts(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 && (2..=6).contains(&(name.len() - i)) && !name[i..].contains(' ') => name.split_at(i),
        _ => (name, ""),
    }
}

impl Card {
    /// its SF Symbol (PanelKind.symbol)
    pub fn symbol(&self) -> &'static str {
        match self {
            Card::Item(..) => "checkmark.square",
            Card::File(..) => "doc",
            Card::Profile(..) => "person.crop.circle",
            Card::Form(..) => "key.fill",
        }
    }

    /// what Swift keeps for it (an agent's form: nothing, panels.rs's `panel_content`)
    pub fn content(&self, cx: &gpui::App) -> Map<String, Value> {
        match self {
            Card::Item(_, id) => json!({"kind": "item", "item": id}).as_object().cloned().unwrap_or_default(),
            Card::File(_, spec) => spec.content(),
            Card::Profile(v) => json!({"kind": "profile", "handle": v.read(cx).handle}).as_object().cloned().unwrap_or_default(),
            Card::Form(_) => Map::new(),
        }
    }

    /// its strip's title: the task's ref and title ("VEL-40 · Ship it"), the file's name
    pub fn title(&self, cx: &gpui::App) -> String {
        match self {
            Card::Item(v, id) => match v.read(cx).task() {
                Some(t) => {
                    let title = t.work.as_option().map(|w| w.title.clone()).unwrap_or_default();
                    if title.is_empty() { t.r#ref.clone() } else { format!("{} · {title}", t.r#ref) }
                }
                None => id.clone(),
            },
            Card::File(v, spec) => {
                v.read(cx).file().map(|f| f.name.clone()).filter(|n| !n.is_empty()).or_else(|| spec.title.clone()).unwrap_or_else(|| "File".into())
            }
            Card::Profile(v) => v.read(cx).title(),
            Card::Form(v) => v.read(cx).ask.title.clone(),
        }
    }

    pub fn focus_handle(&self, cx: &gpui::App) -> gpui::FocusHandle {
        match self {
            Card::Item(v, _) => v.focus_handle(cx),
            Card::File(v, _) => v.focus_handle(cx),
            Card::Profile(v) => v.focus_handle(cx),
            Card::Form(v) => v.read(cx).field_focus(cx),
        }
    }

    /// its view, for the window's accessibility tree: one of a kind, as the panels' (a task's card is a project's
    /// screen, 1)
    pub fn screen(&self) -> (u32, gpui::EntityId) {
        match self {
            Card::Item(v, _) => (1, v.entity_id()),
            Card::File(v, _) => (9, v.entity_id()),
            Card::Profile(v) => (10, v.entity_id()),
            Card::Form(v) => (11, v.entity_id()),
        }
    }

    pub fn element(&self) -> AnyElement {
        match self {
            Card::Item(v, _) => v.clone().into_any_element(),
            Card::File(v, _) => v.clone().into_any_element(),
            Card::Profile(v) => v.clone().into_any_element(),
            Card::Form(v) => v.clone().into_any_element(),
        }
    }

    /// shows this task (by its id or ref)
    fn shows_task(&self, task: &str, cx: &gpui::App) -> bool {
        match self {
            Card::Item(v, id) => id == task || v.read(cx).task().is_some_and(|t| t.id == task || t.r#ref.eq_ignore_ascii_case(task)),
            Card::File(..) | Card::Profile(..) | Card::Form(..) => false,
        }
    }
}

impl Root {
    /// The tile whose panel is a card `shows`.
    fn card_tile(&self, shows: impl Fn(&Card) -> bool) -> Option<TileId> {
        self.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
            Some(Panel::Card(c)) if shows(c) => Some(t.id),
            _ => None,
        })
    }

    /// A new panel beside the focused one, on its roomier side, holding `panel`, with the keys.
    fn open_beside(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) -> TileId {
        let axis = self.room_for_new();
        let tile = self.panels.tiles.split(axis);
        let key = self.panels.fresh_key();
        self.panels.held.insert(key.clone(), panel);
        self.panels.tiles.set_content(tile, Content::Host(key));
        self.panels.pickers.remove(&tile);
        self.status.clear();
        self.enter_panel(false, window, cx);
        cx.notify();
        tile
    }

    /// A panel already there, forward with the keys.
    fn bring(&mut self, tile: TileId, window: &mut Window, cx: &mut Context<Self>) -> TileId {
        self.panels.tiles.zoomed = None;
        self.panels.tiles.focus(tile);
        self.status.clear();
        self.enter_panel(false, window, cx);
        cx.notify();
        tile
    }

    /// A task's card in a panel beside the thread (a task ref, `pointman://item/VEL-51`): the panel showing it comes
    /// forward, else a new one opens. None: no project here has the task (yet): the status says so.
    pub fn open_item_panel(&mut self, task: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<TileId> {
        self.back_to_panels();
        if let Some(tile) = self.card_tile(|c| c.shows_task(task, cx)) {
            return Some(self.bring(tile, window, cx));
        }
        let Some((key, id)) = self.task_place(task) else {
            self.status = format!("Couldn't find {task} on this board");
            cx.notify();
            return None;
        };
        let v = self.card_view(&key, &id, cx);
        Some(self.open_beside(Panel::Card(Card::Item(v, id)), window, cx))
    }

    /// A task's card: its project's screen on the task, no list behind it; what its comments ask goes to the window.
    pub(super) fn card_view(&mut self, project: &str, task: &str, cx: &mut Context<Self>) -> Entity<ProjectsView> {
        let v = next_projects::view(self.board.clone(), cx);
        next_ui::a11y::add_screen_for(cx, self.window_id, &v);
        Root::watch_comments(&v, cx);
        v.update(cx, |v, cx| {
            v.open_project(project, cx);
            v.open_task(task, cx);
            v.card_only(true, cx);
        });
        v
    }

    /// What a project screen's comments ask (comments.rs): a post's link opens as any post's does, a reaction goes, a
    /// post's replies open its side thread; their box has your vim keys.
    pub(crate) fn watch_comments(v: &Entity<ProjectsView>, cx: &mut Context<Self>) {
        cx.subscribe(v, |r: &mut Root, _, e: &CommentEvent, cx| match e {
            CommentEvent::Made(reply) => {
                let vim = r.settings.vim;
                reply.update(cx, |b, cx| b.set_vim(vim, cx));
                // in the window's tree while its card is shown (card_boxes, projects_box), as a thread panel's box is
                next_ui::a11y::add_screen_for(cx, r.window_id, reply);
                cx.observe(reply, |_, _, cx| cx.notify()).detach();
            }
            CommentEvent::Post(next_posts::ctx::PostEvent::Open(link)) => {
                r.open_link(link, cx);
            }
            // dd-files: a file tile in a comment, in its panel, on the comment's thread (asset_links.rs)
            CommentEvent::Post(next_posts::ctx::PostEvent::OpenFile { file, version }) => r.open_post_file(file, version.clone(), None, cx),
            CommentEvent::Post(next_posts::ctx::PostEvent::React { post, emoji }) => r.react(post, emoji, cx),
            CommentEvent::Post(next_posts::ctx::PostEvent::OpenSide(post)) => {
                let thread = r.board.borrow().post_channel(post);
                if let Some(thread) = thread {
                    r.side_wanted = Some((thread, post.clone(), None));
                    cx.notify();
                }
            }
            CommentEvent::Post(_) => {}
        })
        .detach();
    }

    /// A file in a panel beside the thread, at `version` (none: its newest) and `seek` seconds into a video or sound: the
    /// panel showing that file comes forward at the new place, else a new one opens. Its Files screen lists `thread`'s
    /// files (none: the thread you were last in).
    pub fn open_file_panel(
        &mut self,
        file: &str,
        version: Option<String>,
        seek: Option<f64>,
        thread: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TileId> {
        if file.is_empty() {
            return None;
        }
        self.back_to_panels();
        let spec = FileSpec { file: file.to_string(), version, seek: seek.filter(|s| s.is_finite() && *s >= 0.), thread: thread.map(str::to_string), title: None };
        if let Some(tile) = self.card_tile(|c| matches!(c, Card::File(_, s) if s.file == file)) {
            if let Some(Panel::Card(Card::File(v, s))) = self.panels.key_of(tile).and_then(|k| self.panels.held.get_mut(&k)) {
                let v = v.clone();
                s.version = spec.version.clone();
                s.seek = spec.seek;
                // dd-files: its moment once the player has the file (next-files' asset_link.rs)
                v.update(cx, |v, cx| v.open_file_at(file, spec.version.clone(), spec.seek, cx));
            }
            return Some(self.bring(tile, window, cx));
        }
        let v = self.file_view(&spec, window, cx);
        Some(self.open_beside(Panel::Card(Card::File(v, spec)), window, cx))
    }

    /// Someone's profile in a panel beside the thread (a mention, an author's row in Open a Reference): the panel showing
    /// them comes forward, else a new one opens. `who`: a handle (with or without @) or a member's id.
    pub fn open_profile_panel(&mut self, who: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<TileId> {
        let who = who.trim_start_matches('@');
        if who.is_empty() {
            return None;
        }
        let handle = self.board.borrow().members().into_iter().find(|m| m.id == who || m.handle == who).map(|m| m.handle).unwrap_or_else(|| who.to_string());
        self.back_to_panels();
        if let Some(tile) = self.card_tile(|c| matches!(c, Card::Profile(v) if v.read(cx).handle == handle)) {
            return Some(self.bring(tile, window, cx));
        }
        let v = self.profile_view(&handle, cx);
        Some(self.open_beside(Panel::Card(Card::Profile(v)), window, cx))
    }

    /// A profile's view: a post's link or reaction goes as any post's does, and a post opens where it is.
    pub(super) fn profile_view(&mut self, handle: &str, cx: &mut Context<Self>) -> Entity<ProfileView> {
        let v = cx.new(|cx| ProfileView::new(self.board.clone(), handle, cx));
        next_ui::a11y::add_screen_for(cx, self.window_id, &v);
        cx.subscribe(&v, |r: &mut Root, _, e: &ProfileEvent, cx| match e {
            ProfileEvent::Open(link) | ProfileEvent::Post(next_posts::ctx::PostEvent::Open(link)) => {
                r.open_link(link, cx);
            }
            ProfileEvent::Post(next_posts::ctx::PostEvent::React { post, emoji }) => r.react(post, emoji, cx),
            // dd-files: a file tile in their posts, in its panel (asset_links.rs)
            ProfileEvent::Post(next_posts::ctx::PostEvent::OpenFile { file, version }) => r.open_post_file(file, version.clone(), None, cx),
            ProfileEvent::Post(_) => {}
            // VEL-105 step 6: your own profile's Add a description / Edit description (profile_sheets.rs)
            ProfileEvent::Describe(now) => r.want_words(crate::root::profile_sheets::Words::Description, now.clone(), cx),
            // VEL-105 step 6b: an agent's Add notes / Edit notes
            ProfileEvent::Notes(handle, now) => r.want_words(crate::root::profile_sheets::Words::Notes(handle.clone()), now.clone(), cx),
            ProfileEvent::EditAgent(handle) => r.want_words(crate::root::profile_sheets::Words::HowItRuns(handle.clone()), String::new(), cx),
        })
        .detach();
        v
    }

    /// A file's Files screen, open on it: a post it names opens in its thread.
    pub(super) fn file_view(&mut self, spec: &FileSpec, window: &mut Window, cx: &mut Context<Self>) -> Entity<FilesView> {
        #[cfg(not(test))] // a test window has no platform view
        next_files::native::attach(window);
        let thread = spec.thread.clone().or_else(|| self.last_thread.clone()).unwrap_or_default();
        let v = next_files::view(self.board.clone(), &thread, cx);
        next_ui::a11y::add_screen_for(cx, self.window_id, &v);
        let menu_thread = thread.clone();
        cx.subscribe_in(&v, window, move |r: &mut Root, _, e: &next_files::FilesEvent, _window, cx| {
            match e {
                next_files::FilesEvent::OpenPost { thread, .. } => {
                    r.open_thread_by_id(thread);
                }
                // VEL-166: a right-click on its media (or `.`): the thread's own file menu (file_menu.rs)
                next_files::FilesEvent::Menu { file, version, at } => {
                    r.file_panel_menu(&menu_thread, file, version.clone(), *at, cx);
                }
            }
            cx.notify();
        })
        .detach();
        let (file, version, seek) = (spec.file.clone(), spec.version.clone(), spec.seek);
        v.update(cx, |v, cx| {
            v.file_only(true, cx);
            v.open_file_at(&file, version, seek, cx);
        });
        v
    }

    /// A kept panel Next shows as a card now (a task's, a file's); else as it came.
    pub(crate) fn kept_or_card(&mut self, content: Option<Map<String, Value>>, window: &mut Window, cx: &mut Context<Self>) -> Option<Panel> {
        let c = content?;
        if let Some(task) = item_of(&c)
            && let Some((key, id)) = self.task_place(&task)
        {
            let v = self.card_view(&key, &id, cx);
            return Some(Panel::Card(Card::Item(v, id)));
        }
        if let Some(spec) = FileSpec::of(&c) {
            let v = self.file_view(&spec, window, cx);
            return Some(Panel::Card(Card::File(v, spec)));
        }
        if c.get("kind").and_then(Value::as_str) == Some("profile")
            && let Some(h) = c.get("handle").and_then(Value::as_str).filter(|h| !h.is_empty())
        {
            let v = self.profile_view(h, cx);
            return Some(Panel::Card(Card::Profile(v)));
        }
        Some(Panel::Kept(c))
    }
}

impl Root {
    /// The comment boxes of the task panels shown (`tiles`), each with its scope in the window's tree: its tile's,
    /// never 0, so it's never at the window's own reply box's ids, even as the only panel.
    pub(super) fn card_boxes(&self, tiles: &[TileId], cx: &gpui::App) -> Vec<(u64, gpui::EntityId)> {
        tiles
            .iter()
            .filter_map(|t| match self.panels.key_of(*t).and_then(|k| self.panels.held.get(&k)) {
                Some(Panel::Card(Card::Item(v, _))) => v.read(cx).comment_box().map(|b| (*t % 1000 + 1, b.entity_id())),
                _ => None,
            })
            .collect()
    }

    /// The Projects screen's comment box while it shows a task (`view` is the screen drawn), at the window's ids: the
    /// window's own reply box isn't drawn beside it.
    pub(crate) fn projects_box(&self, view: gpui::EntityId, cx: &gpui::App) -> Option<gpui::EntityId> {
        let v = self.projects.as_ref().filter(|v| v.entity_id() == view)?;
        let b = v.read(cx).comment_box()?.entity_id();
        next_ui::a11y::set_scope(cx, self.window_id, b, 0);
        Some(b)
    }

    /// Kept task panels whose task wasn't on the board yet when they came back (a live board's projects still loading):
    /// each opens its card once its task is there (sync_board, each poll).
    pub(crate) fn open_wanted_cards(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<(String, String)> = self
            .panels
            .held
            .iter()
            .filter_map(|(k, p)| match p {
                Panel::Kept(c) => item_of(c).map(|t| (k.clone(), t)),
                _ => None,
            })
            .collect();
        for (key, task) in wanted {
            let Some((project, id)) = self.task_place(&task) else { continue };
            let v = self.card_view(&project, &id, cx);
            self.panels.held.insert(key, Panel::Card(Card::Item(v, id)));
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_extension_is_kept_apart_from_its_name() {
        assert_eq!(name_parts("03-Rail-Crawl.mp3"), ("03-Rail-Crawl", ".mp3"));
        assert_eq!(name_parts("notes.v2.md"), ("notes.v2", ".md"));
        for whole in [".env", "Makefile", "v1. The plan", "take."] {
            assert_eq!(name_parts(whole), (whole, ""));
        }
    }

    #[test]
    fn a_file_panel_is_kept_as_swift_keeps_it_and_read_back() {
        let spec = FileSpec { file: "file_2610".into(), version: Some("ver_70".into()), seek: Some(12.5), thread: Some("ch_40".into()), title: Some("cut.mov".into()) };
        let c = spec.content();
        assert_eq!(Value::Object(c.clone()), json!({"kind": "file", "asset": 2610, "version": 70, "seek": 12.5, "thread": 40, "title": "cut.mov"}));
        assert_eq!(FileSpec::of(&c), Some(spec));
        // Swift's, with only its asset
        let swift = json!({"kind": "file", "asset": 3711});
        assert_eq!(FileSpec::of(swift.as_object().unwrap()), Some(FileSpec { file: "file_3711".into(), ..Default::default() }));
        // a seek Swift wouldn't keep, and other kinds
        let bad = json!({"kind": "file", "asset": 1, "seek": -3.0});
        assert_eq!(FileSpec::of(bad.as_object().unwrap()).and_then(|s| s.seek), None);
        assert_eq!(FileSpec::of(json!({"kind": "file"}).as_object().unwrap()), None, "no file");
        assert_eq!(FileSpec::of(json!({"kind": "item", "item": "VEL-1"}).as_object().unwrap()), None);
    }

    #[test]
    fn a_task_panel_is_kept_as_swift_keeps_it() {
        assert_eq!(item_of(json!({"kind": "item", "item": "task_1840"}).as_object().unwrap()).as_deref(), Some("task_1840"));
        assert_eq!(item_of(json!({"kind": "item", "item": ""}).as_object().unwrap()), None);
        assert_eq!(item_of(json!({"kind": "file", "asset": 1}).as_object().unwrap()), None);
    }
}
