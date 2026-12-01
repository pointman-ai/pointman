//! A task's card as the Mac app draws it (ProjectItem.swift's `card`, VEL-86): what it is comes first. Its kind, ref
//! and project over its title; its state as a pill whose menu moves it to another column, and ⋯ beside it; its words
//! (or "No description"); the fields that are set, in a rounded box; what "done" waits for; what it needs; its links
//! and PRs; then its Activity, the task's own thread (comments.rs).

use gpui::{AnyElement, ClipboardItem, Context, Div, FontWeight, Stateful, div, prelude::*};
use next_board::Task;
use next_theme::tokens::{self, Fill, Radius, Space, TypeStyle, Typed, pt};
use next_theme::{Palette, icon};
use next_ui::accesskit::Role;

use crate::gantt::Cat;
use crate::{ProjectsView, column_dot, model, task_title};

/// the card's nodes: its state pill, ⋯, and ⋯'s rows (its move rows are A_MOVE0's, as before)
pub(crate) const A_STATE: u64 = 122_200;
pub(crate) const A_CARD_MORE: u64 = 122_201;
pub(crate) const A_COPY_REF: u64 = 122_210;
pub(crate) const A_COPY_LINK: u64 = 122_211;
/// ⋯'s Close as Done, Close as Not Needed and Delete… (VEL-104; task_close.rs)
pub(crate) const A_CLOSE_DONE: u64 = 122_212;
pub(crate) const A_CLOSE_NOT_NEEDED: u64 = 122_213;
pub(crate) const A_DELETE: u64 = 122_214;
/// ⋯'s Close as Duplicate… and Move to Project… (task_pick.rs)
pub(crate) const A_CLOSE_DUPLICATE: u64 = 122_215;
pub(crate) const A_MOVE_PROJECT: u64 = 122_216;
/// its links' cards: A_LINK0 + its place
pub(crate) const A_LINK0: u64 = 122_300;
/// its Posts' rows (posts about it elsewhere): A_POST0 + their place
pub(crate) const A_POST0: u64 = 122_400;
/// the ↓ over the comment box while there's more of the card below (Swift's scroll-to-the-end button)
pub(crate) const A_MORE_BELOW: u64 = 122_202;
/// the box of its set fields
pub(crate) const A_FIELDS: u64 = 122_203;

/// Whether the card scrolls on below what's shown: its scroll's room left, more than a point.
pub(crate) fn more_below(scroll: &gpui::ScrollHandle) -> bool {
    f32::from(scroll.max_offset().height + scroll.offset().y) > 1.
}

/// Which of the card's menus is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardMenu {
    /// the state pill's: the other columns
    State,
    /// ⋯: Copy its ref, Copy Link, then Close as Done and Not Needed while it's open, Delete… for an owner
    More,
}

/// "PR merged", "deploy succeeded" (ProjectItemView.words)
pub fn rule_words(rule: &str) -> String {
    match rule {
        "pr.merged" => "PR merged".into(),
        "pr.opened" => "PR opened".into(),
        "deploy.succeeded" => "deploy succeeded".into(),
        "children.closed" => "everything under it closed".into(),
        "version.approved" => "a version approved".into(),
        r => r.replace('.', " "),
    }
}

