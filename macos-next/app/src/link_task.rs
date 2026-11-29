//! Link to Task… (VEL-101; ⇧T on the selected post, or its menu's Link to Task…), as LinkTask.swift's LinkTaskPicker:
//! a picker over the window, "Link to task", opening on core's suggestions for the post (each with why); typing
//! narrows them and adds what the board's task search finds (its state beside it), each task once. A task the post has
//! already shows greyed, "Already linked". ↑↓ (⌃N ⌃P) move, ↩ links the one it's on ("Linked to VEL-12"), Esc backs out.
//! Waiting: "Finding tasks…"; none: "No suggestions: type to find a task", or "No task matches".
//!
//! Its state is in the post keys' (post_keys.rs); its nodes and presses go with the post menu's (post_menu.rs).
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px};
use next_board::post_tasks::{self, Suggestion};
use next_board::search::SearchTask;
use next_reply::looks;
use next_theme::palette;
use next_theme::tokens::{Radius, Space, TypeStyle, alpha, pt};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use super::Root;

/// the picker's node ids: the dialog, its field, then its rows (up to 30)
pub const A_LINK: u64 = 9_700;
pub const A_LINK_FIELD: u64 = 9_701;
pub const A_LINK_ROW0: u64 = 9_710;
const ROWS: usize = 30;

/// The picker while it's up: whose task, what's typed, the row it's on, and the tasks the post had when it opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkTask {
    pub thread: String,
    pub post: String,
    pub query: String,
    pub at: usize,
    pub linked: Vec<String>,
}

/// One row: its task (id and ref), "VEL-12 · Title", what's beside it (core's why, or a found one's state), and
/// whether the post has it already.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub task: String,
    pub task_ref: String,
    pub title: String,
    pub detail: Option<String>,
    pub linked: bool,
}

impl Row {
    /// "MB-12 · Title" (the title alone without a ref)
    pub fn words(&self) -> String {
        if self.task_ref.is_empty() { self.title.clone() } else { format!("{} · {}", self.task_ref, self.title) }
    }
}

/// LinkTaskPicker.rows: with nothing typed, the suggestions; typed, those its words match, then what the search found,
/// each task once.
pub fn rows(suggestions: &[Suggestion], found: &[SearchTask], query: &str, linked: &[String]) -> Vec<Row> {
    let has = |id: &str| linked.iter().any(|l| l == id);
    let top = suggestions.iter().map(|s| Row {
        task: s.task.clone(),
        task_ref: s.task_ref.clone(),
        title: s.title.clone(),
        detail: (!has(&s.task)).then(|| s.why.clone()).filter(|w| !w.is_empty()),
        linked: has(&s.task),
    });
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return top.collect();
    }
    let mut out: Vec<Row> = top.filter(|r| words.iter().all(|w| r.words().to_lowercase().contains(w.as_str()))).collect();
    for t in found {
        if !out.iter().any(|r| r.task == t.id) {
            out.push(Row {
                task: t.id.clone(),
                task_ref: t.task_ref.clone(),
                title: t.title.clone(),
                detail: (!has(&t.id)).then(|| t.state.clone()).filter(|s| !s.is_empty()),
                linked: has(&t.id),
            });
        }
    }
    out
}

impl Root {
    /// Link to Task… on a post: its picker over the window, core's suggestions asked for. In an archived thread, says so.
    pub(super) fn ask_link_task(&mut self, thread: &str, post: &str, cx: &mut Context<Self>) {
        if self.thread_archived(thread, cx) {
            self.status = super::post_keys::ARCHIVED.into();
            cx.notify();
            return;
        }
        let Some(p) = self.find(thread, post) else { return };
        self.board.borrow().task_suggestions(post);
        let linked = p.tasks.iter().map(|t| t.id.clone()).collect();
        self.post_keys.link = Some(LinkTask { thread: thread.to_string(), post: post.to_string(), linked, ..Default::default() });
        self.status.clear();
        cx.notify();
    }

