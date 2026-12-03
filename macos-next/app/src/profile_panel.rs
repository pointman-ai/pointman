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
use next_board::agent_profiles::{self as ap, AgentRead};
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
/// VEL-105 step 6b, an agent's sections: Try Again, Add/Edit notes, Add Extension, the take-away's Cancel
pub const A_TRY: u64 = 70_006;
pub const A_NOTES: u64 = 70_007;
pub const A_ADD: u64 = 70_008;
pub const A_CANCEL_TAKE: u64 = 70_009;
/// each extension's Remove: A_REMOVE0 + its place, up to 30
pub const A_REMOVE0: u64 = 70_010;
pub const A_TAKE: u64 = 70_040;
/// the sections' words: How it runs, the notes, the extensions
pub const A_HOW: u64 = 70_041;
pub const A_NOTES_TEXT: u64 = 70_042;
pub const A_EXT: u64 = 70_043;
/// Add Extension's list's Cancel
pub const A_CANCEL_ADD: u64 = 70_044;
/// Edit how it runs
pub const A_EDIT: u64 = 70_045;
/// Add Extension's list: A_OFFER0 + its place, up to 50
pub const A_OFFER0: u64 = 70_050;
pub const A_POST0: u64 = 70_100;
const A_END: u64 = 71_000;

/// What a profile asks of the window: a post's link or reaction, or a post opened where it is; or (VEL-105) your
/// description's sheet, holding what it says now.
pub enum ProfileEvent {
    Post(PostEvent),
    Open(String),
    Describe(String),
    /// VEL-105 step 6b: an agent's notes' sheet: its handle and what they say now
    Notes(String, String),
    /// VEL-105 step 6b: an agent's Edit how it runs sheet, by its handle
    EditAgent(String),
}

/// VEL-105 step 6b: what a button in an agent's sections does (a click or VoiceOver's press).
#[derive(Clone, Debug, PartialEq)]
enum Act {
    TryAgain,
    Edit,
    Notes(String),
    Adding(bool),
    Remove(String),
    TakeAway(String),
    CancelTake,
    Give(String),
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
    /// VEL-105 step 6b: an agent's sections' buttons as last drawn (node, title, what it does), and their words
    acts: Vec<(u64, String, Act)>,
    agent_spoken: Vec<(u64, String)>,
    /// Add Extension's list is open
    adding: bool,
    /// the extension whose Take Away is being asked
    removing: Option<String>,
    /// what the last give or take-away came to, under the extensions
    said: Option<String>,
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
            acts: vec![],
            agent_spoken: vec![],
            adding: false,
            removing: None,
            said: None,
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
        let picture = member.as_ref().and_then(|m| next_board::files::member_picture(&*self.board.borrow(), m.avatar_url.as_deref()));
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
                .child(next_posts::post::face_with(&self.handle, &name, agent || robot, picture, 64., &p))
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

        // VEL-105 step 6b: an agent's How it runs, its workspace's notes and its extensions (AgentSettingsSection), not a
        // Claude Code session's
        self.acts.clear();
        self.agent_spoken.clear();
        let agent = member.as_ref().is_some_and(|m| m.kind.to_i32() == 2 && m.session.as_option().is_none());
        if agent {
            if let Some(el) = self.agent_sections(&p, cx) {
                col = col.child(el);
            }
        }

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
            let thread = post.channel.as_option().map(|t| t.id.clone()).unwrap_or_default();
            let ctx = self.ctx(&thread, cx);
            let item = PostItem {
                post: post.clone(),
                activity: None,
                index: ix,
                show_header: true,
                quote: None,
                thread_of: None,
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
fn text_button(id: impl Into<gpui::ElementId>, title: impl Into<gpui::SharedString>, p: &next_theme::Palette) -> gpui::Stateful<gpui::Div> {
    let title: gpui::SharedString = title.into();
    div().id(id).relative().cursor_pointer().typed(TypeStyle::Body, p).text_color(p.accent).child(title)
}

/// A section's heading, as About's.
fn heading(title: &str, p: &next_theme::Palette) -> gpui::Div {
    div().typed(TypeStyle::Label, p).text_color(p.dim).child(label(title))
}

/// Words under a section, in the secondary.
fn footnote(text: String, p: &next_theme::Palette) -> gpui::Div {
    div().typed(TypeStyle::Caption, p).text_color(p.dim).child(text)
}

/// A setting: its name, and its value in the secondary at the trailing edge (LabeledContent).
fn labeled(name: &str, value: String, p: &next_theme::Palette) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap(pt(Space::M))
        .child(div().flex_1().min_w_0().typed(TypeStyle::Body, p).child(name.to_string()))
        .child(div().flex_shrink().min_w_0().max_w(gpui::relative(0.6)).text_right().typed(TypeStyle::Body, p).text_color(p.dim).child(value))
}

impl ProfileView {
    /// A button in an agent's sections: drawn, kept for the tree, and done on a click.
    fn act_button(&mut self, node: u64, title: String, act: Act, p: &next_theme::Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        self.acts.push((node, title.clone(), act.clone()));
        text_button(("profile-act", node as usize), title, p)
            .child(track(&self.rects, node))
            .on_click(cx.listener(move |v, _, _, cx| v.run(act.clone(), cx)))
    }

