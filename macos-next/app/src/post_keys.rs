//! The selected post's keys that weren't built (VEL-101), as ThreadView.swift's `postKey` does them, in the thread and
//! in a side thread:
//!   - y copies its text, ⇧Y its link (Copy Its Text, Copy Its Link)
//!   - r, then 1 to 6, reacts with that one of Swift's six (quickReactions); Esc lets go of r, and any other key does
//!     what it does (the status line says which number is which while it waits, as ReactKeysHint does)
//!   - t opens its task's card (its first chip's), p its author's profile, w the workflow it links in Workflows
//!   - o replies in its side thread, its box ready (in a side thread: that side thread's box)
//!   - u goes to the post it answers, as a click on its quote does
//!   - z opens every long changed file folded in it, or folds them again (FoldKeys)
//!
//! With no post picked, each picks the newest first (PostKeys.picksFirst). In an archived thread, r and o say so
//! (ThreadArchiveKeys). ⇧T opens Link to Task…'s picker (link_task.rs), whose keys come first while it's up.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{Context, Window};
use next_board::Post;

use super::Root;
use super::post_menu::{REACTIONS, post_link};

/// the keys.toml actions this module does
pub const KEYS: [&str; 10] = [
    "post.copy_text", "post.copy_link", "post.react", "post.task", "post.link_task", "post.reply", "post.workflow", "post.author",
    "post.replied_to", "post.unfold",
];

/// the keys an archived thread refuses here (ThreadArchiveKeys.changes)
const CHANGES: [&str; 3] = ["post.react", "post.reply", "post.link_task"];

pub const ARCHIVED: &str = "This thread is archived: unarchive it first";

/// What r waits with, on the status line: which number is which reaction (ReactKeysHint), then esc.
pub fn react_hint() -> String {
    let picks: Vec<String> = REACTIONS.iter().enumerate().map(|(i, e)| format!("{} {e}", i + 1)).collect();
    format!("React: {}   esc", picks.join("  "))
}

/// The keys' own state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostKeys {
    /// r is waiting for a number, on this post: its thread and id
    pub reacting: Option<(String, String)>,
    /// w opened Workflows before its view was made: the workflow to show once it is
    pub workflow: Option<String>,
    /// Link to Task…'s picker, while it's up (link_task.rs)
    pub link: Option<super::link_task::LinkTask>,
    /// a decision's Other…, for the next frame (a thread panel takes the keys first): its thread, its post, and the
    /// side thread it was in
    pub answer: Option<(String, String, Option<String>)>,
}

/// The workflow a post links: the first core found in its words (WorkflowRefs.links), by name.
pub fn workflow_of(activity: &[next_board::PostActivity], post: &str) -> Option<String> {
    use next_board::pb::__buffa::oneof::object_ref::Kind as K;
    activity.iter().find(|a| a.post.as_option().is_some_and(|p| p.id == post))?.refs.iter().find_map(|r| match r.object.as_option()?.kind.as_ref()? {
        K::Workflow(w) => Some(if w.name.is_empty() { w.id.clone() } else { w.name.clone() }),
        _ => None,
    })
}

impl Root {
    /// One of KEYS on the thread's selected post; none picked: the newest is picked first.
    pub(super) fn run_post_key(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(thread) = self.current_thread() else { return false };
        let Some(ix) = self.post_ix else { return self.run("thread.select_post", window, cx) };
        let Some(p) = self.board.borrow().posts(&thread).get(ix).cloned() else { return false };
        self.post_key(id, &thread, &p, None, window, cx)
    }

    /// One of KEYS on a side thread's selected post (its panel `key`); none picked: its newest is picked first.
    pub(super) fn run_side_post_key(&mut self, key: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let side = self.panels.inside.get(key).or_else(|| match self.panels.held.get(key) {
            Some(super::panels::Panel::Side(s)) => Some(s),
            _ => None,
        });
        let Some((thread, root, posts)) = side.map(|s| (s.thread.clone(), s.root.clone(), s.posts.clone())) else { return false };
        let picked = {
            let v = posts.read(cx);
            v.selected().and_then(|i| v.posts().get(i).cloned())
        };
        let Some(p) = picked else {
            posts.update(cx, |v, cx| {
                let last = v.posts().len().checked_sub(1);
                v.select(last, cx);
            });
            return true;
        };
        self.post_key(id, &thread, &p, Some(&root), window, cx)
    }

