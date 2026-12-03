//! Links opened from outside the app (VEL-94): a `pointman://` link clicked in a browser, a banner or another app, which
//! macOS hands to Pointman Next (its bundle declares the board's schemes, scripts/install-next.sh) whether it's running
//! or the link launched it. They wait in an `Inbox` until the window is up (main.rs), then Root follows each the way a
//! link tapped in a post goes (`Root::open_link`), once the board's first load is in.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::Context;

use super::{PENDING_LINK, Root, UNLOADED_LINK};
use crate::links::{self, Link};

/// What macOS has handed the app and the window hasn't taken yet: filled by gpui's `on_open_urls`, which can come before
/// the window opens (a link that launched the app), emptied by the window's poll.
#[derive(Clone, Default)]
pub struct Inbox(Rc<RefCell<Vec<String>>>);

impl Inbox {
    /// Links macOS opened in this app, kept in the order they came.
    pub fn push(&self, urls: Vec<String>) {
        self.0.borrow_mut().extend(urls);
    }

    /// Everything waiting, oldest first; the inbox is empty after.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

/// Whether a link from outside is one Root follows: the board's own (a thread, a post, a task, a file, a channel, a
/// profile or machine it has a panel for). A web link or anything else unreadable is dropped and logged, never opened:
/// the app only takes the board's schemes from macOS, so anything else here wasn't meant for it.
pub fn followed(link: &str) -> bool {
    match links::parse(link) {
        Link::Web(_) | Link::Unknown(_) => {
            eprintln!("outside link: not a board link, not opened: {}", shown(link));
            false
        }
        _ => true,
    }
}

impl Root {
    /// Links macOS opened in this app: the board's own are followed as a tapped link is, once the board's first load is
    /// in; anything else is logged and dropped.
    pub fn open_outside(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        for url in urls {
            // MB-820: a sign-in's finish is never followed (nor its token logged); it says where sign-ins start
            if links::finish_sign_in(&url) {
                eprintln!("outside link: a sign-in's finish, not followed");
                self.status = next_board::agents_writes::START_HERE.into();
                cx.notify();
                continue;
            }
            if followed(&url) {
                eprintln!("outside link: {}", shown(&url));
                self.outside.push((url, None));
            }
        }
        self.follow_outside(cx);
    }

    /// The links waiting, followed once the board has its first load (up to UNLOADED_LINK, then it says it couldn't);
    /// a thread's waits while the board may still be finding it (its channel's threads loading), up to PENDING_LINK,
    /// then says it couldn't, as a post link does.
    pub(super) fn follow_outside(&mut self, cx: &mut Context<Self>) {
        let Some((last, _)) = self.outside.last() else { return };
        if !self.board.borrow().loaded() {
            // a board that never loads (offline, signed out): the links are given up, and it says so (VEL-95)
            let since = *self.outside_unloaded.get_or_insert_with(Instant::now);
            self.status = if since.elapsed() > UNLOADED_LINK {
                let said =
                    format!("Couldn't open {}: your board hasn't loaded (offline, or signed out)", links::words(last));
                self.outside.clear();
                self.outside_unloaded = None;
                said
            } else {
                format!("Opening {}…", links::words(last))
            };
            cx.notify();
            return;
        }
        self.outside_unloaded = None;
        let now = Instant::now();
        for (link, since) in std::mem::take(&mut self.outside) {
            let since = since.unwrap_or(now);
            if let Link::Channel { channel, .. } = links::parse(&link)
                && !self.thread_on_board(&channel)
                && since.elapsed() <= PENDING_LINK
            {
                self.status = format!("Opening {}…", links::words(&link));
                self.outside.push((link, Some(since)));
                continue;
            }
            self.open_link(&link, cx);
        }
        cx.notify();
    }

    /// Whether a thread is where a link can open it: the one open, or one of a channel's threads the board has.
    fn thread_on_board(&self, thread: &str) -> bool {
        if self.current_thread().as_deref() == Some(thread) {
            return true;
        }
        let b = self.board.borrow();
        b.channels().iter().any(|c| c.id == thread)
    }
}

/// A link as the log shows it: at most 200 characters, on one line.
fn shown(link: &str) -> String {
    let one: String = link.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    match one.char_indices().nth(200) {
        Some((at, _)) => format!("{}…", &one[..at]),
        None => one,
    }
}

#[cfg(test)]
mod tests {
    use super::super::Area;
    use super::super::panels::{self, task_panels::Card};
    use super::*;
    use gpui::{Entity, TestAppContext, VisualTestContext};

    /// A window on the fixture board, nothing open yet, as a link that launched the app finds it.
    fn window(cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext) {
        window_on(next_board::fixture(), cx)
    }