    /// The picker's rows now: core's suggestions (none while they come), and what the search found for what's typed.
    /// Also whether either is still coming.
    fn link_rows(&self, l: &LinkTask) -> (Vec<Row>, bool) {
        let b = self.board.borrow();
        let suggested = b.task_suggestions(&l.post);
        let q = l.query.trim();
        let found = if q.is_empty() { Some(vec![]) } else { b.search_results(q).map(|r| r.tasks) };
        let waiting = suggested.is_none() || found.is_none();
        (rows(&suggested.unwrap_or_default(), &found.unwrap_or_default(), &l.query, &l.linked), waiting)
    }

    /// A row picked: linked (core's answer brings its chip), or "Already linked" for one it has; the picker closes.
    fn link_pick(&mut self, row: &Row, cx: &mut Context<Self>) {
        if row.linked {
            self.status = "Already linked".into();
            cx.notify();
            return;
        }
        let Some(l) = self.post_keys.link.take() else { return };
        let name = if row.task_ref.is_empty() { row.task.clone() } else { row.task_ref.clone() };
        let done = self.board.borrow_mut().link_post(&l.post, &name);
        self.status = match done {
            Ok(()) => post_tasks::linked_said(&name),
            Err(why) => why,
        };
        self.posts_stale = true;
        cx.notify();
    }

