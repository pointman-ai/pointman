//! dd-files (VEL-102): an artifact in a panel, as the Mac app's ArtifactPanel (Panels/ArtifactPanel.swift): a file that
//! is a page (a Spacesheep write-up an agent shared), live in a page panel beside the thread. It follows the file's
//! newest version: while the panel shows, the board reads the file again every 30 s, and a new version loads afresh, in
//! a new page (Swift's `.id(version)`). Open as Panel on a page's tile opens one, and a layout keeps it as Swift's
//! `{kind: "artifact", asset, title}`. A file with no page opens as its File panel, as Swift's does. While page panels
//! are off (page.rs's `PAGE_PANES`), the page opens in the browser, as an agent's page does, and a kept one stays as
//! it came.
//!
//! A child module of panels.rs, so it reaches the panels' own makers.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{Context, Entity, EntityId, Task, Window};
use serde_json::{Map, Value, json};

use super::{Content, Panel, Root};
use crate::page::{PagePanel, panes_on};

/// how often a shown artifact's file is read again (ArtifactPanel.swift's 30 s)
pub const LOOK: Duration = Duration::from_secs(30);
/// how long Open as Panel waits for a file the board hasn't read yet
const WAIT: Duration = Duration::from_secs(10);

/// The artifact panels: what each page panel that's an artifact follows, by its page's entity; the file Open as Panel
/// waits for; and the board's version and the panels' count when they were last compared (a layout's panels come in
/// one go).
#[derive(Default)]
pub struct Artifacts {
    pub followed: HashMap<EntityId, Followed>,
    wanted: Option<Wanted>,
    seen: Option<(u64, usize)>,
}

/// What an artifact panel follows: its file, the version its page is of, and its name.
pub struct Followed {
    pub file: String,
    pub version: String,
    title: Option<String>,
    _look: Task<()>,
}

/// A file Open as Panel waits for, the board not having read it yet.
struct Wanted {
    file: String,
    thread: Option<String>,
    since: Instant,
}

/// The file's newest version, if it's a page: the version's id and its page's address on the board.
pub fn page_of(board: &dyn next_board::Board, file: &next_board::File) -> Option<(String, String)> {
    let v = file.latest.as_option().or(file.versions.first())?;
    let url = v.page_url.as_deref().filter(|u| !u.is_empty())?;
    Some((v.id.clone(), board.web_url(url)?))
}

/// What a layout keeps of an artifact panel, as Swift's PanelContent: its kind, its file (an asset number), its name.
pub fn content(file: &str, title: Option<&str>) -> Map<String, Value> {
    let mut c = Map::new();
    c.insert("kind".into(), json!("artifact"));
    match file.strip_prefix("file_").and_then(|n| n.parse::<i64>().ok()) {
        Some(n) => c.insert("asset".into(), json!(n)),
        None => c.insert("asset".into(), json!(file)),
    };
    if let Some(t) = title {
        c.insert("title".into(), json!(t));
    }
    c
}

/// A kept artifact panel's file and name (`{kind: "artifact", asset, title?}`); None for any other panel.
pub fn of(c: &Map<String, Value>) -> Option<(String, Option<String>)> {
    if c.get("kind").and_then(Value::as_str) != Some("artifact") {
        return None;
    }
    let file = match c.get("asset")? {
        Value::Number(n) => format!("file_{}", n.as_i64()?),
        Value::String(s) if !s.is_empty() => {
            if s.contains('_') {
                s.clone()
            } else {
                format!("file_{s}")
            }
        }
        _ => return None,
    };
    Some((file, c.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string)))
}

