//! A file link tapped in a post (VEL-84): `pointman://asset/2610?v=70&t=12.5` opens the file in a panel beside the
//! thread, as the Mac app's do (Navigator.open's `.asset`, MB-737; task_panels.rs's `open_file_panel`), at that version,
//! a video or audio at that moment once its player has it (next-files' asset_link.rs). A panel needs the window, so the
//! link waits for the frame, as a task ref's card does.
//!
//! A file tile in a post (VEL-102) opens the same way, at the version the post attached, its Files screen on the post's
//! thread (Swift's Attachment.route: `.asset(…, thread:)`): `open_post_file`, which every view of posts calls.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{Context, Window};

use super::Root;

/// A file link: its file, version and moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct At {
    pub file: String,
    pub version: Option<String>,
    pub seek: Option<f64>,
    /// the thread whose files its Files screen lists (none: the thread you were last in)
    pub thread: Option<String>,
}

impl Root {
    /// The file's panel, as the frame draws.
    pub(super) fn open_asset(&mut self, file: &str, version: Option<String>, seek: Option<f64>, cx: &mut Context<Self>) {
        self.asset_at = Some(At { file: file.to_string(), version, seek, thread: None });
        cx.notify();
    }

    /// A file tile clicked in a post (`PostEvent::OpenFile`), or Enter on it ringed: its panel, as the frame draws, at
    /// the version the post attached, its Files screen on `thread` (the post's).
    pub(super) fn open_post_file(&mut self, file: &str, version: Option<String>, thread: Option<String>, cx: &mut Context<Self>) {
        self.asset_at = Some(At { file: file.to_string(), version, seek: None, thread });
        cx.notify();
    }