    /// A key while the picker is up: all of them are its, but ⌘ keys go on to the window.
    pub(super) fn link_task_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(mut l) = self.post_keys.link.clone() else { return false };
        let plain = ks.modifiers.number_of_modifiers() == 0 || (ks.modifiers.shift && ks.modifiers.number_of_modifiers() == 1);
        let ctrl_only = ks.modifiers.control && ks.modifiers.number_of_modifiers() == 1;
        let (rows, _) = self.link_rows(&l);
        let n = rows.len().max(1);
        match ks.key.as_str() {
            "down" if plain => l.at = (l.at + 1) % n,
            "n" if ctrl_only => l.at = (l.at + 1) % n,
            "up" if plain => l.at = (l.at + n - 1) % n,
            "p" if ctrl_only => l.at = (l.at + n - 1) % n,
            "enter" if plain => {
                if let Some(r) = rows.get(l.at) {
                    self.link_pick(&r.clone(), cx);
                }
                return true;
            }
            "escape" if plain => {
                self.post_keys.link = None;
                cx.notify();
                return true;
            }
            "backspace" if plain => {
                l.query.pop();
                l.at = 0;
            }
            _ if plain => {
                let typed = ks.key_char.clone().unwrap_or_else(|| match ks.key.chars().count() {
                    1 if ks.modifiers.shift => ks.key.to_uppercase(),
                    1 => ks.key.clone(),
                    _ => String::new(),
                });
                if typed.is_empty() || typed.chars().any(char::is_control) {
                    return true;
                }
                l.query.push_str(&typed);
                l.at = 0;
            }
            _ if ks.modifiers.platform => return false,
            _ => return true,
        }
        // what's typed: the board's task search for it (as LinkTaskFinder's `type`)
        let q = l.query.trim().to_string();
        if !q.is_empty() {
            self.board.borrow_mut().search(&q);
        }
        self.post_keys.link = Some(l);
        cx.notify();
        true
    }

    /// The picker over the window, while it's up (KeyPicker's look, as Open a Reference… draws it).
    pub(super) fn link_task_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.post_keys.link.clone()?;
        let p = palette(cx).clone();
        let (rows, waiting) = self.link_rows(&l);
        let faint = Rgba { a: 0.05, ..p.text };
        let list = rows.iter().take(ROWS).enumerate().map(|(pos, r)| {
            let on = pos == l.at;
            let row = r.clone();
            div()
                .id(("link-task-row", pos))
                .debug_selector(move || format!("link-task-row-{pos}"))
                .relative()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .px(pt(Space::S))
                .min_h(pt(30.))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .border_1()
                .when(on, |d| d.bg(alpha(p.accent, 0.22)).border_color(alpha(p.accent, 0.6)))
                .when(!on, |d| d.bg(faint).border_color(gpui::transparent_black()))
                .when(r.linked, |d| d.opacity(0.5))
                .child(track(&self.rects, A_LINK_ROW0 + pos as u64))
                .child(div().w(pt(18.)).flex().flex_none().justify_center().child(next_reply::icons::symbol("checklist", TypeStyle::Body.size(), p.text)))
                .child(div().flex_1().min_w_0().truncate().child(r.words()))
                .when_some(if r.linked { Some("Already linked".to_string()) } else { r.detail.clone() }, |d, why| {
                    d.child(div().flex_none().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::MEDIUM).text_color(looks::tertiary(&p)).child(why))
                })
                .on_click(cx.listener(move |root, _, _, cx| root.link_pick(&row, cx)))
        });
        let said = if !rows.is_empty() {
            None
        } else if waiting {
            Some("Finding tasks…")
        } else if l.query.trim().is_empty() {
            Some("No suggestions: type to find a task")
        } else {
            Some("No task matches")
        };
        let field = div()
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::S))
            .h(pt(30.))
            .rounded(pt(Radius::CHIP))
            .bg(faint)
            .child(track(&self.rects, A_LINK_FIELD))
            .child(next_reply::icons::symbol("magnifyingglass", TypeStyle::Body.size(), looks::tertiary(&p)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .when(!l.query.is_empty(), |d| d.child(div().min_w_0().truncate().child(l.query.clone())))
                    .child(div().flex_none().w(px(2.)).h(pt(TypeStyle::Body.size() + 2.)).bg(p.highlight))
                    .when(l.query.is_empty(), |d| d.child(div().text_color(looks::prompt(&p)).child("Find a task"))),
            );
        let sheet = super::sheets::sheet_card(&p)
            .id("link-task-picker")
            .w(pt(560.))
            .p(pt(Space::XL))
            .items_center()
            .gap(pt(Space::M))
            .child(track(&self.rects, A_LINK))
            .child(div().text_size(TypeStyle::Headline.rems()).font_weight(FontWeight::SEMIBOLD).child("Link to task"))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(pt(Space::XS))
                    .child(field)
                    .children(list)
                    .when_some(said, |d, s| d.child(div().px(pt(Space::S)).text_color(p.dim).child(s))),
            );
        Some(super::sheets::over_window(&p, sheet).into_any_element())
    }

    /// The picker's nodes, while it's up: a dialog, its field (with the focus) and its rows. None: it isn't up.
    pub(super) fn link_task_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, kids: &mut Vec<NodeId>) -> Option<NodeId> {
        let l = self.post_keys.link.clone()?;
        let (rows, _) = self.link_rows(&l);
        let rects = self.rects.borrow();
        let mut inside = vec![];
        let mut field = Node::new(Role::SearchInput);
        field.set_label("Find a task");
        field.set_value(l.query.clone());
        if let Some(b) = rects.get(&A_LINK_FIELD) {
            field.set_bounds(next_ui::arect(*b));
        }
        nodes.push((NodeId(A_LINK_FIELD), field));
        inside.push(NodeId(A_LINK_FIELD));
        for (pos, r) in rows.iter().take(ROWS).enumerate() {
            let id = A_LINK_ROW0 + pos as u64;
            let mut row = Node::new(Role::ListItem);
            row.set_label(match (&r.detail, r.linked) {
                (_, true) => format!("{}, Already linked", r.words()),
                (Some(d), _) => format!("{}, {d}", r.words()),
                (None, _) => r.words(),
            });
            row.set_selected(pos == l.at);
            row.add_action(A11yAction::Click);
            if let Some(b) = rects.get(&id) {
                row.set_bounds(next_ui::arect(*b));
            }
            nodes.push((NodeId(id), row));
            inside.push(NodeId(id));
        }
        let mut dialog = Node::new(Role::Dialog);
        dialog.set_label("Link to task");
        if let Some(b) = rects.get(&A_LINK) {
            dialog.set_bounds(next_ui::arect(*b));
        }
        dialog.set_children(inside);
        nodes.push((NodeId(A_LINK), dialog));
        kids.push(NodeId(A_LINK));
        Some(NodeId(A_LINK_FIELD))
    }

    /// Whether `id` is one of the open picker's rows.
    pub(super) fn is_link_task_row(&self, id: u64) -> bool {
        self.post_keys.link.is_some() && (A_LINK_ROW0..A_LINK_ROW0 + ROWS as u64).contains(&id)
    }

    /// A row pressed from the accessibility tree: picked, as a click.
    pub(super) fn link_task_press(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(l) = self.post_keys.link.clone() else { return false };
        let (rows, _) = self.link_rows(&l);
        let Some(r) = rows.get(id.wrapping_sub(A_LINK_ROW0) as usize).cloned() else { return false };
        self.link_pick(&r, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::post_writes::tests::{Fixture, draw, run, select, status, window};
    use gpui::VisualTestContext;
    use next_board::Board as _;

    fn sug(id: &str, r: &str, title: &str, why: &str) -> Suggestion {
        Suggestion { task: id.into(), task_ref: r.into(), title: title.into(), why: why.into(), score: 0.5 }
    }

    /// LinkTaskPicker.rows: nothing typed, the suggestions with their why; typed, the ones it matches, then the search's
    /// (its state beside it), each once; one the post has is greyed, "Already linked", with no why.
    #[test]
    fn the_rows_are_the_suggestions_then_what_the_search_found_each_once() {
        let s = [sug("task_1", "VEL-1", "Keys", "linked in this channel"), sug("task_2", "VEL-2", "Relay", "matches 'relay'")];
        let found = [
            SearchTask { id: "task_2".into(), task_ref: "VEL-2".into(), title: "Relay".into(), state: "Todo".into() },
            SearchTask { id: "task_3".into(), task_ref: "VEL-3".into(), title: "Relay speed".into(), state: "In progress".into() },
        ];
        let all = rows(&s, &found, "", &["task_1".into()]);
        assert_eq!(all.iter().map(Row::words).collect::<Vec<_>>(), ["VEL-1 · Keys", "VEL-2 · Relay"]);
        assert_eq!((all[0].linked, all[0].detail.clone()), (true, None), "the post's own: greyed, no why");
        assert_eq!(all[1].detail.as_deref(), Some("matches 'relay'"));
        let typed = rows(&s, &found, "relay", &[]);
        assert_eq!(typed.iter().map(|r| (r.words(), r.detail.clone())).collect::<Vec<_>>(), [
            ("VEL-2 · Relay".to_string(), Some("matches 'relay'".to_string())),
            ("VEL-3 · Relay speed".to_string(), Some("In progress".to_string())),
        ]);
    }

    fn key(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, k: &str) -> bool {
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&gpui::Keystroke::parse(k).unwrap(), window, cx)));
        draw(cx);
        done
    }

    fn picker(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> Option<LinkTask> {
        root.read_with(cx, |r, _| r.post_keys.link.clone())
    }

    fn task_ids(fixture: &Fixture, thread: &str, post: &str) -> Vec<String> {
        fixture.borrow().posts(thread).iter().find(|p| p.id == post).map(|p| p.tasks.iter().map(|t| t.id.clone()).collect()).unwrap_or_default()
    }

    /// ⇧T on a post opens the picker on the board's suggestions; ↓ ↩ links the second ("Linked to …"), its task on the
    /// post. ⇧T again: it's no longer suggested (core leaves a post's tasks out), and found by its ref it's greyed,
    /// Already linked, ↩ on it linking nothing; Esc backs out.
    #[gpui::test]
    fn shift_t_links_the_picked_task_and_esc_backs_out(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        select(&root, cx, &fixture, &thread, &decision);
        assert!(run(&root, cx, "post.link_task"));
        assert_eq!(picker(&root, cx).map(|l| l.post), Some(decision.clone()));
        let s = fixture.borrow().task_suggestions(&decision).unwrap();
        assert!(s.len() >= 2, "{s:?}");
        let tree = root.read_with(cx, |r, cx| {
            use next_ui::a11y::Screen;
            r.fragment(cx)
        });
        assert_eq!(tree.focus, Some(NodeId(A_LINK_FIELD)), "the field has the focus");
        assert!(key(&root, cx, "down"));
        assert!(key(&root, cx, "enter"));
        assert!(picker(&root, cx).is_none(), "closed");
        assert_eq!(task_ids(&fixture, &thread, &decision), std::slice::from_ref(&s[1].task));
        assert_eq!(status(&root, cx), post_tasks::linked_said(&s[1].task_ref));
        // the decision again (a board change can move the window's pick), then ⇧T
        select(&root, cx, &fixture, &thread, &decision);
        assert!(run(&root, cx, "post.link_task"));
        assert_eq!(picker(&root, cx).map(|l| (l.post, l.linked)), Some((decision.clone(), vec![s[1].task.clone()])), "on the decision, its task known");
        let name = s[1].task_ref.clone();
        root.update(cx, |r, _| {
            if let Some(l) = r.post_keys.link.as_mut() {
                l.query = name.clone();
            }
            r.board.borrow_mut().search(&name);
        });
        draw(cx);
        let rows = root.read_with(cx, |r, _| r.link_rows(&r.post_keys.link.clone().unwrap()).0);
        let ix = rows.iter().position(|r| r.task == s[1].task).unwrap_or_else(|| panic!("found by its ref: {rows:?}"));
        assert!(rows[ix].linked, "greyed: Already linked");
        root.update(cx, |r, _| r.post_keys.link.as_mut().unwrap().at = ix);
        assert!(key(&root, cx, "enter"));
        assert_eq!(status(&root, cx), "Already linked");
        assert_eq!(task_ids(&fixture, &thread, &decision), std::slice::from_ref(&s[1].task), "nothing more");
        assert!(key(&root, cx, "escape"));
        assert!(picker(&root, cx).is_none(), "Esc: backed out");
    }

    /// Typing narrows the suggestions and searches the board's tasks; Backspace takes a letter off.
    #[gpui::test]
    fn typing_searches_the_boards_tasks(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        select(&root, cx, &fixture, &thread, &decision);
        assert!(run(&root, cx, "post.link_task"));
        for k in ["z", "z", "q"] {
            assert!(key(&root, cx, k));
        }
        assert_eq!(picker(&root, cx).map(|l| l.query), Some("zzq".into()));
        assert!(fixture.borrow().search_results("zzq").is_some(), "the board searched for it");
        let rows = root.read_with(cx, |r, _| r.link_rows(&r.post_keys.link.clone().unwrap()).0);
        assert!(rows.is_empty(), "no task has those letters: {rows:?}");
        assert!(key(&root, cx, "backspace"));
        assert_eq!(picker(&root, cx).map(|l| l.query), Some("zz".into()));
    }

    /// The menu: Link to Task… opens the picker; once linked, Unlink <ref> takes it off again.
    #[gpui::test]
    fn the_menu_links_and_unlinks(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        let at = gpui::point(px(200.), px(150.));
        let titles = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext| {
            root.read_with(cx, |r, _| r.post_menu.clone().map(|m| m.items.iter().map(|i| i.title.clone()).collect::<Vec<_>>()).unwrap_or_default())
        };
        crate::root::post_writes::tests::emit(&root, cx, next_posts::PostEvent::Menu { post: decision.clone(), at });
        assert!(titles(&root, cx).contains(&"Link to Task…".to_string()));
        let s = fixture.borrow().task_suggestions(&decision).unwrap();
        fixture.borrow_mut().link_post(&decision, &s[0].task).unwrap();
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        crate::root::post_writes::tests::emit(&root, cx, next_posts::PostEvent::Menu { post: decision.clone(), at });
        let unlink = format!("Unlink {}", s[0].task_ref);
        assert!(titles(&root, cx).contains(&unlink), "{:?}", titles(&root, cx));
        let menu = root.read_with(cx, |r, _| r.post_menu.clone()).unwrap();
        let run_ = menu.items.iter().find(|i| i.title == unlink).unwrap().run.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.post_menu_run(&menu, run_, window, cx)));
        draw(cx);
        assert!(task_ids(&fixture, &thread, &decision).is_empty(), "unlinked");
        assert_eq!(status(&root, cx), post_tasks::unlinked_said(&s[0].task_ref));
        crate::root::post_writes::tests::emit(&root, cx, next_posts::PostEvent::Menu { post: decision.clone(), at });
        let menu = root.read_with(cx, |r, _| r.post_menu.clone()).unwrap();
        let link = menu.items.iter().find(|i| i.title == "Link to Task…").unwrap().run.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.post_menu_run(&menu, link, window, cx)));
        draw(cx);
        assert_eq!(picker(&root, cx).map(|l| l.post), Some(decision));
    }
}
