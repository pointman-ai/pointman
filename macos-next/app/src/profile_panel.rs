//! Someone's profile in a panel beside the thread (VEL-86), as the Mac app's ProfileView (Navigator.open's `.profile`,
//! MB-737): their face, name, @handle and what they are; About, their description; then their posts you can see, newest
//! first, under a line saying how many and where they post most. A post opens where it is. The board reads it once
//! (GetProfile, next-board's profiles.rs); until then the header comes from the workspace's members and "Loading…".
//!
//! A child module of task_panels.rs.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, Render, Window, div, prelude::*};
use next_board::SharedBoard;
use next_ui::a11y::{Fragment, Screen};
use next_ui::accesskit::{Action as A11yAction, ActionRequest, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};
use next_board::profiles::{self as pr, activity_line, kind_line};
use next_posts::ctx::{PostCtx, PostEvent, PostItem};
use next_theme::palette;
use next_theme::tokens::{Space, TypeStyle, Typed, label, pt};

/// the profile's nodes: 70_000 to 70_999 (its posts' rows: A_POST0 + their place, up to 500)
pub const A_PROFILE: u64 = 70_000;
pub const A_NAME: u64 = 70_001;
pub const A_ABOUT: u64 = 70_002;
pub const A_POSTS: u64 = 70_003;
/// VEL-105 step 6: your own profile's Add a description / Edit description
pub const A_DESCRIBE: u64 = 70_004;
/// VEL-105 step 6: Older posts, under their posts while core has more
pub const A_OLDER: u64 = 70_005;
pub const A_POST0: u64 = 70_100;
const A_END: u64 = 71_000;

/// What a profile asks of the window: a post's link or reaction, or a post opened where it is; or (VEL-105) your
/// description's sheet, holding what it says now.
pub enum ProfileEvent {
    Post(PostEvent),
    Open(String),
    Describe(String),
}

pub struct ProfileView {
    board: SharedBoard,
    pub handle: String,
    focus: FocusHandle,
    /// the posts' contexts, one per thread their posts are in
    ctxs: HashMap<String, Rc<PostCtx>>,
    rects: Rects,
    /// what the tree says, as last drawn: their name and kind, About, and each post's words and id
    spoken: (String, String, Vec<(String, String)>),
    /// VEL-105 step 6: the buttons as last drawn: your description's (its title, and what it says now), Older posts
    buttons: (Option<(&'static str, String)>, bool),
}

impl EventEmitter<ProfileEvent> for ProfileView {}

impl ProfileView {
    pub fn new(board: SharedBoard, handle: &str, cx: &mut Context<Self>) -> ProfileView {
        ProfileView {
            board,
            handle: handle.trim_start_matches('@').to_string(),
            focus: cx.focus_handle(),
            ctxs: HashMap::new(),
            rects: Rects::default(),
            spoken: Default::default(),
            buttons: (None, false),
        }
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
        forget(&self.rects, A_PROFILE..A_END);
        next_ui::a11y::request(_window, cx);
        let got = self.board.borrow().member_profile(&self.handle);
        let member = got.as_ref().and_then(|g| g.member.as_option().cloned()).or_else(|| {
            self.board.borrow().members().into_iter().find(|m| m.handle == self.handle)
        });
        let mut col = div()
            .id("profile")
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::L))
            .p(pt(Space::L))
            .size_full()
            .overflow_y_scroll()
            .track_focus(&self.focus)
            .child(track(&self.rects, A_PROFILE));

        // their face, name, @handle and what they are (ProfileView's header)
        let (name, agent, robot, kind, about) = match &member {
            Some(m) => {
                let k = m.kind.to_i32();
                (if m.name.is_empty() { m.handle.clone() } else { m.name.clone() }, k == 2, k == 3, kind_line(m), m.description.clone().filter(|d| !d.trim().is_empty()))
            }
            None => (format!("@{}", self.handle), false, false, String::new(), None),
        };
        self.spoken = (
            [name.clone(), format!("@{}", self.handle), kind.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
            about.clone().unwrap_or_else(|| pr::NO_DESCRIPTION.into()),
            vec![],
        );
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap(pt(14.))
                .child(next_posts::post::face(&self.handle, &name, agent || robot, 64., &p))
                .child(
                    div()
                        .relative()
                        .child(track(&self.rects, A_NAME))
                        .flex()
                        .flex_col()
                        .gap(pt(3.))
                        .flex_1()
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

        // About; on your own, the line asking for one and its button (VEL-105 step 6, ProfileView's isMe)
        let mine = !self.handle.is_empty() && self.board.borrow().me() == self.handle;
        let describe = mine.then(|| (pr::describe_button(about.is_some()), about.clone().unwrap_or_default()));
        if mine && about.is_none() {
            self.spoken.1 = pr::DESCRIBE_YOURSELF.into();
        }
        self.buttons = (describe.clone(), false);
        col = col.child(
            div()
                .relative()
                .child(track(&self.rects, A_ABOUT))
                .flex()
                .flex_col()
                .gap(pt(Space::S))
                .child(div().typed(TypeStyle::Label, &p).text_color(p.dim).child(label("About")))
                .child(match about {
                    Some(text) => div().typed(TypeStyle::Body, &p).child(text),
                    None => div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(if mine { pr::DESCRIBE_YOURSELF } else { pr::NO_DESCRIPTION }),
                })
                .when_some(describe, |d, (title, now)| {
                    d.child(
                        text_button("profile-describe", title, &p)
                            .child(track(&self.rects, A_DESCRIBE))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ProfileEvent::Describe(now.clone())))),
                    )
                }),
        );

