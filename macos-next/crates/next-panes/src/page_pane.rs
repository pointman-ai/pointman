//! An extension's `page` pane in its tile (EXT-220), as iOS's PanePage.swift shows one: a web view (web.rs's `Page`,
//! sandboxed) that only ever loads `pointman-pane://<pane>/…`, answered with the pane's own frames through the board
//! (`page_get`, `page_file`). So the page never sees a token and has no network beyond its pane: every answer carries a
//! CSP naming that origin alone, and a navigation anywhere else is stopped (a link the person clicks opens in their
//! browser). Its only way out is `window.postMessage({kind, block, value})`, the pane's input; its node's messages come
//! in as `pointman` events. Nothing is kept: each page has its own non-persistent data store.
//!
//! `PagePanes` is the panes view's native host (slot.rs): a page per pane shown, its loads and messages moved on each
//! `tick` while one shows.

use std::collections::HashMap;

use gpui::{Bounds, Pixels, Window};
use next_board::SharedBoard;
use next_board::pb::PaneFormat;
use serde_json::Value;

use crate::slot::NativeHost;
use crate::web::LinkGoes;

pub const SCHEME: &str = "pointman-pane";

/// Where the page starts: its file under the pane's own origin.
pub fn start_url(pane: &str, path: &str) -> String {
    format!("{SCHEME}://{pane}/{}", path.trim_start_matches('/'))
}

/// The file a page URL asks for under its pane, or None (another origin, or a path its node would refuse): `.` and
/// `..` go, as iOS's; a query or fragment isn't the file's; the bare origin is index.html.
pub fn path_of(url: &str, pane: &str) -> Option<String> {
    let rest = url.strip_prefix(SCHEME)?.strip_prefix("://")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.split(['?', '#']).next().unwrap_or_default();
    if !host.eq_ignore_ascii_case(pane) {
        return None;
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty() && *p != "." && *p != "..").collect();
    let path = if parts.is_empty() { "index.html".to_string() } else { parts.join("/") };
    // stream.proto's File.path: what the node takes
    let ok = path.len() <= 256
        && path.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && path.chars().all(|c| c.is_ascii_alphanumeric() || "_./-".contains(c));
    ok.then_some(path)
}

/// Only the pane's own origin, for everything; inline script and style, since pages are built that way (iOS's).
/// `'self'`, not `pointman-pane://pane_12`: a CSP host can't hold `_`, so WebKit dropped that source and every script.
pub const POLICY: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: blob:; media-src 'self' blob:; font-src 'self' data:; connect-src 'self'; frame-src 'none'; \
    form-action 'none'; base-uri 'none'";

/// May the page go there? Its own pane only (and about:blank).
pub fn allows(url: &str, pane: &str) -> bool {
    url == "about:blank" || path_of(url, pane).is_some()
}

/// Where a page's navigation goes: within its pane as WebKit goes (one meant for a new window, here); a web or board
/// link the person clicked to their browser or the app; nothing else anywhere.
pub fn link_goes(url: &str, pane: &str, new_window: bool, tapped: bool) -> LinkGoes {
    if allows(url, pane) {
        return if new_window { LinkGoes::Here } else { LinkGoes::Page };
    }
    let scheme = url.split(':').next().unwrap_or_default().to_ascii_lowercase();
    if tapped && ["http", "https", "pointman"].contains(&scheme.as_str()) { LinkGoes::App } else { LinkGoes::Nowhere }
}

/// In the page before its own scripts: `window.postMessage({kind, block, value})` reaches the app, as JSON.
pub const BRIDGE: &str = r#"(function () {
  var post = function (m) { try { window.webkit.messageHandlers.pointman.postMessage(JSON.stringify(m)); } catch (e) {} };
  window.addEventListener('message', function (e) { if (e.source === window && e.data && e.data.kind) post(e.data); });
})();"#;