    /// What the key does to `p`, in `thread` (`side`: the side thread's root, there).
    fn post_key(&mut self, id: &str, thread: &str, p: &Post, side: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if CHANGES.contains(&id) && self.thread_archived(thread, cx) {
            self.status = ARCHIVED.into();
            return true;
        }
        let post = p.id.as_str();
        match id {
            "post.copy_text" => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(next_board::post_text(p)));
                self.status = "Copied the post".into();
            }
            "post.copy_link" => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(post_link(thread, post)));
                self.status = "Copied the post's link".into();
            }
            "post.react" => {
                self.post_keys.reacting = Some((thread.to_string(), post.to_string()));
                self.status = react_hint();
            }
            "post.task" => match p.tasks.first() {
                Some(t) => {
                    let task = if t.id.is_empty() { t.name.clone() } else { t.id.clone() };
                    self.open_link(&format!("pm:task:{task}"), cx);
                }
                None => self.status = "That post isn't about a task".into(),
            },
            "post.link_task" => {
                self.ask_link_task(thread, post, cx);
                window.focus(&self.focus);
            }
            "post.reply" => self.reply_in_side(thread, post, window, cx),
            "post.workflow" => {
                let name = workflow_of(&self.board.borrow().activity(thread), post);
                match name {
                    Some(name) => self.show_workflow(name, window, cx),
                    None => self.status = "That post doesn't link a workflow".into(),
                }
            }
            "post.author" => match p.author.as_option().map(|a| a.name.clone()).filter(|h| !h.is_empty()) {
                Some(h) => {
                    self.open_link(&format!("pm:member:{h}"), cx);
                }
                None => self.status = "That post has no author to open".into(),
            },
            "post.replied_to" => match p.reply_to.as_option().map(|r| r.id.clone()) {
                Some(to) => self.go_to_answered(thread, &to, side, cx),
                None => self.status = "That post doesn't answer another".into(),
            },
            "post.unfold" => {
                let view = match side {
                    Some(root) => self.panels.inside.values().chain(self.panels.held.values().filter_map(|h| match h {
                        super::panels::Panel::Side(s) => Some(s),
                        _ => None,
                    })).find(|s| s.thread == thread && s.root == root).map(|s| s.posts.clone()),
                    None => self.posts_view.clone(),
                };
                let done = view.is_some_and(|v| v.update(cx, |v, cx| v.toggle_files(post, cx)));
                if !done {
                    self.status = "That post has no folded files".into();
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Link to Task…'s picker's keys while it's up (link_task.rs); else, while r waits: 1 to 6 react with that one, Esc
    /// lets go; any other key lets go and does what it does (false).
    pub(super) fn react_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        if self.post_keys.link.is_some() {
            return self.link_task_key(ks, cx);
        }
        // ⌘C with words selected in posts (next-posts' select.rs): copied
        if ks.key == "c" && ks.modifiers.platform && ks.modifiers.number_of_modifiers() == 1
            && let Some(words) = self.selected_words(cx)
        {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(words));
            self.status = "Copied".into();
            cx.notify();
            return true;
        }
        let Some((_, post)) = self.post_keys.reacting.take() else { return false };
        self.status.clear();
        cx.notify();
        let plain = ks.modifiers.number_of_modifiers() == 0;
        if plain && ks.key == "escape" {
            return true;
        }
        match ks.key.parse::<usize>().ok().filter(|n| plain && (1..=REACTIONS.len()).contains(n)) {
            Some(n) => {
                self.react(&post, REACTIONS[n - 1], cx);
                true
            }
            None => false,
        }
    }

    /// The words selected in any posts here (the thread's, a thread panel's, a side thread's), by drag.
    pub(super) fn selected_words(&self, cx: &Context<Self>) -> Option<String> {
        let held = self.panels.held.values().filter_map(|h| match h {
            super::panels::Panel::Thread(Some(s)) => s.posts_view.clone(),
            super::panels::Panel::Side(s) => Some(s.posts.clone()),
            _ => None,
        });
        let inside = self.panels.inside.values().map(|s| s.posts.clone());
        self.posts_view.clone().into_iter().chain(held).chain(inside).find_map(|v| v.read(cx).selected_text())
    }

    /// u: the post it answers, picked and in view, as its quote's click lands there; in a side thread, there. One that
    /// isn't in these posts opens as its link does (another thread, or not loaded yet).
    fn go_to_answered(&mut self, thread: &str, to: &str, side: Option<&str>, cx: &mut Context<Self>) {
        if let Some(root) = side {
            let view = self.panels.inside.values().chain(self.panels.held.values().filter_map(|h| match h {
                super::panels::Panel::Side(s) => Some(s),
                _ => None,
            })).find(|s| s.thread == thread && s.root == root).map(|s| s.posts.clone());
            if let Some(v) = view
                && v.read(cx).posts().iter().any(|p| p.id == to)
            {
                let ctx = v.read(cx).ctx().clone();
                ctx.emit(next_posts::PostEvent::GoTo(to.to_string()), cx);
                return;
            }
        } else if self.reveal(thread, to) {
            if let Some(v) = self.posts_view.clone() {
                let ctx = v.read(cx).ctx().clone();
                ctx.emit(next_posts::PostEvent::GoTo(to.to_string()), cx);
            }
            return;
        }
        self.open_link(&format!("pm:post:{to}"), cx);
    }

    /// w: Workflows (its panel, if one is open, else its screen) with the post's workflow open beside the list.
    fn show_workflow(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.run("go.workflows", window, cx);
        self.post_keys.workflow = Some(name);
        self.post_keys_frame(window, cx);
    }

    /// A decision's Other… (DecisionCard.swift): the reply box of the thread or side thread it's in, the keys in it,
    /// takes your own words as its answer (next-reply's `answer_in_words`).
    fn answer_in_words(&mut self, thread: &str, post: &str, side: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = side {
            self.open_side(thread, root, (root != post).then_some(post), super::panels::SidePlace::Inside, true, window, cx);
            let reply = self.panels.inside.values().chain(self.panels.held.values().filter_map(|h| match h {
                super::panels::Panel::Side(s) => Some(s),
                _ => None,
            })).find(|s| s.thread == thread && s.root == root).map(|s| s.reply.clone());
            if let Some(r) = reply {
                r.update(cx, |r, cx| {
                    r.answer_in_words(thread, post, cx);
                    r.focus(cx);
                });
            }
            return;
        }
        if !self.show_thread(thread, cx) {
            return;
        }
        self.ring_off(cx);
        self.area = super::Area::Thread;
        self.reply.update(cx, |r, cx| {
            r.answer_in_words(thread, post, cx);
            r.focus(cx);
        });
    }

    /// Each frame: a decision's Other…, and a workflow w asked for, shown once its Workflows view is there.
    pub(super) fn post_keys_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((thread, post, side)) = self.post_keys.answer.take() {
            self.answer_in_words(&thread, &post, side.as_deref(), window, cx);
        }
        let Some(name) = self.post_keys.workflow.clone() else { return };
        let panel = self.panels.focused_key().and_then(|k| match self.panels.held.get(&k) {
            Some(super::panels::Panel::Workflows(v)) => Some(v.clone()),
            _ => None,
        });
        let Some(v) = panel.or_else(|| self.workflows.clone()) else { return };
        self.post_keys.workflow = None;
        v.update(cx, |v, cx| {
            v.set_search(&name, cx);
            v.open_row(0, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::post_writes::tests::{Fixture, draw, run, select, status, window};
    use gpui::{Focusable as _, VisualTestContext};
    use next_board::Board as _;

    fn key(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, k: &str) -> bool {
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&gpui::Keystroke::parse(k).unwrap(), window, cx)));
        draw(cx);
        done
    }

    fn clip(cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()))
    }

    fn mine(fixture: &Fixture, thread: &str, root: &gpui::Entity<Root>, cx: &mut VisualTestContext, words: &str) -> String {
        let id = fixture.borrow_mut().reply(thread, words).unwrap().id;
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        id
    }

    /// The hint r waits with: each number's reaction, Swift's six in order, then esc.
    #[test]
    fn r_waits_saying_which_number_is_which() {
        assert_eq!(react_hint(), "React: 1 👍  2 👀  3 ✅  4 ❤️  5 😂  6 🔥   esc");
        assert_eq!(KEYS.len(), 10);
    }

    /// y copies the selected post's text, ⇧Y its link (keys.toml's post.copy_text and post.copy_link); with none picked,
    /// the key picks the newest first.
    #[gpui::test]
    fn y_and_shift_y_copy_the_posts_text_and_link(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let post = mine(&fixture, &thread, &root, cx, "yank me");
        root.update(cx, |r, _| r.post_ix = None);
        assert!(run(&root, cx, "post.copy_text"));
        assert!(root.read_with(cx, |r, _| r.post_ix).is_some(), "none picked: the newest picked first");
        select(&root, cx, &fixture, &thread, &post);
        assert!(run(&root, cx, "post.copy_text"));
        assert_eq!(clip(cx).as_deref(), Some("yank me"));
        assert_eq!(status(&root, cx), "Copied the post");
        assert!(run(&root, cx, "post.copy_link"));
        assert_eq!(clip(cx), Some(post_link(&thread, &post)));
        assert_eq!(status(&root, cx), "Copied the post's link");
    }

    /// r, then 4: ❤️ on the selected post; r then Esc reacts with nothing; r then another key lets go of r and that key
    /// does what it does.
    #[gpui::test]
    fn r_then_a_number_reacts_and_esc_lets_go(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        select(&root, cx, &fixture, &thread, &decision);
        let me = next_board::pb::MemberRef { name: "james".into(), ..Default::default() };
        let has = |f: &Fixture, e: &str| next_board::reactions::mine(&f.borrow().activity(&thread), &decision, e, &me);
        assert!(run(&root, cx, "post.react"));
        assert_eq!(status(&root, cx), react_hint());
        assert!(key(&root, cx, "4"));
        assert!(has(&fixture, "❤️"), "4: ❤️");
        assert!(root.read_with(cx, |r, _| r.post_keys.reacting.is_none()));
        assert!(run(&root, cx, "post.react"));
        assert!(key(&root, cx, "escape"));
        assert!(root.read_with(cx, |r, _| r.post_keys.reacting.is_none()) && status(&root, cx).is_empty(), "Esc: let go");
        assert!(run(&root, cx, "post.react"));
        assert!(root.update(cx, |r, cx| !r.react_key(&gpui::Keystroke::parse("j").unwrap(), cx)), "j: not r's, let go");
        assert!(root.read_with(cx, |r, _| r.post_keys.reacting.is_none()));
        assert!(!has(&fixture, "👍") && !has(&fixture, "🔥"), "nothing else reacted");
    }

    /// t opens the post's task's card (its first); p its author's profile; u the post it answers; w says when it links
    /// no workflow. On a post with none of those, each says so in Swift's words.
    #[gpui::test]
    fn t_p_u_and_w_open_what_the_post_names_or_say_it_names_none(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let plain = mine(&fixture, &thread, &root, cx, "no task here");
        select(&root, cx, &fixture, &thread, &plain);
        assert!(run(&root, cx, "post.task"));
        assert_eq!(status(&root, cx), "That post isn't about a task");
        assert!(run(&root, cx, "post.replied_to"));
        assert_eq!(status(&root, cx), "That post doesn't answer another");
        assert!(run(&root, cx, "post.workflow"));
        assert_eq!(status(&root, cx), "That post doesn't link a workflow");
        assert!(run(&root, cx, "post.unfold"));
        assert_eq!(status(&root, cx), "That post has no folded files");
        // p: its author's profile, beside the thread, as a click on their name (asked of the next frame)
        let asked = cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                r.run("post.author", window, cx);
                r.refs_deferred.as_ref().map(|x| x.title.clone())
            })
        });
        assert_eq!(asked.as_deref(), Some("james"), "its author's profile asked for");
        draw(cx);
        // u on an answer: the post it answers, picked
        let first = fixture.borrow().posts(&thread).first().map(|p| p.id.clone()).unwrap();
        let answer = fixture
            .borrow_mut()
            .send(&thread, next_board::Outgoing { text: "re".into(), reply_to: Some(first.clone()), ..Default::default() })
            .unwrap()
            .id;
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        select(&root, cx, &fixture, &thread, &answer);
        assert!(run(&root, cx, "post.replied_to"));
        let ix = fixture.borrow().posts(&thread).iter().position(|p| p.id == first).unwrap();
        assert_eq!(root.read_with(cx, |r, _| r.post_ix), Some(ix), "the post it answers, picked");
    }

    /// ⌘C with words selected in the thread's posts copies them ("Copied"); with none, ⌘C isn't the posts'.
    #[gpui::test]
    fn cmd_c_copies_the_words_selected_in_the_posts(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let post = mine(&fixture, &thread, &root, cx, "copy these words");
        let copy = gpui::Keystroke::parse("cmd-c").unwrap();
        assert!(root.update(cx, |r, cx| !r.react_key(&copy, cx)), "nothing selected: not ours");
        let v = root.read_with(cx, |r, _| r.posts_view.clone()).unwrap();
        let region = v.read_with(cx, |v, _| v.ctx().text_regions().into_iter().find(|t| t.post == post).map(|t| t.block)).expect("its words drawn");
        v.update(cx, |v, _| {
            *v.ctx().selection.borrow_mut() = Some(next_posts::select::Selection { post: post.clone(), anchor: (region, 5), head: (region, 10), dragging: false });
        });
        assert!(root.update(cx, |r, cx| r.react_key(&copy, cx)));
        assert_eq!(clip(cx).as_deref(), Some("these"));
        assert_eq!(status(&root, cx), "Copied");
    }

    /// o on a post: its side thread inside the panel, typing (Reply in Side Thread's key).
    #[gpui::test]
    fn o_opens_the_posts_side_thread_to_type_in(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        select(&root, cx, &fixture, &thread, &decision);
        assert!(run(&root, cx, "post.reply"));
        draw(cx);
        let open = root.read_with(cx, |r, _| r.panels.inside.values().any(|s| s.thread == thread && s.root == decision));
        assert!(open, "its side thread, inside the panel");
    }

    /// z on a post with a changed file over 20 lines: opened, then folded again; on a post with none it says so.
    #[gpui::test]
    fn z_opens_a_posts_long_files_then_folds_them(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let patch = format!("@@ -1,25 +1,25 @@\n{}", (0..25).map(|i| format!("+line {i}")).collect::<Vec<_>>().join("\n"));
        let post: next_board::Post = serde_json::from_value(serde_json::json!({"id": "post_79001", "thread": {"id": thread},
            "author": {"id": "mem_20805", "name": "velocity"}, "createdAt": "2026-11-12T04:00:00Z",
            "blocks": [{"id": "block_79001", "code": {"diff": {"files": [{"path": "big.rs", "status": "modified", "patch": patch}]}}}]}))
        .expect("a post");
        assert_eq!(next_posts::blocks::long_files(&post), ["post_79001-b0-f0"]);
        fixture.borrow_mut().arrive(post);
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        select(&root, cx, &fixture, &thread, "post_79001");
        let open = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext| {
            let v = root.read_with(cx, |r, _| r.posts_view.clone()).unwrap();
            v.read_with(cx, |v, _| v.ctx().state.borrow().expanded.contains("post_79001-b0-f0"))
        };
        assert!(!open(&root, cx), "folded to start");
        assert!(run(&root, cx, "post.unfold"));
        assert!(open(&root, cx), "z: open");
        assert!(run(&root, cx, "post.unfold"));
        assert!(!open(&root, cx), "z again: folded");
    }

    /// The window's key monitor (`Root::on_key`), as the app starts it: every key typed goes to it first.
    fn monitor(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| crate::monitor_keys(root.clone(), window.window_handle().window_id(), cx).detach());
    }

    /// Keys typed as the Mac sends them: to the monitor, then the field with the focus. The profile asked for, if one.
    fn typed(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, keys: &str) -> Option<String> {
        cx.simulate_keystrokes(keys);
        let asked = root.read_with(cx, |r, _| r.refs_deferred.as_ref().map(|x| x.title.clone()));
        draw(cx);
        asked
    }

    /// VEL-148: a side thread open in the thread's panel, with the keys, then a click in the thread's own reply box: "p"
    /// and the other post keys typed there go in the box and nothing else happens (they opened the side thread's post's
    /// author, reacted, followed, moved in it).
    #[gpui::test]
    fn post_keys_typed_in_the_threads_box_with_a_side_thread_open_are_typed(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        fixture.borrow_mut().add_side(&thread, &decision, 2, "james", |i| format!("reply {i}"));
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        let (t, d) = (thread.clone(), decision.clone());
        cx.update(|window, cx| root.update(cx, |r, cx| r.open_side(&t, &d, None, super::super::panels::SidePlace::Inside, false, window, cx)));
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.keyed_side().is_some()), "the side thread has the keys, on its newest reply");
        let panels = root.read_with(cx, |r, _| r.panels.count());
        monitor(&root, cx);
        // the click in the box: its own mouse-down focuses it; the panel had the keys already, so the panel's does nothing
        cx.update(|window, cx| window.focus(&root.read(cx).reply.focus_handle(cx)));
        draw(cx);
        let asked = typed(&root, cx, "p");
        assert_eq!(asked, None, "p: no profile asked for");
        let text = root.read_with(cx, |r, cx| r.reply.read(cx).text(cx));
        assert_eq!(text, "p", "p: in the box");
        typed(&root, cx, "r 1 f shift-p y j k h l u o t w z . i space");
        let text = root.read_with(cx, |r, cx| r.reply.read(cx).text(cx));
        assert_eq!(text, "pr1fPyjkhluotwz.i ", "each key in the box, in order");
        assert!(cx.update(|window, cx| root.read(cx).reply.focus_handle(cx).is_focused(window)), "the box keeps the keys");
        assert_eq!(root.read_with(cx, |r, _| (r.panels.count(), r.post_keys.reacting.clone())), (panels, None), "no panel opened, no reaction waiting");
        assert_eq!(clip(cx), None, "the clipboard untouched");
    }

    /// VEL-148: any text field with the focus types what's typed, not only the window's reply box: here another thread
    /// panel's box, while the window's thread has a post picked.
    #[gpui::test]
    fn p_typed_in_another_thread_panels_box_is_typed(cx: &mut gpui::TestAppContext) {
        let (root, cx, _, _, _) = window(cx);
        cx.update(|window, cx| window.focus(&root.read(cx).focus));
        cx.update(|window, cx| root.update(cx, |r, cx| r.run("panels.split_right", window, cx)));
        draw(cx);
        assert!(key(&root, cx, "1"), "the new panel's picker: Thread");
        root.update(cx, |r, _| r.open_item(1));
        draw(cx);
        assert!(run(&root, cx, "thread.select_post"), "a post picked in the window's thread");
        let other = root.read_with(cx, |r, _| {
            let key = r.panels.tiles.leaves()[0].content.key().expect("the left panel");
            let Some(super::super::panels::Panel::Thread(Some(slot))) = r.panels.held.get(&key) else { panic!("the left panel has its own views") };
            slot.reply.clone()
        });
        let panels = root.read_with(cx, |r, _| r.panels.count());
        monitor(&root, cx);
        cx.update(|window, cx| window.focus(&other.focus_handle(cx)));
        draw(cx);
        let asked = typed(&root, cx, "p");
        assert_eq!(asked, None, "p: no profile asked for");
        assert_eq!(other.read_with(cx, |b, cx| b.text(cx)), "p", "p: in that box");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), panels, "no panel opened");
    }
}