        // their posts, newest first, each opening where it is
        let Some(got) = got else {
            return col.child(div().text_color(p.dim).child("Loading…"));
        };
        let mut posts = div()
            .relative()
            .child(track(&self.rects, A_POSTS))
            .flex()
            .flex_col()
            .gap(pt(Space::XS))
            .child(div().typed(TypeStyle::Label, &p).text_color(p.dim).child(label(&activity_line(&got))));
        for (ix, post) in got.posts.iter().enumerate().take(500) {
            let words: String = post
                .blocks
                .iter()
                .filter_map(|b| match &b.family {
                    Some(next_board::types::pointman::v1::__buffa::oneof::block::Family::Text(t)) => Some(t.markdown.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            self.spoken.2.push((words.chars().take(200).collect(), post.id.clone()));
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
                editing: false,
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
                    .relative()
                    .child(track(&self.rects, A_POST0 + ix as u64))
                    .cursor_pointer()
                    .child(next_posts::post::post_view(&item, cx))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(ProfileEvent::Open(link.clone())))),
            );
        }
        // VEL-105 step 6: posts they have that you can't see say so (none at all is the line above); Older posts while
        // core has more, as Swift's hasMore
        if got.posts.is_empty() && activity_line(&got) != pr::NO_POSTS {
            posts = posts.child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(pr::NO_POSTS));
        }
        let older = pr::older_page(&got).is_some();
        self.buttons.1 = older;
        if older {
            posts = posts.child(
                text_button("profile-older", pr::OLDER_POSTS, &p)
                    .child(track(&self.rects, A_OLDER))
                    .on_click(cx.listener(|v, _, _, cx| {
                        let handle = v.handle.clone();
                        let _ = v.board.borrow_mut().older_posts(&handle);
                        cx.notify();
                    })),
            );
        }
        col.child(posts)
    }
}

/// VEL-105 step 6: a button in a profile's list as the Mac's List draws one: its words in the accent, no box.
fn text_button(id: &'static str, title: &'static str, p: &next_theme::Palette) -> gpui::Stateful<gpui::Div> {
    div().id(id).relative().cursor_pointer().typed(TypeStyle::Body, p).text_color(p.accent).child(title)
}