    /// What a button does.
    fn run(&mut self, act: Act, cx: &mut Context<Self>) {
        let handle = self.handle.clone();
        match act {
            Act::TryAgain => self.board.borrow_mut().reload_agent(&handle),
            Act::Edit => cx.emit(ProfileEvent::EditAgent(handle)),
            Act::Notes(now) => cx.emit(ProfileEvent::Notes(handle, now)),
            Act::Adding(on) => self.adding = on,
            Act::Remove(id) => self.removing = Some(id),
            Act::CancelTake => self.removing = None,
            Act::TakeAway(id) => {
                self.removing = None;
                let done = self.board.borrow_mut().grant_extension(&handle, &id, false);
                self.said = Some(done.map(|_| ap::changed(&handle, &id, false)).unwrap_or_else(|why| why));
            }
            Act::Give(id) => {
                self.adding = false;
                let done = self.board.borrow_mut().grant_extension(&handle, &id, true);
                self.said = Some(done.map(|_| ap::changed(&handle, &id, true)).unwrap_or_else(|why| why));
            }
        }
        cx.notify();
    }

    /// How it runs, Notes from your workspace and Extensions, as AgentSettingsSection, its notes and
    /// AgentExtensionsSection draw them; None: not in the registry (Swift's `missing`). Owners and admins get the
    /// buttons, Edit how it runs among them. Choose Voice… and Open session aren't here yet: the voice shows read-only.
    fn agent_sections(&mut self, p: &next_theme::Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let read = self.board.borrow().agent_settings(&self.handle);
        let can_edit = self.board.borrow().owns_workspace() == Some(true);
        let handle = self.handle.clone();
        let out = div().flex().flex_col().gap(pt(Space::L));
        let mut how = div().relative().flex().flex_col().gap(pt(Space::S)).child(track(&self.rects, A_HOW)).child(heading(ap::HOW_IT_RUNS, p));
        let a = match read {
            Some(AgentRead::Missing) => return None,
            None => {
                self.agent_spoken.push((A_HOW, format!("{}: Loading\u{2026}", ap::HOW_IT_RUNS)));
                return Some(out.child(how.child(div().text_color(p.dim).child("Loading\u{2026}"))).into_any_element());
            }
            Some(AgentRead::Failed(why)) => {
                let line = format!("{}: {why}", ap::CANT_LOAD);
                self.agent_spoken.push((A_HOW, line.clone()));
                let again = self.act_button(A_TRY, ap::TRY_AGAIN.into(), Act::TryAgain, p, cx);
                how = how.child(div().typed(TypeStyle::Body, p).text_color(p.alert).child(line)).child(again);
                return Some(out.child(how).into_any_element());
            }
            Some(AgentRead::Loaded(a)) => a,
        };
        let catalogue = self.board.borrow().extensions();

        // How it runs: its profile, each setting, its voice (read-only), then where the settings came from
        let mut said = vec![];
        let mut settings: Vec<(&str, String)> = ap::profile(&a, &catalogue).map(|v| ("Profile", v)).into_iter().collect();
        settings.extend(ap::rows(&a, &catalogue));
        settings.push(("Voice", ap::voice(&a)));
        for (name, value) in settings {
            said.push(format!("{name} {value}"));
            how = how.child(labeled(name, value, p));
        }
        // Edit how it runs, owners and admins (Swift's NavigationLink, in the tint)
        if can_edit {
            how = how.child(self.act_button(A_EDIT, ap::EDIT_HOW.into(), Act::Edit, p, cx));
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let source = ap::source(&a, now);
        said.push(source.clone());
        self.agent_spoken.push((A_HOW, format!("{}: {}", ap::HOW_IT_RUNS, said.join(", "))));
        how = how.child(footnote(source, p));

        // Notes from your workspace
        let notes = a.notes.clone().filter(|n| !n.is_empty());
        self.agent_spoken.push((A_NOTES_TEXT, format!("{}: {}", ap::NOTES_TITLE, notes.clone().unwrap_or_else(|| ap::NONE_YET.into()))));
        let mut notes_el = div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .child(track(&self.rects, A_NOTES_TEXT))
            .child(heading(ap::NOTES_TITLE, p))
            .child(match &notes {
                Some(text) => div().typed(TypeStyle::Body, p).child(text.clone()),
                None => div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(ap::NONE_YET),
            });
        if can_edit {
            let b = self.act_button(A_NOTES, ap::notes_button(notes.is_some()).into(), Act::Notes(notes.clone().unwrap_or_default()), p, cx);
            notes_el = notes_el.child(b);
        }
        notes_el = notes_el.child(footnote(ap::notes_about(&handle), p));

        // Extensions: what it's been given, its claude.ai connectors, Remove with its ask; Add Extension's list
        let mut have: Vec<(String, String, &'static str)> =
            ap::granted(&handle, &catalogue).into_iter().map(|e| (e.id.clone(), e.name.clone(), ap::kind_words(&e))).collect();
        have.extend(ap::connectors(&a).into_iter().map(|c| (c.clone(), ap::connector_name(&c).to_string(), "claude.ai connector")));
        let mut ext = div().relative().flex().flex_col().gap(pt(Space::S)).child(track(&self.rects, A_EXT)).child(heading(ap::EXTENSIONS_TITLE, p));
        let mut names = vec![];
        for (i, (id, name, kind)) in have.iter().enumerate().take(30) {
            names.push(format!("{name}, {kind}"));
            let mut row = div()
                .flex()
                .items_center()
                .gap(pt(Space::M))
                .child(div().flex_1().min_w_0().flex().flex_col().child(div().typed(TypeStyle::Body, p).child(name.clone())).child(footnote(kind.to_string(), p)));
            if can_edit {
                row = row.child(self.act_button(A_REMOVE0 + i as u64, ap::REMOVE.into(), Act::Remove(id.clone()), p, cx));
            }
            ext = ext.child(row);
            if self.removing.as_deref() == Some(id.as_str()) {
                let take = self.act_button(A_TAKE, ap::TAKE_AWAY.into(), Act::TakeAway(id.clone()), p, cx).text_color(p.alert);
                let cancel = self.act_button(A_CANCEL_TAKE, ap::CANCEL.into(), Act::CancelTake, p, cx);
                ext = ext.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(pt(Space::XS))
                        .pl(pt(Space::M))
                        .child(div().typed(TypeStyle::Body, p).font_weight(FontWeight::SEMIBOLD).child(ap::take_away_ask(name, &handle)))
                        .child(footnote(ap::TAKE_AWAY_WHY.into(), p))
                        .child(div().flex().gap(pt(Space::M)).child(take).child(cancel)),
                );
            }
        }
        if have.is_empty() {
            ext = ext.child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(ap::NONE_YET));
        }
        self.agent_spoken.push((A_EXT, format!("{}: {}", ap::EXTENSIONS_TITLE, if names.is_empty() { ap::NONE_YET.to_string() } else { names.join("; ") })));
        let offered = ap::offered(&handle, &catalogue);
        if can_edit && !offered.is_empty() {
            if self.adding {
                let mut list = div().flex().flex_col().gap(pt(Space::XS)).pl(pt(Space::M));
                for (i, e) in offered.iter().enumerate().take(50) {
                    let b = self.act_button(A_OFFER0 + i as u64, format!("{} ({})", e.name, ap::kind_words(e)), Act::Give(e.id.clone()), p, cx);
                    list = list.child(b);
                }
                let cancel = self.act_button(A_CANCEL_ADD, ap::CANCEL.into(), Act::Adding(false), p, cx);
                ext = ext.child(list.child(cancel));
            } else {
                ext = ext.child(self.act_button(A_ADD, ap::ADD_EXTENSION.into(), Act::Adding(true), p, cx));
            }
        }
        if let Some(line) = self.said.clone() {
            ext = ext.child(footnote(line, p));
        }
        ext = ext.child(footnote(ap::EXTENSIONS_FOOTER.into(), p));

        Some(out.child(how).child(notes_el).child(ext).into_any_element())
    }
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
        // VEL-105 step 6b: an agent's sections' words and buttons
        for (id, words) in &self.agent_spoken {
            let mut n = Node::new(Role::Label);
            n.set_label(words.clone());
            kids.extend(put(&mut nodes, *id, n));
        }
        for (id, title, _) in &self.acts {
            let mut n = Node::new(Role::Button);
            n.set_label(title.clone());
            n.add_action(A11yAction::Click);
            kids.extend(put(&mut nodes, *id, n));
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
        // VEL-105 step 6b: an agent's sections' buttons
        if let Some((_, _, act)) = self.acts.iter().find(|(n, _, _)| *n == id).cloned() {
            self.run(act, cx);
            return true;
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
            assert!(board.borrow_mut().reply("ch_30003", &format!("Note {i}")).is_some(), "a post of mine");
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

    /// VEL-105 step 6b: an agent's profile has How it runs (each setting, its voice read-only, who edited it), its notes
    /// and its extensions, with an owner's buttons: Edit notes asks for the sheet; Add Extension lists what it could be
    /// given, and a pick gives it; Remove asks first, and Take Away takes it. VoiceOver reads the sections and presses
    /// the buttons.
    #[gpui::test]
    fn an_agents_profile_shows_how_it_runs_its_notes_and_extensions(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let board: SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let b2 = board.clone();
        let (view, cx) = cx.add_window_view(move |_, cx| ProfileView::new(b2, "velocity", cx));
        cx.simulate_resize(gpui::size(gpui::px(600.), gpui::px(1400.)));
        let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear());
        draw(cx);
        let titles = |v: &ProfileView| v.acts.iter().map(|(_, t, _)| t.clone()).collect::<Vec<_>>();
        view.read_with(cx, |v, cx| {
            let how = v.agent_spoken.iter().find(|(n, _)| *n == A_HOW).map(|(_, w)| w.clone()).expect("How it runs");
            assert!(how.contains("Machine mac-m4") && how.contains("Voice Heart \u{b7} 1\u{d7}") && how.contains("Edited by @james"), "{how}");
            assert!(titles(v).contains(&"Edit notes".to_string()) && titles(v).contains(&"Edit how it runs".to_string()), "{:?}", titles(v));
            let f = v.fragment(cx);
            assert!(f.nodes.iter().any(|(n, node)| n.0 == A_HOW && node.label().is_some_and(|l| l.starts_with("How it runs: "))));
            assert!(f.nodes.iter().any(|(n, node)| n.0 == A_NOTES && node.role() == Role::Button));
        });

        let asked = std::rc::Rc::new(std::cell::RefCell::new(None));
        let a2 = asked.clone();
        cx.update(|_, cx| {
            cx.subscribe(&view, move |_, e: &ProfileEvent, _| {
                if let ProfileEvent::Notes(h, now) = e {
                    *a2.borrow_mut() = Some((h.clone(), now.clone()));
                }
            })
            .detach()
        });
        view.update(cx, |v, cx| {
            let act = v.acts.iter().find(|(n, _, _)| *n == A_NOTES).map(|(_, _, a)| a.clone()).unwrap();
            v.run(act, cx);
        });
        assert_eq!(asked.borrow().clone(), Some(("velocity".to_string(), "Leads the Next work. Builds on the Air, never on the m4.".to_string())));

        let offered = ap::offered("velocity", &board.borrow().extensions());
        let Some(first) = offered.first().cloned() else { return };
        view.update(cx, |v, cx| v.run(Act::Adding(true), cx));
        draw(cx);
        view.read_with(cx, |v, _| assert!(v.acts.iter().any(|(n, _, a)| *n == A_OFFER0 && *a == Act::Give(first.id.clone())), "{:?}", titles(v)));
        view.update(cx, |v, cx| v.run(Act::Give(first.id.clone()), cx));
        assert!(ap::granted("velocity", &board.borrow().extensions()).iter().any(|e| e.id == first.id), "given");
        view.read_with(cx, |v, _| assert_eq!(v.said.clone(), Some(ap::changed("velocity", &first.id, true))));

        view.update(cx, |v, cx| v.run(Act::Remove(first.id.clone()), cx));
        draw(cx);
        view.read_with(cx, |v, _| assert!(titles(v).contains(&"Take Away".to_string()), "{:?}", titles(v)));
        view.update(cx, |v, cx| v.run(Act::TakeAway(first.id.clone()), cx));
        assert!(!ap::granted("velocity", &board.borrow().extensions()).iter().any(|e| e.id == first.id), "taken away");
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
