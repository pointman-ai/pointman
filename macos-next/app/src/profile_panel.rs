//! Someone's profile in a panel beside the thread (VEL-86), as the Mac app's ProfileView (Navigator.open's `.profile`,
//! MB-737): their face, name, @handle and what they are; About, their description; then their posts you can see, newest
//! first, under a line saying how many and where they post most. A post opens where it is. The board reads it once
//! (GetProfile, next-board's profiles.rs); until then the header comes from the workspace's members and "Loading…".
//!
//! A child module of task_panels.rs.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Context, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, Render, Window, div, prelude::*};
use next_board::SharedBoard;
use next_board::profiles::{activity_line, kind_line};
use next_posts::ctx::{PostCtx, PostEvent, PostItem};
use next_theme::palette;
use next_theme::tokens::{Space, TypeStyle, Typed, label, pt};

/// What a profile asks of the window: a post's link or reaction, or a post opened where it is.
pub enum ProfileEvent {
    Post(PostEvent),
    Open(String),
}

pub struct ProfileView {
    board: SharedBoard,
    pub handle: String,
    focus: FocusHandle,
    /// the posts' contexts, one per thread their posts are in
    ctxs: HashMap<String, Rc<PostCtx>>,
}

impl EventEmitter<ProfileEvent> for ProfileView {}

impl ProfileView {
    pub fn new(board: SharedBoard, handle: &str, cx: &mut Context<Self>) -> ProfileView {
        ProfileView { board, handle: handle.trim_start_matches('@').to_string(), focus: cx.focus_handle(), ctxs: HashMap::new() }
    }

    /// Who it's of, as the panel's bar says it: their name, else @handle.
    pub fn title(&self) -> String {
        let b = self.board.borrow();
        let name = b.member_profile(&self.handle).and_then(|p| p.member.into_option()).map(|m| m.name).filter(|n| !n.is_empty());
        name.or_else(|| b.members().into_iter().find(|m| m.handle == self.handle).map(|m| m.name).filter(|n| !n.is_empty()))
            .unwrap_or_else(|| format!("@{}", self.handle))
    }

    fn ctx(&mut self, thread: &str, cx: &mut Context<Self>) -> Rc<PostCtx> {
        if let Some(c) = self.ctxs.get(thread) {
            return c.clone();
        }
        let mut ctx = PostCtx::new(self.board.clone(), thread);
        let me = cx.weak_entity();
        ctx.on_event = Rc::new(move |e, cx| {
            let _ = me.update(cx, |_, cx| cx.emit(ProfileEvent::Post(e)));
        });
        let ctx = Rc::new(ctx);
        self.ctxs.insert(thread.to_string(), ctx.clone());
        ctx
    }
}

impl Focusable for ProfileView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ProfileView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        let got = self.board.borrow().member_profile(&self.handle);
        let member = got.as_ref().and_then(|g| g.member.as_option().cloned()).or_else(|| {
            self.board.borrow().members().into_iter().find(|m| m.handle == self.handle)
        });
        let mut col = div().id("profile").flex().flex_col().gap(pt(Space::L)).p(pt(Space::L)).size_full().overflow_y_scroll().track_focus(&self.focus);

        // their face, name, @handle and what they are (ProfileView's header)
        let (name, agent, robot, kind, about) = match &member {
            Some(m) => {
                let k = m.kind.to_i32();
                (if m.name.is_empty() { m.handle.clone() } else { m.name.clone() }, k == 2, k == 3, kind_line(m), m.description.clone().filter(|d| !d.trim().is_empty()))
            }
            None => (format!("@{}", self.handle), false, false, String::new(), None),
        };
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap(pt(14.))
                .child(next_posts::post::face(&self.handle, &name, agent || robot, 64., &p))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(pt(3.))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(pt(6.))
                                .child(div().typed(TypeStyle::Title2, &p).font_weight(FontWeight::BOLD).child(name.clone()))
                                .when(robot, |d| d.child(div().typed(TypeStyle::Label, &p).text_color(p.dim).child("BOT"))),
                        )
                        .child(div().text_color(p.dim).child(format!("@{}", self.handle)))
                        .when(!kind.is_empty(), |d| d.child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(kind.clone()))),
                ),
        );

        // About
        col = col.child(
            div()
                .flex()
                .flex_col()
                .gap(pt(Space::S))
                .child(div().typed(TypeStyle::Label, &p).text_color(p.dim).child(label("About")))
                .child(match about {
                    Some(text) => div().typed(TypeStyle::Body, &p).child(text),
                    None => div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child("No description yet."),
                }),
        );

        // their posts, newest first, each opening where it is
        let Some(got) = got else {
            return col.child(div().text_color(p.dim).child("Loading…"));
        };
        let mut posts = div().flex().flex_col().gap(pt(Space::XS)).child(div().typed(TypeStyle::Label, &p).text_color(p.dim).child(label(&activity_line(&got))));
        for (ix, post) in got.posts.iter().enumerate() {
            let thread = post.thread.as_option().map(|t| t.id.clone()).unwrap_or_default();
            let ctx = self.ctx(&thread, cx);
            let item = PostItem {
                post: post.clone(),
                activity: None,
                index: ix,
                show_header: true,
                quote: None,
                selected: false,
                landed: false,
                marked: false,
                keys: false,
                flash: None,
                new_day: None,
                new_posts: None,
                in_side: false,
                side_replies: None,
                ctx,
            };
            let link = format!("pm:post:{}", post.id);
            posts = posts.child(
                div()
                    .id(("profile-post", ix))
                    .cursor_pointer()
                    .child(next_posts::post::post_view(&item, cx))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(ProfileEvent::Open(link.clone())))),
            );
        }
        col.child(posts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn a_profile_names_them_and_lists_their_posts(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let v = cx.update(|cx| cx.new(|cx| ProfileView::new(board, "@velocity", cx)));
        v.read_with(cx, |v, _| {
            assert_eq!(v.handle, "velocity");
            assert_eq!(v.title(), "Velocity");
        });
        let nobody = cx.update(|cx| cx.new(|cx| ProfileView::new(next_board::fixture(), "nobody", cx)));
        nobody.read_with(cx, |v, _| assert_eq!(v.title(), "@nobody"));
    }
}