    /// The frame: a file link waiting, opened in its panel (one already showing the file comes forward at the version).
    pub(super) fn open_asset_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.asset_at.take()
            && self.open_file_panel(&at.file, at.version, at.seek, at.thread.as_deref(), window, cx).is_none()
        {
            self.status = "Couldn't open that file".into();
        }
        // and the artifact panels: a page waited for, a newer version, a layout's kept one (artifact.rs)
        self.follow_artifacts(window, cx);
        // and a secret's store form: one an Add it asked for, and what a store came to (secret_form.rs)
        self.follow_secrets(window, cx);
        // VEL-105 step 6: and a profile's Edit description (profile_sheets.rs)
        self.follow_words(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::super::panels::{self, task_panels::Card};
    use super::*;
    use gpui::Entity;

    /// A file link in a post opens the file in a panel beside the thread, at the version it names; another link to it,
    /// with a moment, brings the same panel forward, the moment waiting for its player.
    #[gpui::test]
    fn an_asset_link_opens_its_file_in_a_panel_at_its_version(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        let panel = |cx: &mut gpui::VisualTestContext| {
            root.read_with(cx, |r, cx| {
                r.panels.held.values().find_map(|p| match p {
                    panels::Panel::Card(Card::File(v, _)) => {
                        Some((v.read(cx).file().map(|f| f.id.clone()), v.read(cx).shown_version().map(|v| v.id.clone())))
                    }
                    _ => None,
                })
            })
        };
        // tapped in a post: a thread is open
        root.update(cx, |r, cx| {
            r.open_link("pointman://thread/28818", cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        root.update(cx, |r, cx| r.open_link("pointman://asset/9001?v=9101", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(panel(cx), Some((Some("file_9001".into()), Some("ver_9101".into()))), "its older version, as the link says");
        let count = root.read_with(cx, |r, _| r.panels.count());
        root.update(cx, |r, cx| r.open_link("pointman://asset/9001?t=12.5", cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), count, "the same panel, forward");
        let seek = root.read_with(cx, |r, cx| {
            r.panels.held.values().find_map(|p| match p {
                panels::Panel::Card(Card::File(v, _)) => v.read(cx).seek_wanted().map(|s| (s.file.clone(), s.at)),
                _ => None,
            })
        });
        assert_eq!(seek, Some(("file_9001".to_string(), 12.5)), "the moment waits for its player");
        assert!(root.read_with(cx, |r, _| r.status.is_empty()), "no line saying it can't: {:?}", root.read_with(cx, |r, _| r.status.clone()));
    }

    /// The File panel beside the thread (none, or one), as (its file, the version it shows, the thread its Files lists).
    fn file_panel(root: &Entity<Root>, cx: &mut gpui::VisualTestContext) -> Option<(Option<String>, Option<String>, Option<String>)> {
        root.read_with(cx, |r, cx| {
            r.panels.held.values().find_map(|p| match p {
                panels::Panel::Card(Card::File(v, s)) => {
                    Some((v.read(cx).file().map(|f| f.id.clone()), v.read(cx).shown_version().map(|v| v.id.clone()), s.thread.clone()))
                }
                _ => None,
            })
        })
    }

    /// A file tile clicked in a post (VEL-102): its file in a panel beside the thread, its Files on the post's thread, as
    /// Swift's tile opens (Attachment.route); at the version the post attached, else its newest. Before, the click did
    /// nothing: no view of posts took `OpenFile`.
    #[gpui::test]
    fn a_file_tile_in_a_post_opens_its_file_in_a_panel(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        root.update(cx, |r, cx| {
            r.open_link("pointman://thread/30003", cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(file_panel(&root, cx), None, "none yet");
        let tap = |file: &str, version: Option<&str>, cx: &mut gpui::VisualTestContext| {
            let v = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the posts view");
            let ctx = v.read_with(cx, |v, _| v.ctx().clone());
            let e = next_posts::PostEvent::OpenFile { file: file.into(), version: version.map(Into::into) };
            cx.update(|_, cx| ctx.emit(e, cx));
            cx.update(|window, cx| window.draw(cx).clear());
        };
        // post_70008's file, attached with no version: its newest
        tap("file_9001", None, cx);
        assert_eq!(file_panel(&root, cx), Some((Some("file_9001".into()), Some("ver_9102".into()), Some("thr_30003".into()))));
        // attached at its older version: that one, in the same panel
        let count = root.read_with(cx, |r, _| r.panels.count());
        tap("file_9001", Some("ver_9101"), cx);
        assert_eq!(file_panel(&root, cx), Some((Some("file_9001".into()), Some("ver_9101".into()), Some("thr_30003".into()))));
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), count, "the same panel, forward");
        assert!(root.read_with(cx, |r, _| r.status.is_empty()), "{:?}", root.read_with(cx, |r, _| r.status.clone()));
    }

    /// The same in a side thread's posts: the side thread's handler takes the tile too.
    #[gpui::test]
    fn a_file_tile_in_a_side_thread_opens_its_file_in_a_panel(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        root.update(cx, |r, cx| {
            r.open_link("pointman://thread/30003", cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        root.update_in(cx, |r, window, cx| r.open_side("thr_30003", "post_70008", None, panels::SidePlace::Inside, false, window, cx));
        let posts = root.read_with(cx, |r, _| r.keyed_side().map(|(_, s)| s.posts.clone())).expect("the side thread is open");
        let ctx = posts.read_with(cx, |v, _| v.ctx().clone());
        cx.update(|_, cx| ctx.emit(next_posts::PostEvent::OpenFile { file: "file_9001".into(), version: Some("ver_9101".into()) }, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(file_panel(&root, cx), Some((Some("file_9001".into()), Some("ver_9101".into()), Some("thr_30003".into()))));
    }

    /// A picture in a post on a board with no `image()` bytes (as a live board has none): its tile asks for a copy at
    /// its size and waits; once the board says the copy is in (its version moves, as a live board's does when a fetch
    /// lands), the window reads the posts again and the tile, drawn again, has it. Before, it said "Loading…" for good.
    #[gpui::test]
    fn a_posts_picture_is_drawn_once_its_copy_is_in(cx: &mut gpui::TestAppContext) {
        use next_posts::picture::{CARD_PX, Picture};
        // file_9001's newest picture, render-v2.jpg: none of the fixture's `image()` bytes
        const V2: &str = "6ca5991d98816767f5e81964aca1c084c48509bde2524cc8b3bd3bad5877bcc8";
        cx.update(|cx| next_theme::install(cx, "day"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let log = fixture.borrow_mut().log_media();
        fixture.borrow_mut().media_held.insert(V2.into());
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board, next_theme::settings::Settings::default(), window, cx));
        root.update(cx, |r, cx| {
            r.open_link("pm:post:post_70008", cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let asks = || log.lock().unwrap().iter().filter(|(s, px)| s == V2 && *px == Some(CARD_PX)).count();
        let waiting = asks();
        assert!(waiting > 0, "the tile asked for its copy, at its size");
        assert!(log.lock().unwrap().iter().all(|(s, px)| s != V2 || px.is_some()), "never the whole file");
        // in, and the board says so
        fixture.borrow_mut().media_held.clear();
        fixture.borrow_mut().set_status("thr_30003", vec![]);
        root.update(cx, |r, cx| r.sync_board(cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(asks() > waiting, "the posts drawn again: the tile asked again");
        let v = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the posts view");
        let ctx = v.read_with(cx, |v, _| v.ctx().clone());
        assert!(matches!(ctx.picture("file_9001", None, CARD_PX), Picture::Path(_)), "and has its copy");
    }

    /// Today's posts send a file tile on as its link (next-today's `file_link`): the link names the file and the version.
    #[test]
    fn todays_file_link_names_the_file_and_its_version() {
        use crate::links::{Link, parse};
        let want = |v: Option<&str>| Link::File { file: "file_9001".into(), version: v.map(Into::into), seek: None };
        assert_eq!(parse("pointman://asset/file_9001?v=ver_9101"), want(Some("ver_9101")));
        assert_eq!(parse("pointman://asset/file_9001"), want(None));
    }

    /// `POINTMAN_NEXT_OPEN=asset-panel`, as main.rs opens it, for stills: a thread, and the link's panel beside it.
    #[gpui::test]
    fn asset_panel_opens_a_thread_with_a_file_links_panel(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
        let action = crate::opens_at_launch(Some("asset-panel")).expect("a value it knows");
        root.update_in(cx, |r, window, cx| assert!(crate::open_at_launch(r, action, window, cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(root.read_with(cx, |r, _| r.current_thread()).is_some(), "a thread's open");
        let shown = root.read_with(cx, |r, cx| {
            r.panels.held.values().find_map(|p| match p {
                panels::Panel::Card(Card::File(v, _)) => v.read(cx).shown_version().map(|v| v.id.clone()),
                _ => None,
            })
        });
        assert_eq!(shown.as_deref(), Some("ver_9101"), "{}", crate::ASSET_PANEL_LINK);
    }
}
