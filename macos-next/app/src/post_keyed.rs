//! VEL-177: the selected post's keys in one place, for the thread's posts and a side thread's alike (James, thread 1018
//! [75327]: "thread keyboard shortcuts don't work in subthreads"). A side thread had its own copy of them (sides.rs's
//! `run_side`), which missed E, dd, q, C, ⇧F, /, ?, A and N, V and C. Now the window's keys and a side thread's both
//! come here: keys.toml's post.* (`run_post`) and the keys a post takes before keys.toml's (`post_first_key`), each on
//! the posts with the keys, a side thread's while it has them, else the open thread's.
//!
//! Only Esc differs: in a side thread's posts it goes back to its post in the thread, one level up, as Mail and Finder
//! do (loupe, [75361]); `i` types in its box. In the thread, Esc types.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{App, Context, Entity, Window};
use next_board::Post;
use next_posts::ThreadView;

use super::{Area, Root};

/// A side thread with the keys: its panel's key, its thread, its post and its posts.
struct SideKeys {
    key: String,
    thread: String,
    root: String,
    posts: Entity<ThreadView>,
}

/// Where j k gg G go from `selected` among `len` posts; none picked: the newest. None: no posts.
pub fn step(id: &str, len: usize, selected: Option<usize>) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match (id, selected) {
        ("post.first", _) => 0,
        ("post.last", _) => last,
        ("post.next", Some(i)) => (i + 1).min(last),
        ("post.previous", Some(i)) => i.saturating_sub(1),
        _ => last,
    })
}

impl Root {
    fn side_keys_now(&self) -> Option<SideKeys> {
        let (key, s) = self.keyed_side()?;
        Some(SideKeys { key, thread: s.thread.clone(), root: s.root.clone(), posts: s.posts.clone() })
    }

    /// The posts with the keys: a side thread's while it has them, else the open thread's (once drawn).
    pub(super) fn keyed_view(&self) -> Option<Entity<ThreadView>> {
        match self.keyed_side() {
            Some((_, s)) => Some(s.posts.clone()),
            None => self.posts_view.clone(),
        }
    }

    /// The selected post there, with its thread.
    pub(super) fn keyed_post(&self, cx: &App) -> Option<(String, Post)> {
        if let Some((_, s)) = self.keyed_side() {
            let v = s.posts.read(cx);
            return v.selected().and_then(|i| v.posts().get(i).cloned()).map(|p| (s.thread.clone(), p));
        }
        let thread = self.current_thread()?;
        let p = self.board.borrow().posts(&thread).get(self.post_ix?).cloned()?;
        Some((thread, p))
    }

    /// No post picked: the newest is picked first, as every post key does (PostKeys.picksFirst).
    fn pick_newest(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.side_keys_now() {
            Some(s) => s.posts.update(cx, |v, cx| {
                let last = v.posts().len().checked_sub(1);
                v.select(last, cx);
                last.is_some()
            }),
            None => self.run("thread.select_post", window, cx),
        }
    }