/// "deploy succeeded" → "Deploy succeeded" (a PR stays a PR)
fn sentence(words: &str) -> String {
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// "1 step left", "2 steps left", "All met"
pub fn steps_left(left: usize) -> String {
    match left {
        0 => "All met".into(),
        1 => "1 step left".into(),
        n => format!("{n} steps left"),
    }
}

/// The fields the card's box lists, as Swift's `fields` does: only those that are set, in its order.
pub fn field_rows(view: &ProjectsView, t: &Task) -> Vec<(&'static str, String)> {
    let w = t.work.as_option().cloned().unwrap_or_default();
    let people = |ms: &[next_board::pb::MemberRef]| ms.iter().map(|m| format!("@{}", m.name)).collect::<Vec<_>>().join(", ");
    let mut rows = vec![];
    if let Some(o) = w.owner.as_option().filter(|o| !o.name.is_empty()) {
        rows.push(("Owner", format!("@{}", o.name)));
    }
    if !w.doers.is_empty() {
        rows.push(("Doing it", people(&w.doers)));
    }
    if !w.reviewers.is_empty() {
        rows.push(("Reviewers", people(&w.reviewers)));
    }
    if let Some(e) = t.epic.as_option().filter(|e| !e.name.is_empty()) {
        let title = view.epics.iter().find(|x| x.id == e.id).and_then(|x| x.work.as_option()).map(|w| w.title.clone());
        rows.push(("Under", match title { Some(ti) => format!("{} {}", e.name, ti), None => e.name.clone() }));
    }
    if let Some(s) = t.sprint.as_option().and_then(|s| view.sprints.iter().find(|x| x.id == s.id)) {
        rows.push(("Sprint", s.name.clone()));
    }
    if let Some(pr) = model::priority(t) {
        rows.push(("Priority", pr.to_string()));
    }
    match (model::date_text(w.deadline.as_option()), model::date_text(w.target.as_option())) {
        (Some(d), _) => rows.push(("Deadline", d)),
        (None, Some(t)) => rows.push(("Target", t)),
        _ => {}
    }
    if !w.labels.is_empty() {
        rows.push(("Labels", w.labels.join(", ")));
    }
    rows
}

/// The card's rows a click from the tree acts on: ⋯'s Copy rows, its links, its Posts.
pub(crate) fn clicks(id: u64) -> bool {
    id == A_MORE_BELOW
        || id == A_COPY_REF
        || id == A_COPY_LINK
        || (A_CLOSE_DONE..=A_MOVE_PROJECT).contains(&id)
        || (A_LINK0..A_LINK0 + 100).contains(&id)
        || (A_POST0..A_POST0 + 100).contains(&id)
}

impl ProjectsView {
    /// A click from the tree on one of the card's rows (`clicks`), as the pointer's would: true if it was one shown.
    pub(crate) fn card_click(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if id == A_MORE_BELOW {
            self.card_scroll.scroll_to_bottom();
            cx.notify();
            return true;
        }
        let Some(t) = self.task().cloned() else { return false };
        // ⋯'s Close as and Delete… (task_close.rs)
        let how = match id {
            A_CLOSE_DONE => Some(next_board::task_close::TaskClose::Done),
            A_CLOSE_NOT_NEEDED => Some(next_board::task_close::TaskClose::NotNeeded),
            _ => None,
        };
        if let Some(how) = how {
            self.close_task(&t.id, how, cx);
            return true;
        }
        if id == A_DELETE {
            self.want_delete(&t.id, cx);
            return true;
        }
        if id == A_CLOSE_DUPLICATE || id == A_MOVE_PROJECT {
            let on = if id == A_CLOSE_DUPLICATE { crate::task_pick::PickFor::Duplicate(t.id.clone()) } else { crate::task_pick::PickFor::Project(t.id.clone()) };
            self.open_pick(on, cx);
            return true;
        }
        if id == A_COPY_REF || id == A_COPY_LINK {
            let text = if id == A_COPY_REF { t.r#ref.clone() } else { format!("pointman://item/{}", t.r#ref) };
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.card_menu = None;
            cx.notify();
            return true;
        }
        if (A_LINK0..A_LINK0 + 100).contains(&id) {
            let Some(url) = t.work.as_option().and_then(|w| w.links.get((id - A_LINK0) as usize).cloned()) else { return false };
            cx.open_url(&url);
            return true;
        }
        let posts = self.board.borrow().task_posts(&t.id).unwrap_or_default();
        let Some((post, _)) = posts.get((id - A_POST0) as usize) else { return false };
        cx.emit(crate::comments::CommentEvent::Post(next_posts::ctx::PostEvent::Open(format!("pm:post:{}", post.id))));
        true
    }

    /// Opens or closes one of the card's menus.
    pub(crate) fn toggle_card_menu(&mut self, menu: CardMenu, cx: &mut Context<Self>) {
        self.card_menu = if self.card_menu == Some(menu) { None } else { Some(menu) };
        cx.notify();
    }

    /// A section's label, as Swift's `section` writes it: LINKS AND PRS, in the label style.
    fn section_label(&self, title: &str, p: &Palette) -> Div {
        div().px(pt(Space::XS)).typed(TypeStyle::Label, p).text_color(p.dim).child(tokens::label(title))
    }

    /// What the card is, over its comments: the scroll they go in after it.
    pub(crate) fn card_page(&mut self, t: &Task, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let w = t.work.as_option().cloned().unwrap_or_default();
        let cat = model::task_cat(t);
        let mut col = div().id("projects-task").flex().flex_col().gap(pt(Space::L)).p(pt(Space::L)).size_full().overflow_y_scroll().track_scroll(&self.card_scroll);

        // its kind, ref and project (KindMark, the ref in caption semibold, the project's chip)
        let (symbol, kind) = model::kind_mark(&model::task_kind(t));
        let project = self.projects.iter().find(|x| x.key == self.key).map(crate::title_of).filter(|t| !t.is_empty()).unwrap_or_else(|| self.key.clone());
        let chip = div()
            .flex()
            .items_center()
            .gap(pt(3.))
            .px(pt(6.))
            .py(pt(1.))
            .rounded_full()
            .bg(tokens::alpha(p.done, Fill::CHIP))
            .text_color(p.done)
            .typed(TypeStyle::Caption, p)
            .child(icon("rectangle.split.3x1").size(TypeStyle::Caption.size()).color(p.done))
            .child(project);
        let head = div()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .typed(TypeStyle::Caption, p)
            .text_color(p.dim)
            .child(div().flex().items_center().gap(pt(3.)).child(icon(symbol).size(TypeStyle::Caption.size()).color(p.dim)).child(kind))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(t.r#ref.clone()))
            .child(chip);
        let title = div().typed(TypeStyle::Title2, p).font_weight(FontWeight::BOLD).child(task_title(t));

        // its state as a pill (its column's dot, its own state's name, a chevron), its menu the other columns; ⋯ beside it
        let state = model::state_name(t);
        let tag = self.node(A_STATE, Role::Button, format!("State: {state}. Move it"), self.card_menu == Some(CardMenu::State), true);
        let pill = div()
            .id("projects-task-state")
            .relative()
            .flex()
            .items_center()
            .gap(pt(6.))
            .px(pt(Space::M))
            .h(pt(36.))
            .rounded_full()
            .cursor_pointer()
            .bg(tokens::alpha(p.accent, Fill::CHIP))
            .text_color(p.accent)
            .typed(TypeStyle::Subheadline, p)
            .font_weight(FontWeight::SEMIBOLD)
            .child(tag)
            .child(column_dot(cat, TypeStyle::Subheadline.size(), p))
            .child(state.clone())
            .child(icon("chevron.down").size(TypeStyle::Caption.size()).color(p.accent))
            .on_click(cx.listener(|v, _, _, cx| v.toggle_card_menu(CardMenu::State, cx)));
        let more_tag = self.node(A_CARD_MORE, Role::Button, "More".into(), self.card_menu == Some(CardMenu::More), true);
        let more = div()
            .id("projects-task-more")
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .size(pt(36.))
            .rounded_full()
            .cursor_pointer()
            .bg(tokens::alpha(p.text, 0.06))
            .child(more_tag)
            .child(icon("ellipsis").size(TypeStyle::Body.size()).color(p.dim))
            .on_click(cx.listener(|v, _, _, cx| v.toggle_card_menu(CardMenu::More, cx)));
        let menu = self.card_menu.map(|m| self.card_menu_el(m, t, p, cx));
        let pills = div().relative().flex().items_center().gap(pt(Space::S)).child(pill).child(more).children(menu);
        col = col.child(div().flex().flex_col().gap(pt(Space::S)).child(head).child(title).child(pills));

        // its words, or "No description"
        col = col.child(match w.body.as_ref().map(|b| b.trim().to_string()).filter(|b| !b.is_empty()) {
            // VEL-214: as a post draws it (next-posts' markdown): headings, bold, code, lists, tables, and links that open
            // as a post's do (through the comments' context)
            Some(body) => {
                let ctx = self.comments_ctx(&next_board::tasks::thread_of(t).unwrap_or_default(), cx);
                div().child(next_posts::text::markdown(&body, &[], p, &ctx, &format!("task-{}", t.id), 0, None))
            }
            None => div().typed(TypeStyle::Subheadline, p).text_color(p.faint).child("No description"),
        });

        // the fields that are set, in a rounded box
        let rows = field_rows(self, t);
        if !rows.is_empty() {
            let tag = self.node(A_FIELDS, Role::List, "Fields".into(), false, false);
            let mut boxed = card_box(p).relative().child(tag);
            for (i, (name, value)) in rows.into_iter().enumerate() {
                let tag = self.node(crate::A_FIELD0 + i as u64, Role::Label, format!("{name}: {value}"), false, false);
                boxed = boxed.child(
                    div()
                        .relative()
                        .flex()
                        .items_baseline()
                        .gap(pt(Space::M))
                        .px(pt(Space::M))
                        .min_h(pt(40.))
                        .items_center()
                        .typed(TypeStyle::Subheadline, p)
                        .child(tag)
                        .child(div().w(pt(96.)).flex_none().text_color(p.dim).child(name))
                        .child(div().flex_1().min_w_0().child(value)),
                );
            }
            col = col.child(boxed);
        }

        // what "done" waits for: each rule, ticked once it's closed
        if !w.done_when.is_empty() {
            let closed = matches!(cat, Cat::Done | Cat::Dropped);
            let left = if closed { 0 } else { w.done_when.len() };
            let mut boxed = card_box(p).pb(pt(Space::XS)).child(
                div()
                    .flex()
                    .items_center()
                    .px(pt(Space::M))
                    .min_h(pt(40.))
                    .child(div().flex_1().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).child("Done when"))
                    .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(steps_left(left))),
            );
            for rule in &w.done_when {
                let (mark, ink) = if closed { ("checkmark.circle.fill", p.done) } else { ("circle", p.dim) };
                boxed = boxed.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(pt(Space::S))
                        .px(pt(Space::M))
                        .min_h(pt(34.))
                        .typed(TypeStyle::Subheadline, p)
                        .child(icon(mark).size(TypeStyle::Subheadline.size()).color(ink))
                        .child(div().text_color(if closed { p.dim } else { p.text }).child(sentence(&rule_words(rule)))),
                );
            }
            col = col.child(boxed);
        }

        // what it needs
        if !w.needs.is_empty() {
            let mut list = card_box(p);
            for n in &w.needs {
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(pt(Space::S))
                        .px(pt(Space::M))
                        .min_h(pt(40.))
                        .typed(TypeStyle::Subheadline, p)
                        .child(icon("circle.dashed").size(TypeStyle::Subheadline.size()).color(p.faint))
                        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child(n.name.clone())),
                );
            }
            col = col.child(div().flex().flex_col().gap(pt(Space::S)).child(self.section_label("Needs", p)).child(list));
        }

        // its links and PRs, a card each that opens it
        if !w.links.is_empty() {
            let mut list = card_box(p);
            for (i, l) in w.links.iter().enumerate() {
                let url = l.clone();
                let (name, under) = link_words(l);
                let tag = self.node(A_LINK0 + i as u64, Role::Link, format!("{name}, {under}"), false, true);
                list = list.child(
                    div()
                        .id(("projects-task-link", i))
                        .relative()
                        .flex()
                        .items_center()
                        .gap(pt(Space::S))
                        .px(pt(Space::M))
                        .py(pt(Space::S))
                        .min_h(pt(44.))
                        .cursor_pointer()
                        .child(tag)
                        .child(icon("arrow.up.forward.square").size(TypeStyle::Subheadline.size()).color(p.accent))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .gap(pt(2.))
                                .child(div().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).text_color(p.accent).truncate().child(name))
                                .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(under)),
                        )
                        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                );
            }
            col = col.child(div().flex().flex_col().gap(pt(Space::S)).child(self.section_label("Links and PRs", p)).child(list));
        }

        // its Posts: who said what about it in other threads, each opening where it is (TaskPostsSection), while core
        // counts any
        if w.post_count > 0 {
            let got = self.board.borrow().task_posts(&t.id);
            let mut list = card_box(p);
            match &got {
                None => list = list.child(div().px(pt(Space::M)).min_h(pt(40.)).flex().items_center().text_color(p.dim).child("Loading…")),
                Some(posts) => {
                    for (i, (post, thread)) in posts.iter().enumerate() {
                        let who = post.author.as_option().map(|a| a.name.clone()).unwrap_or_else(|| "Someone".into());
                        let words: String = post
                            .blocks
                            .iter()
                            .filter_map(|b| match &b.family {
                                Some(next_board::types::pointman::v1::__buffa::oneof::block::Family::Text(x)) => Some(x.markdown.clone()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join(" ");
                        let preview = next_board::preview_line(&words);
                        let tag = self.node(A_POST0 + i as u64, Role::Link, format!("{who} in {thread}: {preview}"), false, true);
                        let link = format!("pm:post:{}", post.id);
                        list = list.child(
                            div()
                                .id(("projects-task-post", i))
                                .relative()
                                .flex()
                                .flex_col()
                                .gap(pt(2.))
                                .px(pt(Space::M))
                                .py(pt(Space::S))
                                .cursor_pointer()
                                .child(tag)
                                .child(
                                    div()
                                        .flex()
                                        .items_baseline()
                                        .gap(pt(Space::S))
                                        .child(div().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).child(who))
                                        .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(format!("in {thread}"))),
                                )
                                .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).truncate().child(preview))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(crate::comments::CommentEvent::Post(next_posts::ctx::PostEvent::Open(link.clone())))
                                })),
                        );
                    }
                }
            }
            let n = got.as_ref().map_or(w.post_count as usize, |g| g.len().max(w.post_count as usize));
            col = col.child(div().flex().flex_col().gap(pt(Space::S)).child(self.section_label(&next_board::tasks::posts_title(n), p)).child(list));
        }
        col
    }

    /// The open menu under the pills: the other columns (each moves it there), or ⋯'s Copy rows.
    fn card_menu_el(&mut self, menu: CardMenu, t: &Task, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = vec![];
        let row = |id: u64, label: String, sel: bool, view: &mut ProjectsView| {
            let tag = view.node(id, Role::MenuItem, label.clone(), sel, true);
            div()
                .id(("projects-task-menu", id as usize))
                .relative()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .px(pt(Space::S))
                .py(pt(Space::XS))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .hover(|d| d.bg(tokens::alpha(p.accent, Fill::CHIP)))
                .child(tag)
        };
        match menu {
            CardMenu::State => {
                let here = model::task_cat(t);
                for (i, c) in Cat::COLUMNS.into_iter().enumerate() {
                    if c == here {
                        continue;
                    }
                    let id = t.id.clone();
                    rows.push(
                        row(crate::A_MOVE0 + i as u64, c.title().to_string(), false, self)
                            .child(column_dot(c, TypeStyle::Callout.size(), p))
                            .child(c.title())
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.card_menu = None;
                                v.move_to(&id, c, cx);
                            }))
                            .into_any_element(),
                    );
                }
            }
            CardMenu::More => {
                let r = t.r#ref.clone();
                let link = format!("pointman://item/{r}");
                rows.push(
                    row(A_COPY_REF, format!("Copy {r}"), false, self)
                        .child(format!("Copy {r}"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(r.clone()));
                            v.card_menu = None;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                rows.push(
                    row(A_COPY_LINK, "Copy Link".into(), false, self)
                        .child("Copy Link")
                        .on_click(cx.listener(move |v, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                            v.card_menu = None;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                // Close as while it's open, Delete… for an owner or an admin, under a line (TaskCloseItems)
                let open = self.can_close(&t.id);
                let delete = self.board.borrow().can_delete_tasks();
                // Move to Project… (MB-627), as TaskCloseItems has it first
                rows.push(div().my(pt(Space::XS)).h(gpui::px(1.)).bg(p.edge).into_any_element());
                let mid = t.id.clone();
                rows.push(
                    row(A_MOVE_PROJECT, "Move to Project\u{2026}".into(), false, self)
                        .child("Move to Project\u{2026}")
                        .on_click(cx.listener(move |v, _, _, cx| v.open_pick(crate::task_pick::PickFor::Project(mid.clone()), cx)))
                        .into_any_element(),
                );
                if open {
                    for (node, words, how) in [
                        (A_CLOSE_DONE, "Close as Done", next_board::task_close::TaskClose::Done),
                        (A_CLOSE_NOT_NEEDED, "Close as Not Needed", next_board::task_close::TaskClose::NotNeeded),
                    ] {
                        let id = t.id.clone();
                        rows.push(
                            row(node, words.into(), false, self)
                                .child(words)
                                .on_click(cx.listener(move |v, _, _, cx| v.close_task(&id, how.clone(), cx)))
                                .into_any_element(),
                        );
                    }
                    let id = t.id.clone();
                    rows.push(
                        row(A_CLOSE_DUPLICATE, "Close as Duplicate\u{2026}".into(), false, self)
                            .child("Close as Duplicate\u{2026}")
                            .on_click(cx.listener(move |v, _, _, cx| v.open_pick(crate::task_pick::PickFor::Duplicate(id.clone()), cx)))
                            .into_any_element(),
                    );
                }
                if delete {
                    let id = t.id.clone();
                    rows.push(
                        row(A_DELETE, "Delete\u{2026}".into(), false, self)
                            .text_color(p.alert)
                            .child("Delete\u{2026}")
                            .on_click(cx.listener(move |v, _, _, cx| v.want_delete(&id, cx)))
                            .into_any_element(),
                    );
                }
            }
        }
        div()
            .absolute()
            .left_0()
            .top(gpui::relative(1.))
            .child(
                gpui::deferred(
                    gpui::anchored().anchor(gpui::Corner::TopLeft).child(
                        div()
                            .id("projects-task-menu")
                            .occlude()
                            // a file's Mac view under it comes off while it's up (VEL-147)
                            .child(next_ui::cover())
                            .flex()
                            .flex_col()
                            .mt(pt(Space::XS))
                            .min_w(pt(180.))
                            .p(pt(Space::XS))
                            .rounded(pt(Radius::CONTROL))
                            .bg(p.top)
                            .border_1()
                            .border_color(p.edge)
                            .shadow_lg()
                            .text_color(p.text)
                            .typed(TypeStyle::Callout, p)
                            .children(rows),
                    ),
                )
                .with_priority(1),
            )
            .into_any_element()
    }
}

/// A link's card words: its page's name (a PR "#134 · owner/repo", else the host and path), and the address under it.
pub fn link_words(url: &str) -> (String, String) {
    let bare = url.trim_start_matches("https://").trim_start_matches("http://");
    let parts: Vec<&str> = bare.split('/').collect();
    let name = match parts.as_slice() {
        ["github.com", owner, repo, "pull", n, ..] => format!("PR #{n} · {owner}/{repo}"),
        ["github.com", owner, repo, "issues", n, ..] => format!("Issue #{n} · {owner}/{repo}"),
        [host, ..] => host.to_string(),
        [] => url.to_string(),
    };
    (name, url.to_string())
}

/// Swift's `.card()`: the surface, its edge, a card's corners.
fn card_box(p: &Palette) -> Div {
    // flex_none: in the card's scroll, a box that clips its corners would otherwise shrink to nothing
    div().flex().flex_none().flex_col().rounded(pt(Radius::CARD)).bg(p.surface).border_1().border_color(p.edge).overflow_hidden()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VEL-214: a task's description is drawn as a post's markdown: a heading and bold come out as their words, without
    /// their marks (James's still had `###` and `**`).
    #[gpui::test]
    fn a_cards_description_is_drawn_as_markdown(cx: &mut gpui::TestAppContext) {
        use next_board::{FixtureBoard, SharedBoard};
        cx.update(|cx| next_theme::install(cx, "day"));
        let mut fixture = FixtureBoard::new();
        fixture.set_task_body("VEL-40", "### Plan\n\nShown **only** when blank.");
        let board: SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(fixture));
        struct Host(gpui::Entity<ProjectsView>);
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(self.0.clone())
            }
        }
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board.clone(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        v.update(cx, |v, cx| {
            v.open_project("VEL", cx);
            v.open_task("task_1840", cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        let task = board.borrow().tasks("VEL").into_iter().find(|t| t.id == "task_1840").expect("VEL-40");
        let words: Vec<String> = v.update(cx, |v, cx| {
            let ctx = v.comments_ctx(&next_board::tasks::thread_of(&task).unwrap_or_default(), cx);
            ctx.text_regions().into_iter().filter(|r| r.post == "task-task_1840").map(|r| r.text).collect()
        });
        assert_eq!(words, ["Plan", "Shown only when blank."]);
    }

    /// A task core counts posts about: its card lists them under Posts, each saying who and where; a row opens its post.
    #[gpui::test]
    fn a_card_lists_the_posts_about_it_elsewhere(cx: &mut gpui::TestAppContext) {
        use next_board::{Board, FixtureBoard, SharedBoard};
        cx.update(|cx| next_theme::install(cx, "day"));
        let mut fixture = FixtureBoard::new();
        // VEL-40 carried by a post in Spike results, and counted on the task, as core does
        let post = {
            let mut p = fixture.posts("ch_30002")[0].clone();
            p.id = "post_77001".into();
            p.channel = next_board::pb::ChannelRef { id: "ch_30002".into(), ..Default::default() }.into();
            p.tasks = vec![next_board::pb::TaskRef { id: "task_1840".into(), name: "VEL-40".into(), ..Default::default() }];
            p
        };
        fixture.arrive(post);
        fixture.set_post_count("VEL-40", 1);
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(fixture));
        let board: SharedBoard = fixture.clone();
        struct Host(gpui::Entity<ProjectsView>);
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(self.0.clone())
            }
        }
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(board, cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let opened = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let o = opened.clone();
        cx.update(|_, cx| {
            cx.subscribe(&v, move |_, e: &crate::comments::CommentEvent, _| {
                if let crate::comments::CommentEvent::Post(next_posts::ctx::PostEvent::Open(l)) = e {
                    o.borrow_mut().push(l.clone());
                }
            })
            .detach()
        });
        v.update(cx, |v, cx| {
            v.open_project("VEL", cx);
            v.open_task("task_1840", cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let row = v.read_with(cx, |v, _| v.meta.get(&A_POST0).map(|m| m.label.clone()));
        assert!(row.as_deref().is_some_and(|l| l.contains("in Spike results")), "{row:?}");
        use next_ui::a11y::Screen;
        let press = next_ui::accesskit::ActionRequest {
            action: next_ui::accesskit::Action::Click,
            target_tree: next_ui::accesskit::TreeId::ROOT,
            target_node: next_ui::accesskit::NodeId(A_POST0),
            data: None,
        };
        v.update(cx, |v, cx| assert!(v.act(&press, cx)));
        assert_eq!(*opened.borrow(), ["pm:post:post_77001"]);
    }

    #[test]
    fn the_cards_words_are_swifts() {
        assert_eq!(sentence(&rule_words("pr.merged")), "PR merged");
        assert_eq!(sentence(&rule_words("deploy.succeeded")), "Deploy succeeded");
        assert_eq!(sentence(&rule_words("custom.thing")), "Custom thing");
        assert_eq!((steps_left(0), steps_left(1), steps_left(3)), ("All met".into(), "1 step left".into(), "3 steps left".into()));
        assert_eq!(link_words("https://github.com/pointman-ai/pointman/pull/134").0, "PR #134 · pointman-ai/pointman");
        assert_eq!(link_words("https://spacesheep.dev/@james/vel-29").0, "spacesheep.dev");
    }
}
