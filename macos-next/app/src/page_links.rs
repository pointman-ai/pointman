//! VEL-103: a web link clicked in a post opens beside its thread, as the Mac app's `Panels.openPage`
//! (macos/MessageBoardMac/Panels/Panels.swift) does while "Open web links in" says a pane: the page panel that thread
//! opened before shows the new page, else a new page panel opens beside the thread's panel; either way it takes the
//! focus. Set to your browser, or with page panels switched off (page.rs's `PAGE_PANES`), the link opens in your
//! browser (root.rs's `open_link`).
//!
//! A child module of panels.rs, so it reaches the panels' own makers (arranged.rs's `page_panel` and `put_beside`).

use gpui::{App, Context, Entity, Window};
use serde_json::json;

use super::*;
use crate::page::PagePanel;

impl Root {
    /// The thread a link was clicked in: the focused panel's (a thread panel's, a side thread's), else the window's.
    pub(crate) fn link_thread(&self) -> Option<String> {
        match self.panels.focused_panel() {
            Some(Panel::Thread(Some(s))) => s.thread.clone(),
            Some(Panel::Side(s)) => Some(s.thread.clone()),
            _ => self.current_thread(),
        }
    }

    /// The page panel `thread`'s links open in: one opened from that thread, not a file's (an artifact keeps to its
    /// file, as Swift's is a panel of its own kind).
    fn link_page(&self, thread: Option<&str>, cx: &App) -> Option<(TileId, Entity<PagePanel>)> {
        self.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
            Some(Panel::Page(v)) if v.read(cx).thread() == thread && self.artifact_content(v).is_none() => Some((t.id, v.clone())),
            _ => None,
        })
    }

    /// Web link `url`, clicked in `thread`, beside it: the thread's page panel shows it (a page still loading there
    /// stops for it), else a new page panel opens beside the thread's panel. It takes the focus and the keys.
    pub(crate) fn open_page_beside(&mut self, url: &str, thread: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.back_to_panels();
        self.panels.tiles.zoomed = None;
        if let Some((tile, v)) = self.link_page(thread.as_deref(), cx) {
            v.update(cx, |v, cx| v.show(url, cx));
            self.panels.tiles.focus(tile);
        } else {
            let mut spec = json!({"kind": "page", "url": url});
            if let Some(t) = &thread {
                spec["thread"] = json!(t);
            }
            let Some(panel) = spec.as_object().cloned().and_then(|s| self.page_panel(&s, window, cx)) else {
                self.status = "Couldn't open that page".into();
                cx.notify();
                return;
            };
            // beside the thread's panel where one shows it (the new tile goes after the focused one, focused)
            if let Some(beside) = thread.as_deref().and_then(|t| self.thread_tile(t)) {
                self.panels.tiles.focus(beside);
            }
            self.put_beside(panel);
        }
        self.status.clear();
        self.enter_panel(false, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use next_theme::settings::Settings;

    use super::*;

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

    /// a link clicked in a post, then the frame that opens it
    fn click(root: &Entity<Root>, link: &str, cx: &mut VisualTestContext) {
        root.update(cx, |r, cx| {
            r.open_link(link, cx);
        });
        draw(cx);
    }

    /// each page panel, in reading order: its tile, the link it shows, the thread it was opened from
    fn pages(root: &Entity<Root>, cx: &mut VisualTestContext) -> Vec<(TileId, String, Option<String>)> {
        root.read_with(cx, |r, cx| {
            r.panels
                .tiles
                .leaves()
                .iter()
                .filter_map(|t| match t.content.key().and_then(|k| r.panels.held.get(&k)) {
                    Some(Panel::Page(v)) => Some((t.id, v.read(cx).url().to_string(), v.read(cx).thread().map(str::to_string))),
                    _ => None,
                })
                .collect()
        })
    }

    #[gpui::test]
    fn a_clicked_link_opens_a_page_beside_its_thread_and_takes_the_focus(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(true));
        let (root, cx) = open(cx);
        let (thread, count) = root.read_with(cx, |r, _| (r.current_thread().expect("a thread open"), r.panels.count()));
        let beside = root.read_with(cx, |r, _| r.thread_tile(&thread)).expect("the thread's panel");
        click(&root, "https://example.com/a", cx);
        let pages = pages(&root, cx);
        assert_eq!(pages.iter().map(|p| (p.1.as_str(), p.2.as_deref())).collect::<Vec<_>>(), [("https://example.com/a", Some(thread.as_str()))]);
        let tile = pages[0].0;
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), count + 1);
            assert_eq!(r.panels.tiles.focused, tile, "the page takes the focus");
            let order: Vec<TileId> = r.panels.tiles.leaves().iter().map(|t| t.id).collect();
            let at = |id: TileId| order.iter().position(|t| *t == id).unwrap();
            assert_eq!(at(tile), at(beside) + 1, "right after its thread's panel: {order:?}");
            assert_eq!(r.status, "", "no line about the browser");
        });
        assert_eq!(cx.opened_url(), None, "not handed to the browser");
    }

    /// A second link from the same thread while its page is still loading (in a test window no web view is made, so
    /// the first page never finishes): the same panel, on the new page, asked of its view; no second panel.
    #[gpui::test]
    fn a_second_link_from_its_thread_takes_its_page_panel_even_mid_load(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(true));
        let (root, cx) = open(cx);
        click(&root, "https://example.com/a", cx);
        let first = pages(&root, cx);
        assert_eq!(first.len(), 1);
        // the keys go back to the thread, where the next link is clicked
        let thread = first[0].2.clone().expect("opened from the thread");
        cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                let t = r.thread_tile(&thread).expect("the thread's panel");
                r.panels.tiles.focus(t);
                r.enter_panel(false, window, cx);
            })
        });
        click(&root, "https://example.com/b", cx);
        let now = pages(&root, cx);
        assert_eq!(now.iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), ["https://example.com/b"], "one panel, on the new page");
        assert_eq!(now[0].0, first[0].0, "the same panel");
        root.read_with(cx, |r, cx| {
            assert_eq!(r.panels.tiles.focused, now[0].0, "it takes the focus again");
            let asked = match r.panels.focused_panel() {
                Some(Panel::Page(v)) => Some((v.read(cx).asked(), v.read(cx).title())),
                _ => None,
            };
            assert_eq!(asked, Some(("https://example.com/b".to_string(), "example.com".to_string())), "its view is asked for the new page");
            let kept = match r.panels.focused_panel() {
                Some(Panel::Page(v)) => v.read(cx).content().get("url").cloned(),
                _ => None,
            };
            assert_eq!(kept, Some(json!("https://example.com/b")), "the window keeps the page it's on, as Swift's content");
        });
    }

    /// Another thread's link gets a page panel of its own; the first thread's stays on its page.
    #[gpui::test]
    fn another_threads_link_opens_its_own_page_panel(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(true));
        let (root, cx) = open(cx);
        click(&root, "https://example.com/a", cx);
        let first = pages(&root, cx)[0].2.clone();
        assert!(first.is_some(), "opened from the window's thread");
        let (other_ix, other) = root.read_with(cx, |r, _| {
            let now = r.current_thread();
            r.items.iter().enumerate().find_map(|(ix, i)| i.thread.clone().filter(|t| Some(t) != now.as_ref()).map(|t| (ix, t))).expect("another thread")
        });
        cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                r.open_item(other_ix);
                let t = r.thread_tile(&other).expect("the window's thread panel, on it now");
                r.panels.tiles.focus(t);
                r.enter_panel(false, window, cx);
            })
        });
        draw(cx);
        click(&root, "https://example.com/c", cx);
        let urls: Vec<(String, Option<String>)> = pages(&root, cx).into_iter().map(|p| (p.1, p.2)).collect();
        assert_eq!(urls.len(), 2, "{urls:?}");
        assert!(urls.contains(&("https://example.com/a".to_string(), first)), "the first thread's stays on its page: {urls:?}");
        assert!(urls.contains(&("https://example.com/c".to_string(), Some(other))), "{urls:?}");
    }

    /// Your browser when you said so, or with page panels off: no panel; with them off, a line says why.
    #[gpui::test]
    fn a_link_opens_in_the_browser_when_you_say_or_page_panels_are_off(cx: &mut TestAppContext) {
        crate::page::force_panes(Some(false));
        let (root, cx) = open(cx);
        let count = root.read_with(cx, |r, _| r.panels.count());
        click(&root, "https://example.com/off", cx);
        assert!(pages(&root, cx).is_empty(), "no page panel");
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/off"));
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Opened in your browser: page panels are switched off");
        crate::page::force_panes(Some(true));
        root.update(cx, |r, _| r.board.borrow_mut().set_config(vec![(next_board::LINKS_KEY.to_string(), json!("browser"))])).unwrap();
        click(&root, "https://example.com/browser", cx);
        assert!(pages(&root, cx).is_empty(), "no page panel");
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/browser"));
        assert_eq!(root.read_with(cx, |r, _| (r.panels.count(), r.status.clone())), (count, String::new()), "your choice: no line");
    }
}