    fn window_on(board: next_board::SharedBoard, cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) =
            cx.add_window_view(|window, cx| Root::new(board, next_theme::settings::Settings::default(), window, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        (root, cx)
    }

    /// Links from macOS, as main.rs hands them over, and the frame after.
    fn from_outside(root: &Entity<Root>, cx: &mut VisualTestContext, urls: &[&str]) {
        root.update(cx, |r, cx| r.open_outside(urls.iter().map(|u| u.to_string()).collect(), cx));
        cx.update(|window, cx| window.draw(cx).clear());
    }

    fn thread(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.read_with(cx, |r, _| r.current_thread())
    }

    #[gpui::test]
    fn a_thread_link_from_outside_opens_the_thread_at_its_post(cx: &mut TestAppContext) {
        let (root, cx) = window(cx);
        let posts = root.read_with(cx, |r, _| r.board.borrow().posts("ch_28818"));
        let n = posts[1].id.trim_start_matches("post_").to_string();
        from_outside(&root, cx, &[&format!("pointman://channel/28818?post={n}")]);
        assert_eq!(thread(&root, cx).as_deref(), Some("ch_28818"));
        assert_eq!(root.read_with(cx, |r, _| (r.post_ix, r.area)), (Some(1), Area::Thread), "its post selected");
        assert!(root.read_with(cx, |r, _| r.outside.is_empty()));
        assert_eq!(cx.opened_url(), None, "nothing handed to the browser");
    }

    #[gpui::test]
    fn a_post_link_from_outside_opens_its_thread_with_the_post_selected(cx: &mut TestAppContext) {
        let (root, cx) = window(cx);
        let posts = root.read_with(cx, |r, _| r.board.borrow().posts("ch_17421"));
        let n = posts[0].id.trim_start_matches("post_").to_string();
        from_outside(&root, cx, &[&format!("pointman://message/{n}")]);
        assert_eq!(thread(&root, cx).as_deref(), Some("ch_17421"));
        assert_eq!(root.read_with(cx, |r, _| (r.post_ix, r.area)), (Some(0), Area::Thread));
    }

    #[gpui::test]
    fn an_item_link_from_outside_opens_the_tasks_card(cx: &mut TestAppContext) {
        let (root, cx) = window(cx);
        from_outside(&root, cx, &["pointman://channel/28818", "pointman://item/VEL-32"]);
        let cards: Vec<String> = root.read_with(cx, |r, cx| {
            r.panels
                .held
                .values()
                .filter_map(|p| match p {
                    panels::Panel::Card(Card::Item(v, _)) => Some(v.read(cx).page_title()),
                    _ => None,
                })
                .collect()
        });
        assert_eq!(cards, ["VEL-32"]);
        assert_eq!(thread(&root, cx).as_deref(), Some("ch_28818"), "the thread stays beside it");
    }

    #[gpui::test]
    fn an_asset_link_from_outside_opens_the_file_at_its_version(cx: &mut TestAppContext) {
        let (root, cx) = window(cx);
        from_outside(&root, cx, &["pointman://channel/28818", "pointman://asset/9001?v=9101"]);
        let file = root.read_with(cx, |r, cx| {
            r.panels.held.values().find_map(|p| match p {
                panels::Panel::Card(Card::File(v, _)) => {
                    Some((v.read(cx).file().map(|f| f.id.clone()), v.read(cx).shown_version().map(|v| v.id.clone())))
                }
                _ => None,
            })
        });
        assert_eq!(file, Some((Some("file_9001".into()), Some("ver_9101".into()))));
        assert!(root.read_with(cx, |r, _| r.status.is_empty()), "{:?}", root.read_with(cx, |r, _| r.status.clone()));
    }

    #[gpui::test]
    fn an_unreadable_link_from_outside_opens_nothing(cx: &mut TestAppContext) {
        let (root, cx) = window(cx);
        from_outside(&root, cx, &["pointman://channel/28818"]);
        let before = (thread(&root, cx), root.read_with(cx, |r, _| r.panels.count()));
        from_outside(
            &root,
            cx,
            &["pointman://channel/abc", "pointman://", "https://example.com/x", "file:///etc/passwd"],
        );
        assert_eq!((thread(&root, cx), root.read_with(cx, |r, _| r.panels.count())), before, "the window as it was");
        assert_eq!(cx.opened_url(), None, "a web link from outside isn't handed to the browser");
        assert!(root.read_with(cx, |r, _| r.outside.is_empty() && r.pending_link.is_none()), "nothing left waiting");
    }

    /// MB-820/MB-1052: a sign-in's finish from a browser stays refused, now saying where sign-ins start.
    #[gpui::test]
    fn a_sign_ins_finish_from_outside_says_to_start_from_pointman(cx: &mut TestAppContext) {
        let (root, cx) = window(cx);
        from_outside(&root, cx, &["pointman://finish-sign-in#abcdefghijklmnopqrstuvwxyz"]);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Start sign-ins from Pointman");
        assert!(root.read_with(cx, |r, _| r.outside.is_empty()), "never followed");
        assert_eq!(cx.opened_url(), None);
    }

    #[gpui::test]
    fn a_thread_the_board_hasnt_found_waits_then_says_so(cx: &mut TestAppContext) {
        let (root, cx) = window(cx);
        let before = thread(&root, cx);
        from_outside(&root, cx, &["pointman://channel/999999"]);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Opening channel 999999…");
        assert_eq!(root.read_with(cx, |r, _| r.outside.len()), 1, "it waits for the board");
        root.update(cx, |r, cx| {
            if let Some((_, Some(since))) = r.outside.first_mut() {
                *since -= PENDING_LINK + std::time::Duration::from_millis(1);
            }
            r.sync_board(cx);
        });
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Couldn't find channel 999999 on this board");
        assert!(root.read_with(cx, |r, _| r.outside.is_empty()));
        assert_eq!(thread(&root, cx), before, "nothing else opened");
    }

    /// A board whose first load never comes (offline, signed out: VEL-95): the link waits, saying so, then is given up
    /// after UNLOADED_LINK with a line that says why, and nothing opens.
    #[gpui::test]
    fn a_link_while_the_board_never_loads_waits_then_says_why(cx: &mut TestAppContext) {
        let (root, cx) = window_on(next_board::fixture_with(|b| b.never_loads = true), cx);
        let before = thread(&root, cx);
        from_outside(&root, cx, &["pointman://channel/28818"]);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Opening channel 28818…");
        root.update(cx, |r, cx| r.sync_board(cx));
        assert_eq!(root.read_with(cx, |r, _| r.outside.len()), 1, "still waiting");
        root.update(cx, |r, cx| {
            if let Some(since) = r.outside_unloaded.as_mut() {
                *since -= UNLOADED_LINK + std::time::Duration::from_millis(1);
            }
            r.sync_board(cx);
        });
        assert_eq!(
            root.read_with(cx, |r, _| r.status.clone()),
            "Couldn't open channel 28818: your board hasn't loaded (offline, or signed out)"
        );
        assert!(root.read_with(cx, |r, _| r.outside.is_empty() && r.outside_unloaded.is_none()), "given up");
        assert_eq!(thread(&root, cx), before, "nothing opened");
        // a later link waits its own minute
        from_outside(&root, cx, &["pointman://channel/28818"]);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Opening channel 28818…");
    }

    /// A link to a reply in a side thread (pointman://channel/28818?post=<the reply>, as the board's own links name one)
    /// opens its thread with the side thread inside its panel, at that reply: on a live board it landed on the thread's
    /// newest post (VEL-95).
    #[gpui::test]
    fn a_link_to_a_side_threads_reply_opens_the_side_thread_at_it(cx: &mut TestAppContext) {
        use next_board::Board as _;
        let mut root_id = String::new();
        let board = next_board::fixture_with(|b| {
            root_id = b.posts("ch_28818")[1].id.clone();
            b.add_side("ch_28818", &root_id, 3, "velocity", |i| format!("reply {i}"));
        });
        let reply = board.borrow().side_posts("ch_28818", &root_id)[2].id.clone();
        let (root, cx) = window_on(board, cx);
        from_outside(&root, cx, &[&format!("pointman://channel/28818?post={}", reply.trim_start_matches("post_"))]);
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(thread(&root, cx).as_deref(), Some("ch_28818"));
        let sides: Vec<(String, Option<String>)> = root.read_with(cx, |r, cx| {
            let held = r.panels.held.values().filter_map(|p| match p {
                panels::Panel::Side(s) => Some(s),
                _ => None,
            });
            r.panels
                .inside
                .values()
                .chain(held)
                .map(|s| {
                    let v = s.posts.read(cx);
                    (s.root.clone(), v.selected().map(|i| v.posts()[i].id.clone()))
                })
                .collect()
        });
        assert_eq!(sides, [(root_id, Some(reply))], "its side thread, at the reply");
        assert!(root.read_with(cx, |r, _| r.status.is_empty()), "{:?}", root.read_with(cx, |r, _| r.status.clone()));
    }

    /// The same link while the side thread's replies are still loading, as on a live board (it asks for them as the side
    /// thread opens): its first post alone meanwhile, then at the reply once they come and the board's poll sees it.
    /// On the m4 the side thread kept its first post alone: nothing read it again (VEL-95).
    #[gpui::test]
    fn a_side_threads_reply_link_lands_on_it_once_the_replies_come(cx: &mut TestAppContext) {
        use next_board::Board as _;
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let root_id = fixture.borrow().posts("ch_28818")[1].id.clone();
        fixture.borrow_mut().add_side("ch_28818", &root_id, 3, "velocity", |i| format!("reply {i}"));
        let reply = fixture.borrow().side_posts("ch_28818", &root_id)[2].id.clone();
        fixture.borrow_mut().sides_later = true;
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = window_on(board, cx);
        let side = |root: &Entity<Root>, cx: &mut VisualTestContext| {
            root.read_with(cx, |r, cx| {
                let held = r.panels.held.values().filter_map(|p| match p {
                    panels::Panel::Side(s) => Some(s),
                    _ => None,
                });
                r.panels
                    .inside
                    .values()
                    .chain(held)
                    .map(|s| {
                        let v = s.posts.read(cx);
                        (s.root.clone(), v.posts().len(), v.selected().map(|i| v.posts()[i].id.clone()))
                    })
                    .collect::<Vec<_>>()
            })
        };
        from_outside(&root, cx, &[&format!("pointman://channel/28818?post={}", reply.trim_start_matches("post_"))]);
        assert_eq!(side(&root, cx), [(root_id.clone(), 1, None)], "its first post alone, nothing picked");
        fixture.borrow_mut().sides_come();
        root.update(cx, |r, cx| r.sync_board(cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(side(&root, cx), [(root_id, 4, Some(reply))], "at the reply once they're in");
    }

    /// A post's side thread opened with its replies button (PostEvent::OpenSide, as the chip's click sends it) while
    /// its replies are still loading: its first post alone meanwhile, then all of them once they come and the board's
    /// poll sees it. In Pointman Next it showed no replies at all (VEL-96).
    #[gpui::test]
    fn a_side_thread_opened_with_its_button_shows_its_replies_once_they_come(cx: &mut TestAppContext) {
        use next_board::Board as _;
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let root_id = fixture.borrow().posts("ch_28818")[1].id.clone();
        fixture.borrow_mut().add_side("ch_28818", &root_id, 3, "velocity", |i| format!("reply {i}"));
        fixture.borrow_mut().sides_later = true;
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = window_on(board, cx);
        from_outside(&root, cx, &["pointman://channel/28818"]);
        assert_eq!(thread(&root, cx).as_deref(), Some("ch_28818"));
        let posts = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the thread's posts");
        cx.update(|_, cx| {
            let ctx = posts.read(cx).ctx().clone();
            ctx.emit(next_posts::ctx::PostEvent::OpenSide(root_id.clone()), cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let shown = |root: &Entity<Root>, cx: &mut VisualTestContext| {
            root.read_with(cx, |r, cx| {
                r.panels.inside.values().map(|s| (s.root.clone(), s.posts.read(cx).posts().len())).collect::<Vec<_>>()
            })
        };
        assert_eq!(shown(&root, cx), [(root_id.clone(), 1)], "inside its thread's panel, its first post alone");
        fixture.borrow_mut().sides_come();
        root.update(cx, |r, cx| r.sync_board(cx));
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(shown(&root, cx), [(root_id, 4)], "its replies once they're in");
    }

    #[test]
    fn the_inbox_keeps_links_in_order_until_taken() {
        let inbox = Inbox::default();
        let macos = inbox.clone();
        macos.push(vec!["pointman://channel/40".into()]);
        macos.push(vec!["pointman://item/VEL-94".into(), "pointman://asset/12".into()]);
        assert_eq!(inbox.take(), vec!["pointman://channel/40", "pointman://item/VEL-94", "pointman://asset/12"]);
        assert!(inbox.take().is_empty(), "taken once");
    }

    #[test]
    fn board_links_are_followed_and_others_are_not() {
        for link in [
            "pointman://channel/40?post=1170",
            "pointman://message/1170",
            "pointman://item/VEL-94",
            "pointman://asset/2610?v=70&t=3",
            "messageboard://channel/40",
            "pointman://member/velocity",
        ] {
            assert!(followed(link), "{link}");
        }
        for link in [
            "https://example.com",
            "pointman://channel/abc",
            "pointman://",
            "pointman://asset/x",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "",
        ] {
            assert!(!followed(link), "{link}");
        }
    }

    #[test]
    fn a_logged_link_is_one_short_line() {
        assert_eq!(shown("pointman://channel/40"), "pointman://channel/40");
        assert_eq!(shown("pointman://x\ny"), "pointman://x y");
        let long = format!("pointman://{}", "a".repeat(400));
        assert_eq!(shown(&long).chars().count(), 201);
    }
}