impl Root {
    /// Open as Panel on a page's tile: the panel showing it comes forward, else its newest version's page opens beside
    /// the thread, followed from then on. Not a page: the file in its own panel. Page panels off: the page in the
    /// browser.
    pub(crate) fn open_artifact(&mut self, file: &str, thread: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tile) = self.artifact_tile(file) {
            self.back_to_panels();
            self.panels.tiles.zoomed = None;
            self.panels.tiles.focus(tile);
            self.status.clear();
            self.enter_panel(false, window, cx);
            cx.notify();
            return;
        }
        let Some(f) = self.board.borrow().file(file) else {
            // not read yet: it opens once it is (`follow_artifacts`)
            self.panels.artifacts.wanted = Some(Wanted { file: file.to_string(), thread, since: Instant::now() });
            return;
        };
        let page = page_of(&*self.board.borrow(), &f);
        let Some((version, url)) = page else {
            // not a page: the file as its own panel draws it (Swift's AssetDetailView)
            self.open_post_file(file, None, thread, cx);
            return;
        };
        if !panes_on() {
            cx.open_url(&url);
            self.status = "Opened the page in your browser".into();
            cx.notify();
            return;
        }
        let title = Some(f.name.clone()).filter(|n| !n.is_empty());
        let Some((panel, id)) = self.artifact_page(&url, title.as_deref(), window, cx) else {
            self.status = "Couldn't open that page".into();
            cx.notify();
            return;
        };
        self.back_to_panels();
        let axis = self.room_for_new();
        let tile = self.panels.tiles.split(axis);
        let key = self.panels.fresh_key();
        self.panels.held.insert(key.clone(), panel);
        self.panels.tiles.set_content(tile, Content::Host(key));
        self.panels.pickers.remove(&tile);
        self.status.clear();
        let followed = self.follow(file, version, title, cx);
        self.panels.artifacts.followed.insert(id, followed);
        self.enter_panel(false, window, cx);
        cx.notify();
    }

    /// The tile showing `file`'s artifact panel.
    fn artifact_tile(&self, file: &str) -> Option<super::TileId> {
        self.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
            Some(Panel::Page(v)) if self.panels.artifacts.followed.get(&v.entity_id()).is_some_and(|f| f.file == file) => Some(t.id),
            _ => None,
        })
    }

    /// A page panel on `url`, named `title`, and its page's entity.
    fn artifact_page(&mut self, url: &str, title: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Option<(Panel, EntityId)> {
        let mut spec = json!({"kind": "page", "url": url});
        if let Some(t) = title {
            spec["title"] = json!(t);
        }
        match self.page_panel(spec.as_object()?, window, cx)? {
            Panel::Page(v) => {
                let id = v.entity_id();
                Some((Panel::Page(v), id))
            }
            _ => None,
        }
    }

    /// Following `file` at `version`: every 30 s, while its panel shows, the board reads it again.
    fn follow(&self, file: &str, version: String, title: Option<String>, cx: &mut Context<Self>) -> Followed {
        let f = file.to_string();
        let look = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                if this.update(cx, |r, cx| r.look_again(&f, cx)).is_err() {
                    break;
                }
            }
        });
        Followed { file: file.to_string(), version, title, _look: look }
    }

    /// `file` read again, if a panel shows its page now; what's read is compared in the next frame (`follow_artifacts`).
    fn look_again(&mut self, file: &str, cx: &mut Context<Self>) {
        if self.artifact_tile(file).is_some() {
            self.board.borrow().file_again(file);
            cx.notify();
        }
    }

    /// What a layout keeps of a page panel that's an artifact; None for any other page.
    pub(super) fn artifact_content(&self, v: &Entity<PagePanel>) -> Option<Map<String, Value>> {
        self.panels.artifacts.followed.get(&v.entity_id()).map(|f| content(&f.file, f.title.as_deref()))
    }

    /// Each frame (asset_links.rs): the file Open as Panel waits for, once it's read; and, when the board has changed,
    /// each artifact panel whose file has a newer version, on its page now, and each kept one (a layout's, its file read
    /// since), opened.
    pub(crate) fn follow_artifacts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = self.panels.artifacts.wanted.take() {
            if self.board.borrow().file(&w.file).is_some() {
                self.open_artifact(&w.file, w.thread, window, cx);
            } else if w.since.elapsed() < WAIT {
                self.panels.artifacts.wanted = Some(w);
            } else {
                self.status = "Couldn't open that file".into();
                cx.notify();
            }
        }
        let now = (self.board.borrow().version(), self.panels.held.len());
        if self.panels.artifacts.seen == Some(now) {
            return;
        }
        self.panels.artifacts.seen = Some(now);
        // (key, the page's entity if it's followed, else the kept panel's file and name)
        let mut look: Vec<(String, Result<EntityId, (String, Option<String>)>)> = vec![];
        for (key, p) in &self.panels.held {
            match p {
                Panel::Page(v) if self.panels.artifacts.followed.contains_key(&v.entity_id()) => look.push((key.clone(), Ok(v.entity_id()))),
                Panel::Kept(c) if panes_on() => {
                    if let Some(kept) = of(c) {
                        look.push((key.clone(), Err(kept)));
                    }
                }
                _ => {}
            }
        }
        for (key, which) in look {
            let (file, had, title) = match &which {
                Ok(id) => {
                    let f = &self.panels.artifacts.followed[id];
                    (f.file.clone(), Some(f.version.clone()), f.title.clone())
                }
                Err((file, title)) => (file.clone(), None, title.clone()),
            };
            let page = self.board.borrow().file(&file).and_then(|f| page_of(&*self.board.borrow(), &f));
            let Some((version, url)) = page.filter(|(v, _)| had.as_ref() != Some(v)) else { continue };
            let Some((panel, id)) = self.artifact_page(&url, title.as_deref(), window, cx) else { continue };
            let followed = match which {
                // a new version: a new page, followed as the old one was
                Ok(old) => match self.panels.artifacts.followed.remove(&old) {
                    Some(f) => Followed { version, ..f },
                    None => continue,
                },
                Err(_) => self.follow(&file, version, title, cx),
            };
            self.panels.held.insert(key, panel);
            self.panels.artifacts.followed.insert(id, followed);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::panels::{self, task_panels::Card};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A page of a test's own on the fixture, `file_9600` (`site/index.html`), its versions newest first.
    fn page_file(board: &Rc<RefCell<next_board::FixtureBoard>>, versions: &[u32]) {
        let vs: Vec<Value> = versions.iter().map(|n| json!({"id": format!("ver_{n}"), "number": 1, "pageUrl": format!("/pages/{n}/index.html")})).collect();
        let f = json!({"id": "file_9600", "name": "notes.html", "path": "site/index.html", "versionCount": vs.len(), "versions": vs, "page": {}});
        board.borrow_mut().add_file(serde_json::from_value(f).expect("a file the API's types read"));
    }

    fn window(cx: &mut gpui::TestAppContext) -> (Rc<RefCell<next_board::FixtureBoard>>, Entity<Root>, &mut gpui::VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        let shared: next_board::SharedBoard = board.clone();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(shared, next_theme::settings::Settings::default(), window, cx));
        root.update(cx, |r, cx| {
            r.open_link("pointman://thread/28818", cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        (board, root, cx)
    }

    /// The pages open in panels: their urls.
    fn pages(root: &Entity<Root>, cx: &mut gpui::VisualTestContext) -> Vec<String> {
        root.read_with(cx, |r, cx| {
            r.panels.tiles.leaves().iter().filter_map(|t| match t.content.key().and_then(|k| r.panels.held.get(&k)) {
                Some(Panel::Page(v)) => Some(v.read(cx).url().to_string()),
                _ => None,
            }).collect()
        })
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| window.draw(cx).clear());
    }

    #[test]
    fn a_layout_keeps_it_as_swifts_artifact() {
        let c = content("file_9600", Some("notes.html"));
        assert_eq!(Value::Object(c.clone()), json!({"kind": "artifact", "asset": 9600, "title": "notes.html"}));
        assert_eq!(of(&c), Some(("file_9600".into(), Some("notes.html".into()))));
        assert_eq!(of(json!({"kind": "artifact", "asset": 7}).as_object().unwrap()), Some(("file_7".into(), None)), "as Swift writes it");
        assert_eq!(of(json!({"kind": "file", "asset": 7}).as_object().unwrap()), None, "a file panel isn't one");
    }

    /// Open as Panel on a page opens its newest version's page beside the thread; a second one brings the same panel
    /// forward; a new version of the file loads in it, and the layout keeps it as Swift's artifact.
    #[gpui::test]
    fn a_pages_artifact_panel_shows_its_newest_version_and_follows_a_new_one(cx: &mut gpui::TestAppContext) {
        crate::page::force_panes(Some(true));
        let (board, root, cx) = window(cx);
        page_file(&board, &[9601]);
        let before = root.read_with(cx, |r, _| r.panels.count());
        root.update_in(cx, |r, window, cx| r.open_artifact("file_9600", Some("thr_28818".into()), window, cx));
        draw(cx);
        assert_eq!(pages(&root, cx), ["https://pointman.ai/pages/9601/index.html"], "its page, on the board's address");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), before + 1, "beside the thread");
        root.update_in(cx, |r, window, cx| r.open_artifact("file_9600", None, window, cx));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), before + 1, "the same panel comes forward");
        // a new version (newest first): the panel loads its page
        page_file(&board, &[9602, 9601]);
        draw(cx);
        assert_eq!(pages(&root, cx), ["https://pointman.ai/pages/9602/index.html"], "the newest version's page");
        let kept = root.read_with(cx, |r, cx| {
            r.panels.tiles.leaves().iter().find_map(|t| r.panel_content(t, cx).filter(|c| c.get("kind") == Some(&json!("artifact"))))
        });
        assert_eq!(kept.map(Value::Object), Some(json!({"kind": "artifact", "asset": 9600, "title": "notes.html"})));
        crate::page::force_panes(None);
    }

    /// A layout's artifact panel opens on its file's page once the file is read.
    #[gpui::test]
    fn a_kept_artifact_opens_on_its_page(cx: &mut gpui::TestAppContext) {
        crate::page::force_panes(Some(true));
        let (board, root, cx) = window(cx);
        root.update(cx, |r, _| {
            let tile = r.panels.tiles.split(panels::Axis::H);
            r.panels.held.insert("panel:kept".into(), Panel::Kept(content("file_9600", Some("notes.html"))));
            r.panels.tiles.set_content(tile, Content::Host("panel:kept".into()));
        });
        draw(cx);
        assert!(pages(&root, cx).is_empty(), "its file isn't on the board yet: kept as it came");
        page_file(&board, &[9601]);
        draw(cx);
        assert_eq!(pages(&root, cx), ["https://pointman.ai/pages/9601/index.html"], "the kept panel, on its page");
        crate::page::force_panes(None);
    }

    /// With page panels off, Open as Panel on a page opens it in the browser.
    #[gpui::test]
    fn with_page_panels_off_the_browser_has_the_page(cx: &mut gpui::TestAppContext) {
        crate::page::force_panes(Some(false));
        let (board, root, cx) = window(cx);
        page_file(&board, &[9601]);
        root.update_in(cx, |r, window, cx| r.open_artifact("file_9600", None, window, cx));
        assert_eq!(cx.opened_url().as_deref(), Some("https://pointman.ai/pages/9601/index.html"));
        assert!(pages(&root, cx).is_empty(), "no page panel");
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Opened the page in your browser");
        crate::page::force_panes(None);
    }

    /// A file with no page opens as its File panel, as Swift's ArtifactPanel draws one.
    #[gpui::test]
    fn a_file_that_isnt_a_page_opens_in_its_file_panel(cx: &mut gpui::TestAppContext) {
        crate::page::force_panes(Some(true));
        let (_, root, cx) = window(cx);
        root.update_in(cx, |r, window, cx| r.open_artifact("file_9001", Some("thr_28818".into()), window, cx));
        draw(cx);
        let file = root.read_with(cx, |r, cx| {
            r.panels.held.values().find_map(|p| match p {
                Panel::Card(Card::File(v, _)) => v.read(cx).file().map(|f| f.id.clone()),
                _ => None,
            })
        });
        assert_eq!(file.as_deref(), Some("file_9001"));
        assert!(pages(&root, cx).is_empty());
        crate::page::force_panes(None);
    }
}