impl Screen for ProfileView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        self.focus.is_focused(window).then_some(NodeId(A_PROFILE))
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let put = |nodes: &mut Vec<(NodeId, Node)>, id: u64, mut n: Node| -> Option<NodeId> {
            let b = rects.get(&id)?;
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        let (who, about, posts) = &self.spoken;
        let mut kids = vec![];
        let mut n = Node::new(Role::Heading);
        n.set_label(who.clone());
        kids.extend(put(&mut nodes, A_NAME, n));
        let mut n = Node::new(Role::Label);
        n.set_label(format!("About: {about}"));
        kids.extend(put(&mut nodes, A_ABOUT, n));
        let mut rows = vec![];
        for (ix, (words, id)) in posts.iter().enumerate() {
            let mut n = Node::new(Role::ListItem);
            n.set_label(words.clone());
            n.set_author_id(id.clone());
            n.add_action(A11yAction::Click);
            rows.extend(put(&mut nodes, A_POST0 + ix as u64, n));
        }
        let mut list = Node::new(Role::List);
        list.set_label("Posts");
        list.set_children(rows);
        kids.extend(put(&mut nodes, A_POSTS, list));
        // VEL-105 step 6: your description's button and Older posts
        let (describe, older) = &self.buttons;
        if let Some((title, _)) = describe {
            let mut n = Node::new(Role::Button);
            n.set_label(*title);
            n.add_action(A11yAction::Click);
            kids.extend(put(&mut nodes, A_DESCRIBE, n));
        }
        if *older {
            let mut n = Node::new(Role::Button);
            n.set_label(pr::OLDER_POSTS);
            n.add_action(A11yAction::Click);
            kids.extend(put(&mut nodes, A_OLDER, n));
        }
        let mut root = Node::new(Role::Group);
        root.set_label(format!("Profile: {}", who.split(", ").next().unwrap_or_default()));
        root.set_children(kids);
        if let Some(b) = rects.get(&A_PROFILE) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_PROFILE), root));
        Fragment { root: NodeId(A_PROFILE), nodes, focus: None }
    }

    fn act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if req.action != A11yAction::Click {
            return false;
        }
        // VEL-105 step 6: your description's button and Older posts, as their clicks
        match id {
            A_DESCRIBE => {
                let Some((_, now)) = self.buttons.0.clone() else { return false };
                cx.emit(ProfileEvent::Describe(now));
                return true;
            }
            A_OLDER if self.buttons.1 => {
                let handle = self.handle.clone();
                let _ = self.board.borrow_mut().older_posts(&handle);
                cx.notify();
                return true;
            }
            _ => {}
        }
        if !(A_POST0..A_END).contains(&id) {
            return false;
        }
        let Some((_, post)) = self.spoken.2.get((id - A_POST0) as usize).cloned() else { return false };
        cx.emit(ProfileEvent::Open(format!("pm:post:{post}")));
        true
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

    /// The column beside the 64 pt face takes the rest of its row, so their name, @handle and kind are drawn rather
    /// than squeezed to nothing (as round-q's stills showed).
    #[gpui::test]
    fn the_name_beside_the_face_has_the_rest_of_the_row(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        let (view, cx) = cx.add_window_view(|_, cx| ProfileView::new(board, "velocity", cx));
        cx.simulate_resize(gpui::size(gpui::px(600.), gpui::px(700.)));
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        let name = view.read_with(cx, |v, _| v.rects.borrow().get(&A_NAME).copied()).expect("the name column");
        assert!(name.size.width > gpui::px(300.), "the row's rest beside the face: {name:?}");
        assert!(name.size.height > gpui::px(40.), "name, @handle and kind, one under another: {name:?}");
    }

    /// VEL-105 step 6: your own profile asks for a description with its button (Add, then Edit once there's one, holding
    /// what it says), someone else's has none; Older posts shows while core has more of theirs, and a page more is drawn.
    #[gpui::test]
    fn your_profile_has_a_description_button_and_older_posts(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board: SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let me = board.borrow().me();
        for i in 0..31 {
            assert!(board.borrow_mut().reply("thr_30003", &format!("Note {i}")).is_some(), "a post of mine");
        }
        let b2 = board.clone();
        let m2 = me.clone();
        let (view, cx) = cx.add_window_view(move |_, cx| ProfileView::new(b2, &m2, cx));
        cx.simulate_resize(gpui::size(gpui::px(600.), gpui::px(700.)));
        let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear());
        draw(cx);
        view.read_with(cx, |v, _| {
            assert_eq!(v.buttons.0.as_ref().map(|(t, now)| (*t, now.as_str())), Some(("Add a description", "")));
            assert_eq!(v.spoken.1, pr::DESCRIBE_YOURSELF);
            assert!(v.buttons.1, "more than a page of mine: Older posts");
            assert_eq!(v.spoken.2.len(), pr::FIXTURE_PAGE);
            assert!(v.rects.borrow().contains_key(&A_DESCRIBE) && v.rects.borrow().contains_key(&A_OLDER));
        });
        board.borrow_mut().set_description("Reviews looks.").unwrap();
        board.borrow_mut().older_posts(&me).unwrap();
        draw(cx);
        view.read_with(cx, |v, _| {
            assert_eq!(v.buttons.0.as_ref().map(|(t, now)| (*t, now.as_str())), Some(("Edit description", "Reviews looks.")));
            assert!(v.spoken.2.len() > pr::FIXTURE_PAGE, "a page more: {}", v.spoken.2.len());
        });
    }

    /// VEL-105 step 6: someone else's profile has no description button, and says "No description yet." when they
    /// have none.
    #[gpui::test]
    fn someone_elses_profile_has_no_description_button(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = next_board::fixture();
        assert_ne!(board.borrow().me(), "velocity");
        let (view, cx) = cx.add_window_view(|_, cx| ProfileView::new(board, "velocity", cx));
        cx.simulate_resize(gpui::size(gpui::px(600.), gpui::px(700.)));
        cx.update(|window, cx| window.draw(cx).clear());
        view.read_with(cx, |v, _| {
            assert!(v.buttons.0.is_none(), "someone else's: no button");
            assert!(!v.rects.borrow().contains_key(&A_DESCRIBE));
        });
    }
}