/// What a page asks about Esc (EXT-284): `{kind: "esc", on: true}`, it goes to the page while it has the keys (it has
/// a step back of its own); `on: false`, to the app again, as before it asked. None: some other post.
pub fn esc_of(posted: &Value) -> Option<bool> {
    (posted["kind"] == "esc").then(|| posted["on"] == true)
}

/// The name the bridge posts to.
pub const HANDLER: &str = "pointman";

/// A node's message, handed to the page: `window.addEventListener("pointman", e => e.detail)`.
pub fn event_script(data: &Value) -> String {
    format!("window.dispatchEvent(new CustomEvent(\"pointman\", {{detail: {data}}}));")
}

/// The panes view's native host: a sandboxed page per page pane shown.
pub struct PagePanes {
    board: SharedBoard,
    #[cfg(target_os = "macos")]
    pages: HashMap<String, std::rc::Rc<crate::web::Page>>,
    #[cfg(not(target_os = "macos"))]
    pages: HashMap<String, ()>,
    /// the file each page started on: index.html until its node's `opened` says (a pane listed before it came)
    paths: HashMap<String, String>,
}

impl PagePanes {
    pub fn new(board: SharedBoard) -> PagePanes {
        PagePanes { board, pages: HashMap::new(), paths: HashMap::new() }
    }
}