    /// The keys a selected post takes before keys.toml's: a decision's 1–9 ↩ Esc (VEL-158) and a permission card's A
    /// and N first, so ↩ on a ringed option sends it and Esc lets go of it as the decision's own keys say (VEL-178: the
    /// pick is the ring); then ↩ and Esc on any other item h/l ringed (a button presses as a click does), a secret
    /// chip's V and C; ↩ on an agent's form (VEL-181); then, in a side thread's posts, Esc back to its post in the thread. False: none of them.
    pub(super) fn post_first_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let plain = ks.modifiers.number_of_modifiers() == 0;
        if self.card_key(ks, cx) {
            return true;
        }
        if plain
            && matches!(ks.key.as_str(), "enter" | "escape")
            && let Some(v) = self.keyed_view()
            && v.read(cx).ringed().is_some()
        {
            self.status = if ks.key == "enter" {
                v.update(cx, |v, cx| v.ring_open(cx));
                String::new()
            } else {
                v.update(cx, |v, cx| v.ring_off(cx));
                "Back to the post".into()
            };
            return true;
        }
        if self.secret_key(ks, cx) {
            return true;
        }
        // VEL-181: an agent's form on it: ↩ is its card's Continue
        if plain
            && ks.key == "enter"
            && let Some(v) = self.keyed_view()
            && v.update(cx, |v, cx| v.open_form(cx))
        {
            return true;
        }
        plain && ks.key == "escape" && self.keyed_side().is_some() && self.go_side_root(window, cx)
    }

    /// One of keys.toml's post.* on the posts with the keys. None: not a post key.
    pub(super) fn run_post(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let side = self.side_keys_now();
        let done = match id {
            "post.next" | "post.previous" | "post.first" | "post.last" => match &side {
                Some(s) => s.posts.update(cx, |v, cx| {
                    v.ring_off(cx);
                    let ix = step(id, v.posts().len(), v.selected());
                    if ix.is_some() {
                        v.select(ix, cx);
                    }
                    ix.is_some()
                }),
                None => {
                    let Some(ix) = step(id, self.posts.len(), self.post_ix) else { return Some(false) };
                    self.post_ix = Some(ix);
                    self.post_list.scroll_to_reveal_item(ix);
                    self.select_in_view(ix, cx);
                    true
                }
            },
            // i (and Esc, in the thread): typing; ↩: the post's side thread. A side thread has none of its own, so ↩ types
            // in its box, as i does
            "post.to_reply" | "post.open_side" => match &side {
                Some(s) => {
                    s.posts.update(cx, |v, cx| v.ring_off(cx));
                    self.side_keys(&s.key, true, window, cx);
                    true
                }
                None if id == "post.open_side" => self.open_selected_side(window, cx),
                None => self.run("thread.reply", window, cx),
            },
            "post.to_list" => {
                if let Some(s) = &side {
                    self.main_keys(&s.key, window);
                }
                self.area = Area::List;
                true
            }
            "post.search" => {
                self.search_focus(window, cx);
                true
            }
            "post.shortcuts" => self.open_keymap(window),
            // h and l: the selected post's items ringed one at a time, what's ringed said in the status line (the Mac's
            // VoiceOver announcement)
            "post.item_next" | "post.item_previous" => {
                let Some(v) = self.keyed_view() else { return Some(false) };
                if self.keyed_post(cx).is_none() {
                    return Some(self.pick_newest(window, cx));
                }
                let by = if id == "post.item_next" { 1 } else { -1 };
                self.status = match v.update(cx, |v, cx| v.ring_step(by, cx)) {
                    Ok(said) => said,
                    Err(why) => why.into(),
                };
                true
            }
            // dd-files (VEL-120): `.`, a ringed file's menu, else the selected post's (file_menu.rs)
            "post.menu" => {
                let Some(v) = self.keyed_view() else { return Some(false) };
                if self.keyed_post(cx).is_none() {
                    return Some(self.pick_newest(window, cx));
                }
                v.update(cx, |v, cx| v.menu_key(cx))
            }
            // ⇧P ⌥⇧P pin the selected post (in a side thread, ⌥⇧P its post with the side thread), F follows its side
            // thread (writes.rs)
            "post.pin" | "post.pin_side" | "post.follow" => {
                if let Some(s) = &side
                    && id == "post.follow"
                {
                    return Some(self.toggle_follow(&s.root, cx));
                }
                let Some((thread, p)) = self.keyed_post(cx) else { return Some(false) };
                match &side {
                    Some(s) => {
                        let reply = p.id != s.root;
                        self.pin_key(id, &p.id, !reply, reply, cx)
                    }
                    None => {
                        let n = self.board.borrow().activity(&thread).iter().find(|a| a.post.as_option().is_some_and(|x| x.id == p.id)).and_then(|a| a.thread.as_option().map(|s| s.replies)).unwrap_or(0);
                        if id == "post.follow" { self.toggle_follow(&p.id, cx) } else { self.pin_key(id, &p.id, n > 0, false, cx) }
                    }
                }
            }
            _ => {
                // the rest act on the selected post; none picked, the newest is picked first
                let known = matches!(id, "post.quote" | "post.edit" | "post.delete" | "post.show_in_call" | "post.show_in_finder")
                    || super::post_keys::KEYS.contains(&id);
                if !known {
                    return None;
                }
                let Some((thread, p)) = self.keyed_post(cx) else { return Some(self.pick_newest(window, cx)) };
                let post = p.id.clone();
                match id {
                    // ⇧↩ and q: answered in the thread itself, its quote over the thread's reply box, which has the keys
                    "post.quote" => {
                        if let Some(s) = &side {
                            s.posts.update(cx, |v, cx| v.ring_off(cx));
                            if self.panels.inside.contains_key(&s.key) {
                                self.main_keys(&s.key, window);
                            }
                        }
                        self.quote_in_thread(&thread, &post, cx);
                    }
                    // E: your post's words in the box it's shown with; dd: "Delete this post?" (post_writes.rs)
                    "post.edit" => self.edit_where_shown(&thread, &post, window, cx),
                    "post.delete" => self.ask_delete(&thread, &post, window, cx),
                    // C (calls.rs)
                    "post.show_in_call" => self.show_post_in_call(&thread, &post),
                    // ⇧F (LocalFiles.swift's show(post:))
                    "post.show_in_finder" => self.show_post_in_finder(&p),
                    // y ⇧Y r t ⇧T o w p u z (post_keys.rs)
                    k => return Some(self.post_key(k, &thread, &p, side.as_ref().map(|s| s.root.as_str()), window, cx)),
                }
                true
            }
        };
        cx.notify();
        Some(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::post_writes::tests::{Fixture, draw, status, window};
    use gpui::{Focusable as _, VisualTestContext};
    use next_board::Board as _;

    #[test]
    fn j_k_gg_g_step_through_the_posts() {
        assert_eq!(step("post.next", 0, None), None, "no posts: nowhere to go");
        assert_eq!(step("post.next", 3, None), Some(2), "none picked: the newest");
        assert_eq!(step("post.next", 3, Some(2)), Some(2), "the newest stays");
        assert_eq!(step("post.previous", 3, Some(0)), Some(0));
        assert_eq!(step("post.previous", 3, Some(2)), Some(1));
        assert_eq!(step("post.first", 3, Some(2)), Some(0));
        assert_eq!(step("post.last", 3, Some(0)), Some(2));
    }

    /// The window on the fixture's thread, with its decision's side thread open inside the panel and the keys in its
    /// posts, on its newest reply: two replies of yours (`words`), and then `more` adds its own. Its posts' ids: the
    /// decision first, then the replies.
    fn side<'a>(cx: &'a mut gpui::TestAppContext, more: impl FnOnce(&Fixture, &str, &str)) -> (gpui::Entity<Root>, &'a mut VisualTestContext, Fixture, String, Vec<String>) {
        let (root, cx, fixture, thread, decision) = window(cx);
        fixture.borrow_mut().add_side(&thread, &decision, 2, "james", |i| format!("reply {i}"));
        more(&fixture, &thread, &decision);
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        let (t, d) = (thread.clone(), decision.clone());
        cx.update(|window, cx| root.update(cx, |r, cx| r.open_side(&t, &d, None, crate::root::panels::SidePlace::Inside, false, window, cx)));
        draw(cx);
        let ids = root.read_with(cx, |r, cx| r.keyed_side().map(|(_, s)| s.posts.read(cx).posts().iter().map(|p| p.id.clone()).collect::<Vec<_>>()));
        let ids = ids.expect("the side thread has the keys");
        assert_eq!(ids[0], decision, "its post first");
        assert_eq!(picked(&root, cx).as_ref(), ids.last(), "on its newest");
        (root, cx, fixture, thread, ids)
    }

    /// A key as the Mac sends it to the window's monitor (`Root::on_key`), then a frame.
    fn key(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, k: &str) -> bool {
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&gpui::Keystroke::parse(k).unwrap(), window, cx)));
        draw(cx);
        done
    }

    /// The post selected in the side thread with the keys.
    fn picked(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.read_with(cx, |r, cx| {
            let (_, s) = r.keyed_side()?;
            let v = s.posts.read(cx);
            v.selected().map(|i| v.posts()[i].id.clone())
        })
    }

    /// The side thread's reply box.
    fn side_reply(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> gpui::Entity<next_reply::ReplyBox> {
        root.read_with(cx, |r, _| r.panels.inside.values().next().map(|s| s.reply.clone())).expect("the side thread")
    }

    /// Moving (j k gg G): through the side thread's posts, the thread's own selection left as it was.
    #[gpui::test]
    fn moving_keys_move_through_a_side_threads_posts(cx: &mut gpui::TestAppContext) {
        let (root, cx, _, _, ids) = side(cx, |_, _, _| {});
        let thread_pick = root.read_with(cx, |r, _| r.post_ix);
        assert!(key(&root, cx, "k"));
        assert_eq!(picked(&root, cx).as_ref(), Some(&ids[1]), "k: up one");
        assert!(key(&root, cx, "g") && key(&root, cx, "g"));
        assert_eq!(picked(&root, cx).as_ref(), Some(&ids[0]), "gg: its post");
        assert!(key(&root, cx, "j"));
        assert_eq!(picked(&root, cx).as_ref(), Some(&ids[1]), "j: down one");
        assert!(key(&root, cx, "shift-g"));
        assert_eq!(picked(&root, cx).as_ref(), Some(&ids[2]), "G: the newest");
        assert_eq!(root.read_with(cx, |r, _| r.post_ix), thread_pick, "the thread's own pick untouched");
    }

    /// Writing (e, dd, q, i): E edits your reply in the side thread's box; dd asks, then deletes it; q quotes it in the
    /// thread's own box, which takes the keys; i types in the side thread's box. Before VEL-177 E, dd and q did nothing.
    #[gpui::test]
    fn writing_keys_edit_delete_and_quote_a_side_threads_post(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, ids) = side(cx, |_, _, _| {});
        let reply = ids[2].clone();
        assert!(key(&root, cx, "e"));
        let sr = side_reply(&root, cx);
        assert_eq!(sr.read_with(cx, |r, _| r.editing().map(|e| e.post.clone())), Some(reply.clone()), "e: your reply in the side thread's box");
        assert!(cx.update(|window, cx| sr.focus_handle(cx).contains_focused(window, cx)), "the keys in that box");
        // back to its posts, as a click on them does
        cx.update(|window, cx| root.update(cx, |r, cx| {
            let key = r.keyed_side().map(|(k, _)| k).unwrap();
            r.side_keys(&key, false, window, cx);
        }));
        draw(cx);
        sr.update(cx, |r, cx| r.cancel_edit(cx));
        assert!(key(&root, cx, "d") && key(&root, cx, "d"));
        assert!(cx.has_pending_prompt(), "dd: asked first");
        cx.simulate_prompt_answer("Delete");
        draw(cx);
        assert!(!fixture.borrow().side_posts(&thread, &ids[0]).iter().any(|p| p.id == reply), "deleted");
        // the app looks at the board twice a second (main.rs), and the side thread shows what it holds then
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        assert!(key(&root, cx, "shift-g"), "G: the newest reply left");
        assert_eq!(picked(&root, cx).as_ref(), Some(&ids[1]));
        assert!(key(&root, cx, "q"));
        let target = root.read_with(cx, |r, cx| r.reply.read(cx).target().clone());
        assert_eq!(target, next_reply::Target::answering(&thread, &ids[1]), "q: the thread's box answers the newest reply left");
        assert!(root.read_with(cx, |r, _| r.keyed_side().is_none()), "the keys left the side thread");
    }

    /// i types in the side thread's box; Esc (nothing ringed, nothing picked) goes back to its post in the thread, which
    /// takes the keys (loupe [75361]); Esc with an item ringed lets go of it and stays.
    #[gpui::test]
    fn i_types_and_esc_goes_back_to_the_side_threads_post(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, ids) = side(cx, |_, _, _| {});
        assert!(key(&root, cx, "i"));
        let sr = side_reply(&root, cx);
        assert!(cx.update(|window, cx| sr.focus_handle(cx).contains_focused(window, cx)), "i: typing in the side thread");
        cx.update(|window, cx| root.update(cx, |r, cx| {
            let key = r.keyed_side().map(|(k, _)| k).unwrap();
            r.side_keys(&key, false, window, cx);
        }));
        draw(cx);
        assert!(key(&root, cx, "escape"));
        assert!(root.read_with(cx, |r, _| r.keyed_side().is_none()), "Esc: out of the side thread");
        let at = fixture.borrow().posts(&thread).iter().position(|p| p.id == ids[0]);
        assert_eq!(root.read_with(cx, |r, _| r.post_ix), at, "on its post in the thread");
        assert!(cx.update(|window, cx| root.read(cx).focus.is_focused(window)), "the thread's posts have the keys");
    }

    /// Finding and opening (/, ?, ⇧F, C, y): each acts in a side thread as in the thread. Before VEL-177 /, ?, ⇧F and C
    /// did nothing there.
    #[gpui::test]
    fn finding_keys_act_in_a_side_thread(cx: &mut gpui::TestAppContext) {
        let (root, cx, _, _, _) = side(cx, |_, _, _| {});
        assert!(key(&root, cx, "shift-f"));
        assert_eq!(status(&root, cx), "That post has no file", "⇧F: the selected reply's file");
        root.update(cx, |r, _| r.status.clear());
        assert!(key(&root, cx, "c"));
        assert_eq!(status(&root, cx), next_board::calls::NOT_IN_CALL, "C: Show in Call, which says you're in none");
        assert!(key(&root, cx, "y"));
        assert_eq!(cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text())).as_deref(), Some("reply 1"), "y: its words");
        assert!(key(&root, cx, "shift-/"));
        assert!(root.read_with(cx, |r, _| r.keymap), "?: Keyboard Shortcuts");
        let lines = root.read_with(cx, |r, _| crate::root::keymap::groups(&r.keys));
        assert!(lines.iter().flat_map(|g| &g.1).any(|l| l.id == "post.side_escape" && l.keys == ["⎋"]), "the sheet says what Esc does in a side thread");
        assert!(key(&root, cx, "escape"), "Esc: the sheet closes");
        assert!(root.read_with(cx, |r, _| !r.keymap && r.keyed_side().is_some()), "the side thread keeps the keys");
        assert!(key(&root, cx, "/"));
        assert!(cx.update(|window, cx| root.read(cx).search.field.focus_handle(cx).is_focused(window)), "/: the search field");
    }

    /// Cards (A and N, V and C): a permission prompt in a side thread is approved by A; a reply with secrets shows them
    /// by V. Before VEL-177 neither reached the side thread.
    #[gpui::test]
    fn card_keys_act_on_a_side_threads_post(cx: &mut gpui::TestAppContext) {
        let mut ids = (String::new(), String::new());
        let (root, cx, fixture, thread, posts) = side(cx, |f, t, d| {
            let mut b = f.borrow_mut();
            b.add_side(t, d, 1, "james", |_| "Grafana: pointman://secret/GRAFANA_API_KEY".into());
            // by its words: it's made at the same minute as the first reply, so it needn't be the last
            ids.0 = b.side_posts(t, d).iter().find(|p| next_board::post_text(p).contains("secret/")).unwrap().id.clone();
            ids.1 = b.add_side_permission(t, d, "loupe", "Bash(cargo build:*)");
        });
        let (secret, permission) = ids;
        assert_eq!(picked(&root, cx), Some(permission.clone()), "on the prompt, the newest");
        let at = |id: &str| posts.iter().position(|p| p == id).expect("in the side thread");
        let ups = at(&permission) - at(&secret);
        let open = |f: &Fixture| f.borrow().side_posts(&thread, &posts[0]).iter().find(|p| p.id == permission).and_then(|p| next_board::posts::open_permission(p).map(|_| ())).is_some();
        assert!(open(&fixture));
        assert!(key(&root, cx, "a"));
        assert!(!open(&fixture), "A: approved");
        for _ in 0..ups {
            assert!(key(&root, cx, "k"));
        }
        assert_eq!(picked(&root, cx), Some(secret.clone()), "k: up to the reply with the secret");
        assert!(key(&root, cx, "v"));
        assert!(matches!(fixture.borrow().secret_chip(&secret, "GRAFANA_API_KEY").phase, next_board::secrets::Phase::Shown { .. }), "V: shown");
    }

    // ---- VEL-178: a card's buttons in the h/l ring (James [75334]), in the thread and a side thread

    /// The thread's post `post` selected, its view too, as j/k leave it.
    fn select_here(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, fixture: &Fixture, thread: &str, post: &str) {
        let ix = fixture.borrow().posts(thread).iter().position(|p| p.id == post).expect("in the thread");
        // on screen first, as a link to it puts it: `select`'s scroll counts the rows not drawn yet as no height, so
        // from where the thread opened it can stop short of a post far down, and the card isn't drawn
        let view = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the posts");
        view.update(cx, |v, cx| v.land(ix, cx));
        draw(cx);
        // and the posts have the keys, as a click on them gives: without them each frame lets the ring go
        // (`set_keys_here_in_draw`)
        cx.update(|window, cx| root.update(cx, |r, cx| {
            window.focus(&r.focus);
            r.post_ix = Some(ix);
            r.select_in_view(ix, cx);
        }));
        draw(cx);
    }

    /// The ring painted round `sel`'s element as `ring::mark` draws it (its line and the gap inside it, 4px out, from a
    /// button with a border and from Other…, which has none), on the frame the key drew or the one after (a new post's rows
    /// are painted a frame after they're measured). With the posts a cached view (as in the app), gpui records a
    /// selector's bounds only on a frame that paints it, and the ring has never been there before: found, the cached
    /// posts were painted again with the ring moved, as James sees it. Err: where the ring and the element were.
    fn ring_painted_on(cx: &mut VisualTestContext, sel: &str) -> Result<(), String> {
        let sel: &'static str = Box::leak(sel.to_string().into_boxed_str());
        let around = |cx: &mut VisualTestContext| {
            let (r, b) = (cx.debug_bounds("post-ring"), cx.debug_bounds(sel));
            let ok = match (r, b) {
                (Some(r), Some(b)) => {
                    // its line and the gap inside it, so it's seen round a button of its own blue
                    let want = next_posts::ring::GAP + next_posts::ring::LINE;
                    let out = |x: gpui::Pixels| (f32::from(x) - want).abs() <= 0.5;
                    out(b.origin.x - r.origin.x)
                        && out(b.origin.y - r.origin.y)
                        && out(r.origin.x + r.size.width - b.origin.x - b.size.width)
                        && out(r.origin.y + r.size.height - b.origin.y - b.size.height)
                }
                _ => false,
            };
            if ok { Ok(()) } else { Err(format!("ring {r:?}, {sel} {b:?}")) }
        };
        let first = around(cx);
        if first.is_ok() {
            return first;
        }
        cx.update(|window, cx| window.draw(cx).clear());
        around(cx).map_err(|e| format!("{} / then {e}", first.unwrap_err()))
    }

    fn open_permission(fixture: &Fixture, thread: &str, side: Option<&str>, post: &str) -> bool {
        let b = fixture.borrow();
        let posts = match side {
            Some(r) => b.side_posts(thread, r),
            None => b.posts(thread),
        };
        posts.iter().find(|p| p.id == post).is_some_and(|p| next_board::posts::open_permission(p).is_some())
    }

    fn answered(fixture: &Fixture, thread: &str, side: Option<&str>, post: &str) -> Option<i32> {
        let b = fixture.borrow();
        let posts = match side {
            Some(r) => b.side_posts(thread, r),
            None => b.posts(thread),
        };
        let p = posts.into_iter().find(|p| p.id == post)?;
        next_board::posts::ask_of(&p)?.answer.as_option().and_then(|a| a.choice)
    }

    /// In the thread: h rings a permission card's Not now (its last item), h again its Approve, and ↩ presses it as a
    /// click does: approved.
    #[gpui::test]
    fn h_rings_a_permission_cards_buttons_and_return_presses_one(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let perm = fixture.borrow().posts(&thread).iter().find(|p| next_board::posts::open_permission(p).is_some()).map(|p| p.id.clone()).expect("an open permission");
        select_here(&root, cx, &fixture, &thread, &perm);
        assert!(key(&root, cx, "h"));
        assert!(status(&root, cx).starts_with("Not now, "), "h: Not now, its last: {}", status(&root, cx));
        assert!(key(&root, cx, "h"));
        assert!(status(&root, cx).starts_with("Approve, "), "h again: Approve: {}", status(&root, cx));
        assert!(open_permission(&fixture, &thread, None, &perm), "nothing pressed yet");
        assert!(key(&root, cx, "enter"));
        assert!(!open_permission(&fixture, &thread, None, &perm), "↩: approved, as its click does");
    }

    /// In the thread: h rings a decision's Other…, then its option 2, drawn picked (VEL-158's pick is the ring), and ↩
    /// sends it.
    #[gpui::test]
    fn h_rings_a_decisions_options_and_return_sends_one(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let ask = fixture.borrow_mut().add_ask(&thread, "loupe", "Ship it?", &["Yes", "No"]);
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        select_here(&root, cx, &fixture, &thread, &ask);
        assert!(key(&root, cx, "h"));
        assert!(status(&root, cx).starts_with("Other…"), "h: Other…, its last: {}", status(&root, cx));
        if let Err(e) = ring_painted_on(cx, &format!("decision-other {ask}-b1")) {
            panic!("h: the ring painted round Other…, the posts' cache on: {e}");
        }
        assert!(key(&root, cx, "h"));
        assert!(status(&root, cx).starts_with("Option 2: No, "), "{}", status(&root, cx));
        if let Err(e) = ring_painted_on(cx, &format!("ask-button {ask}-b1-o1")) {
            panic!("h again: the ring painted round option 2, moved from Other…: {e}");
        }
        let view = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the posts");
        assert_eq!(view.read_with(cx, |v, _| v.picked()), Some((ask.clone(), 2)), "the ringed option is the pick");
        // read from two frames that agree, as decision_jumps' click_option does: the posts are a cached view, and gpui
        // records a selector's bounds only on a frame that paints it, so one frame's read can be a frame that reused them
        let sel: &'static str = Box::leak(format!("ask-button {ask}-b1-o1").into_boxed_str());
        let mut seen = Vec::new();
        for _ in 0..2 {
            cx.update(|window, cx| window.draw(cx).clear());
            seen.push(cx.debug_bounds(sel));
        }
        assert_eq!(seen[0], seen[1], "option 2 drawn in the same place on two frames");
        let drawn = seen[1];
        let viewport = view.read_with(cx, |v, _| v.list_viewport());
        assert!(drawn.is_some_and(|b| viewport.intersects(&b)), "option 2 drawn in the posts: {drawn:?}, posts at {viewport:?}");
        assert!(key(&root, cx, "enter"));
        assert_eq!(answered(&fixture, &thread, None, &ask), Some(2), "↩: sent, as its click does");
    }

    /// In a side thread: the same, on a permission card (Not now pressed) and on a decision (2 then ↩, VEL-158's keys,
    /// moving the same ring as h/l).
    #[gpui::test]
    fn a_side_threads_card_buttons_ring_and_press(cx: &mut gpui::TestAppContext) {
        let mut perm = String::new();
        let (root, cx, fixture, thread, ids) = side(cx, |f, t, d| {
            perm = f.borrow_mut().add_side_permission(t, d, "loupe", "Bash(cargo build:*)");
        });
        let root_post = ids[0].clone();
        assert!(key(&root, cx, "h"));
        assert!(status(&root, cx).starts_with("Not now, "), "{}", status(&root, cx));
        assert!(key(&root, cx, "enter"));
        assert!(!open_permission(&fixture, &thread, Some(&root_post), &perm), "↩: Not now pressed");
        let ask = fixture.borrow_mut().add_side_ask(&thread, &root_post, "loupe", "And the docs?", &["Now", "Later"]);
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        // made on the 16th, so before the prompt (the 24th): G, then k up to it
        let at = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext, id: &str| {
            root.read_with(cx, |r, cx| r.keyed_side().and_then(|(_, s)| s.posts.read(cx).posts().iter().position(|p| p.id == id)))
        };
        assert!(key(&root, cx, "shift-g"));
        let ups = at(&root, cx, &perm).unwrap() - at(&root, cx, &ask).expect("the ask in the side thread");
        for _ in 0..ups {
            assert!(key(&root, cx, "k"));
        }
        assert_eq!(picked(&root, cx), Some(ask.clone()));
        assert!(key(&root, cx, "l"), "l: its first item rung");
        assert!(key(&root, cx, "2"), "2: the ring on option 2");
        let view = root.read_with(cx, |r, _| r.keyed_side().map(|(_, s)| s.posts.clone())).expect("the side thread");
        assert_eq!(view.read_with(cx, |v, _| v.picked()), Some((ask.clone(), 2)));
        assert_eq!(view.read_with(cx, |v, _| v.ringed().map(|i| i.id)), Some(next_posts::ring::option_id(2)), "one ring: the number moved it");
        assert!(key(&root, cx, "enter"));
        assert_eq!(answered(&fixture, &thread, Some(&root_post), &ask), Some(2));
    }
}