impl NativeHost for PagePanes {
    fn place(&mut self, pane: &str, format: PaneFormat, bounds: Bounds<Pixels>, (edge, top): (f32, bool), visible: bool, window: &Window) {
        if format != PaneFormat::PANE_FORMAT_PAGE {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let (board, paths) = (&self.board, &mut self.paths);
            let page = self.pages.entry(pane.to_string()).or_insert_with(|| {
                let path = board.borrow().page_path(pane).unwrap_or_else(|| "index.html".into());
                paths.insert(pane.to_string(), path.clone());
                crate::web::Page::pane(pane, &path)
            });
            // its corners concentric with its frame's: the frame's radius less its edge
            let radius = (f32::from(next_theme::tokens::pt(next_theme::tokens::Radius::CARD).to_pixels(window.rem_size())) - edge).max(0.);
            match crate::web::gpui_view(window) {
                Some(gv) if visible => page.place(gv, bounds, window.content_mask().bounds, radius, top),
                _ => page.hide(),
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (pane, bounds, edge, top, visible, window);
    }

    fn remove(&mut self, pane: &str) {
        self.pages.remove(pane);
        self.paths.remove(pane);
    }

    fn release_focus(&mut self) {
        #[cfg(target_os = "macos")]
        self.pages.values().for_each(|p| p.give_back());
    }

    fn take_focus(&mut self, pane: &str) {
        #[cfg(target_os = "macos")]
        if let Some(p) = self.pages.get(pane) {
            p.take_keys();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = pane;
    }

    /// Each page's loads asked of its node and answered once their files come, what it posted sent as its pane's
    /// input, and its node's messages handed to it; the panes whose page was clicked.
    fn tick(&mut self) -> Vec<String> {
        let mut clicked = vec![];
        #[cfg(target_os = "macos")]
        for (pane, page) in &self.pages {
            let mut board = self.board.borrow_mut();
            // its node's `opened` came after it started: it goes to the file that names
            if let Some(path) = board.page_path(pane).filter(|p| self.paths.get(pane) != Some(p)) {
                page.navigate(&start_url(pane, &path));
                self.paths.insert(pane.clone(), path);
            }
            for (load, path) in page.unasked() {
                page.sent(load, board.page_get(pane, &path));
            }
            for req in page.waiting() {
                if let Some(file) = board.page_file(req) {
                    page.answer(req, file);
                }
            }
            for posted in page.take_posted() {
                if let Some(input) = next_board::page_pane::page_input(&posted) {
                    let _ = board.page_input(pane, input);
                }
            }
            page.deliver(board.page_messages(pane));
            if page.take_clicked() {
                clicked.push(pane.clone());
            }
        }
        clicked
    }

    fn showing(&self) -> bool {
        !self.pages.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_page_loads_only_files_under_its_own_pane() {
        assert_eq!(start_url("pane_12", "/app/index.html"), "pointman-pane://pane_12/app/index.html");
        assert_eq!(path_of("pointman-pane://pane_12/app/index.html", "pane_12").as_deref(), Some("app/index.html"));
        assert_eq!(path_of("pointman-pane://pane_12/", "pane_12").as_deref(), Some("index.html"));
        assert_eq!(path_of("pointman-pane://pane_12", "pane_12").as_deref(), Some("index.html"));
        assert_eq!(path_of("pointman-pane://pane_12/a.js?v=2#top", "pane_12").as_deref(), Some("a.js"));
        assert_eq!(path_of("pointman-pane://pane_12/../../etc/passwd", "pane_12").as_deref(), Some("etc/passwd"), "never above the pane");
        assert_eq!(path_of("pointman-pane://pane_12/./a//b.css", "pane_12").as_deref(), Some("a/b.css"));
        // another pane, another scheme, a path its node would turn down
        assert_eq!(path_of("pointman-pane://pane_13/index.html", "pane_12"), None);
        assert_eq!(path_of("https://pane_12/index.html", "pane_12"), None);
        assert_eq!(path_of("pointman-pane://pane_12/a%20b.js", "pane_12"), None);
        assert_eq!(path_of("pointman-pane://pane_12/-x", "pane_12"), None);
    }

    #[test]
    fn its_policy_names_its_own_origin_alone() {
        let p = POLICY;
        assert!(p.starts_with("default-src 'self';"));
        assert!(p.contains("connect-src 'self';"), "no network beyond the pane");
        assert!(p.contains("frame-src 'none'") && p.contains("form-action 'none'") && p.contains("base-uri 'none'"));
        assert!(!p.contains("http"));
    }

    #[test]
    fn nothing_leaves_the_pane_but_a_link_the_person_clicked() {
        let pane = "pane_12";
        assert_eq!(link_goes("pointman-pane://pane_12/b.html", pane, false, true), LinkGoes::Page);
        assert_eq!(link_goes("pointman-pane://pane_12/b.html", pane, true, true), LinkGoes::Here, "a new tab's: here");
        assert_eq!(link_goes("about:blank", pane, false, false), LinkGoes::Page);
        assert_eq!(link_goes("https://excalidraw.com", pane, false, true), LinkGoes::App, "clicked: the browser");
        assert_eq!(link_goes("pointman://channel/84733", pane, true, true), LinkGoes::App);
        assert_eq!(link_goes("https://excalidraw.com", pane, false, false), LinkGoes::Nowhere, "a script's: nowhere");
        assert_eq!(link_goes("pointman-pane://pane_13/index.html", pane, false, false), LinkGoes::Nowhere, "another pane");
        assert_eq!(link_goes("file:///etc/passwd", pane, false, true), LinkGoes::Nowhere);
        assert_eq!(link_goes("mailto:a@b.c", pane, false, true), LinkGoes::Nowhere);
        assert_eq!(link_goes("javascript:alert(1)", pane, false, true), LinkGoes::Nowhere);
    }

    #[test]
    fn a_page_asks_for_esc_and_gives_it_back() {
        assert_eq!(esc_of(&json!({"kind": "esc", "on": true})), Some(true));
        assert_eq!(esc_of(&json!({"kind": "esc", "on": false})), Some(false));
        assert_eq!(esc_of(&json!({"kind": "esc"})), Some(false), "on is said, never guessed");
        assert_eq!(esc_of(&json!({"kind": "tap", "block": "esc", "on": true})), None, "the pane's input");
    }

    #[test]
    fn a_message_is_a_pointman_event_with_its_data() {
        let js = event_script(&json!({"type": "add", "elements": [{"id": "a</script>"}]}));
        assert_eq!(js, r#"window.dispatchEvent(new CustomEvent("pointman", {detail: {"type":"add","elements":[{"id":"a</script>"}]}}));"#);
    }
}
