//! A post's menu (VEL-101; VEL-83 for its first four items), as the Mac app's PostMenuItems has it
//! (MessageViews.swift:417), in its order:
//!   React ▸ (its six), Reply in Side Thread (Reply, in a side thread), Quote in Thread, Follow or Unfollow Side Thread,
//!   Open <its task> for each, Link to Task… and Unlink <each task it was given>, Open @<its author>, Open <its machine>,
//!   Pin or Unpin and Pin with Side Thread, Needs You's
//!   Mark Complete and Dismiss (a right-click's, on a post in your Needs you), Show in Finder, Copy Text, Copy Table(s),
//!   Copy Link, Copy Data as CSV, and on your own posts Edit… and Delete under a line.
//! An archived thread's posts take no reactions, replies, quotes, edits or deletes (MB-638): the rest stay.
//!
//! It opens on a right-click on a post (the main thread's, a thread panel's or a side thread's), on the ⋯ of a hovered
//! post's corner (without Needs You, as Swift's `full: false`), and from VoiceOver's Show Menu. In the accessibility
//! tree it's a Menu of MenuItems, the first with the focus; React's six are a Menu of their own once it's open. Esc
//! closes it (React's first, when open). Link to Task…'s picker is link_task.rs's. dd-calls (VEL-109): Show in Call
//! first, while you're in a call (a right-click's, as Swift's `full`; calls.rs does it).
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, Bounds, Context, Corner, Pixels, Point, Window, anchored, div, point, prelude::*, px};
use next_board::post_copy;
use next_theme::palette;
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{arect, forget, track};

use super::Root;

/// the post menu's node ids: the menu, then its items (9_611 on)
pub const A_POST_MENU: u64 = 9_610;
/// React's own menu, then its six (9_671 on)
pub const A_REACT_MENU: u64 = 9_670;
const A_POST_MENU_END: u64 = 9_700;
/// a menu's narrowest, and React's six's width (their emoji are narrower)
const MENU_MIN_W: f32 = 160.;

/// The quick reactions, as Swift's MessageRow.quickReactions: React's six, R then 1 to 6 (the hover's are the first four)
pub const REACTIONS: [&str; 6] = next_posts::hover::REACTIONS;

/// What an item does.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    /// opens React's six beside it
    React,
    Reaction(&'static str),
    /// its side thread, its box ready; in a side thread, that one's box
    Reply,
    Quote,
    /// its side thread followed, or not
    Follow,
    OpenTask(String),
    /// Link to Task…'s picker (link_task.rs)
    LinkTask,
    /// a task it was given taken off: its id, its ref
    Unlink(String, String),
    /// a handle
    OpenAuthor(String),
    /// a machine's id (its name when it has none)
    OpenMachine(String),
    /// pinned this way (Some(true): with its side thread), or unpinned
    Pin(Option<bool>),
    /// off your Needs you: dealt with (Mark Complete), or not (Dismiss)
    Needs { dismissed: bool },
    ShowInFinder,
    CopyText,
    CopyTables,
    CopyLink,
    CopyData,
    Edit,
    Delete,
    /// another module's item (`open_items_menu`): what it does, given the window
    Call(MenuCall),
    /// dd-calls (VEL-109): the post shown in your call (calls.rs)
    ShowInCall,
}

/// An item another module puts in a menu of its own drawn as a post's (dd-files' file tiles: Open File, Open in New
/// Window…): run with the window when it's picked, by a click, ↩ or VoiceOver's press.
#[derive(Clone)]
pub struct MenuCall(pub std::rc::Rc<dyn Fn(&mut Root, &mut Window, &mut Context<Root>)>);

impl MenuCall {
    pub fn new(f: impl Fn(&mut Root, &mut Window, &mut Context<Root>) + 'static) -> MenuCall {
        MenuCall(std::rc::Rc::new(f))
    }
}

impl std::fmt::Debug for MenuCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MenuCall")
    }
}

impl PartialEq for MenuCall {
    fn eq(&self, other: &Self) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &other.0)
    }
}

/// One item: its words, what it does, the destructive one in the alert's colour, a line above it (Swift's Divider), or
/// a section's name above it (Needs You).
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub title: String,
    pub run: Run,
    pub alert: bool,
    pub line: bool,
    pub heading: Option<&'static str>,
}

impl Run {
    /// The keys.toml action whose key does it to the selected post, for the key its row shows (VEL-211).
    pub fn key_id(&self) -> Option<&'static str> {
        Some(match self {
            Run::React => "post.react",
            Run::Reply => "post.reply",
            Run::Quote => "post.quote",
            Run::Follow => "post.follow",
            Run::OpenTask(_) => "post.task",
            Run::LinkTask => "post.link_task",
            Run::OpenAuthor(_) => "post.author",
            Run::Pin(Some(true)) => "post.pin_side",
            Run::Pin(_) => "post.pin",
            Run::ShowInFinder => "post.show_in_finder",
            Run::CopyText => "post.copy_text",
            Run::CopyLink => "post.copy_link",
            Run::Edit => "post.edit",
            Run::Delete => "post.delete",
            Run::ShowInCall => "post.show_in_call",
            _ => return None,
        })
    }
}

/// An item: its words and what it does (no line above it, not the destructive one).
pub fn item(title: impl Into<String>, run: Run) -> Item {
    Item { title: title.into(), run, alert: false, line: false, heading: None }
}

/// What the menu knows of its post when it opens.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// a right-click's (Needs You too); the ⋯'s has less
    pub full: bool,
    pub archived: bool,
    pub mine: bool,
    /// in a side thread: its root
    pub in_thread: Option<String>,
    /// it has a side thread of replies, or is the root on top of its own
    pub has_side: bool,
    /// its side thread followed, once your follows are known
    pub following: Option<bool>,
    /// Quote in Thread: a post in a thread's own stream
    pub quote: bool,
    /// its tasks: id, ref
    pub tasks: Vec<(String, String)>,
    /// the tasks it was given, which Unlink takes off (not those its words name): id, ref
    pub unlinkable: Vec<(String, String)>,
    pub author: Option<String>,
    /// its machine: id (or name), name
    pub machine: Option<(String, String)>,
    /// None: your pins aren't known yet; Some(None) not pinned; Some(Some(side)) pinned, with its side thread or not
    pub pinned: Option<Option<bool>>,
    /// it's in your Needs you
    pub needs: bool,
    /// one of its files is on this Mac
    pub local_file: bool,
    pub tables: usize,
    pub chart: bool,
    /// dd-calls (VEL-109): you're in a call here: Show in Call comes first
    pub in_call: bool,
}

/// The menu's items for a post, in Swift's PostMenuItems' order.
pub fn items(f: &Facts) -> Vec<Item> {
    let open = !f.archived;
    let mut out = vec![];
    // dd-calls (VEL-109): first while you're in a call (MessageViews.swift:434's ShowInCallItem)
    if f.full && f.in_call {
        out.push(item("Show in Call", Run::ShowInCall));
    }
    if open {
        out.push(item("React", Run::React));
        out.push(item(if f.in_thread.is_none() { "Reply in Thread" } else { "Reply" }, Run::Reply));
        if f.quote {
            out.push(item("Quote in Channel", Run::Quote));
        }
    }
    if f.has_side && f.in_thread.is_none()
        && let Some(on) = f.following
    {
        out.push(item(if on { "Unfollow Thread" } else { "Follow Thread" }, Run::Follow));
    }
    for (id, r) in &f.tasks {
        out.push(item(format!("Open {}", if r.is_empty() { "Its Task" } else { r.as_str() }), Run::OpenTask(id.clone())));
    }
    // LinkTask.swift: Link to Task…, and Unlink for each task it was given
    if open {
        out.push(item("Link to Task…", Run::LinkTask));
        for (id, r) in &f.unlinkable {
            out.push(item(format!("Unlink {}", if r.is_empty() { "Task" } else { r.as_str() }), Run::Unlink(id.clone(), if r.is_empty() { id.clone() } else { r.clone() })));
        }
    }
    if let Some(h) = f.author.as_ref().filter(|h| !h.is_empty()) {
        out.push(item(format!("Open @{h}"), Run::OpenAuthor(h.clone())));
    }
    if let Some((id, name)) = &f.machine {
        out.push(item(format!("Open {name}"), Run::OpenMachine(id.clone())));
    }
    // PinMenuItems: Pin or Unpin, and Pin with Side Thread on a side thread's root not pinned that way
    if let Some(kind) = f.pinned {
        out.push(if kind.is_some() { item("Unpin", Run::Pin(None)) } else { item("Pin", Run::Pin(Some(false))) });
        if f.has_side && f.in_thread.is_none() && kind != Some(true) {
            out.push(item("Pin with Thread", Run::Pin(Some(true))));
        }
    }
    if f.full && f.needs {
        out.push(Item { heading: Some("Needs You"), ..item("Mark Complete", Run::Needs { dismissed: false }) });
        out.push(item("Dismiss", Run::Needs { dismissed: true }));
    }
    if f.local_file {
        out.push(item("Show in Finder", Run::ShowInFinder));
    }
    out.push(item("Copy Text", Run::CopyText));
    if f.tables > 0 {
        out.push(item(post_copy::copy_tables_title(f.tables), Run::CopyTables));
    }
    out.push(item("Copy Link", Run::CopyLink));
    if f.chart {
        out.push(item("Copy Data as CSV", Run::CopyData));
    }
    if f.mine && open {
        out.push(Item { line: true, ..item("Edit…", Run::Edit) });
        out.push(Item { alert: true, ..item("Delete", Run::Delete) });
    }
    out
}

/// A post's menu, open where it was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct PostMenu {
    pub thread: String,
    pub post: String,
    /// where (window points)
    pub at: Point<Pixels>,
    /// yours: Edit… and Delete too
    pub mine: bool,
    pub items: Vec<Item>,
    /// React's six are open beside it
    pub react: bool,
    /// where the six go (react_place): from where React's row was drawn last frame; none yet, they wait a frame
    pub react_at: Option<(Point<Pixels>, Corner)>,
    /// the side thread it was opened in: its root
    pub side: Option<String>,
}

/// An item pressed through the accessibility tree, run on the next frame (where there's a window)
pub type Deferred = (PostMenu, Run);

/// Where React's six open beside its row `b` (window points), as an NSMenu's submenu does: their top-left a hair past
/// the menu's right edge, their first emoji level with React; or, with no room for their width `w` before the window's
/// edge `room`, their top-right at the menu's left edge.
pub fn react_place(b: Bounds<Pixels>, w: Pixels, room: Pixels) -> (Point<Pixels>, Corner) {
    let y = b.origin.y - px(4.);
    let right = b.origin.x + b.size.width + px(4.);
    if right + w + px(8.) <= room { (point(right, y), Corner::TopLeft) } else { (point(b.origin.x - px(4.), y), Corner::TopRight) }
}

impl Root {
    /// A post's Menu (a right-click, VoiceOver's Show Menu) or More (its hover ⋯) from a thread's posts: its menu there.
    /// `thread`: the posts' own (None: the window's open thread); `side`: the side thread's root, from one.
    /// And a reaction right-clicked (who reacted, each opening their profile: ReactionsRow's menu), and a decision's
    /// Other… (your own words in the reply box, post_keys.rs).
    pub(crate) fn post_menu_event(&mut self, e: next_posts::PostEvent, thread: Option<String>, side: Option<String>, cx: &mut Context<Self>) {
        let Some(thread) = thread.or_else(|| self.current_thread()) else { return };
        let (post, at, full) = match e {
            next_posts::PostEvent::Menu { post, at } => (post, at, true),
            next_posts::PostEvent::More { post, at } => (post, at, false),
            next_posts::PostEvent::Reactors { post, at, who } => {
                let items = who.into_iter().map(|h| item(format!("Open @{h}"), Run::OpenAuthor(h))).collect();
                self.show_post_menu(PostMenu { thread, post, at, mine: false, items, react: false, react_at: None, side }, cx);
                return;
            }
            next_posts::PostEvent::Other { post } => {
                self.post_keys.answer = Some((thread, post, side));
                cx.notify();
                return;
            }
            _ => return,
        };
        self.open_post_menu(&thread, &post, at, full, side, cx);
    }

    /// A post's Menu or More from the posts view `view` made for the window (root.rs's handler): its thread is the
    /// window's open one while the window has the view, else that of the thread panel holding it now (a split leaves
    /// the window's view in the panel it was in), which takes the keys, as a click on it does.
    pub(crate) fn post_view_event(&mut self, e: next_posts::PostEvent, view: gpui::EntityId, cx: &mut Context<Self>) {
        if self.posts_view.as_ref().is_some_and(|v| v.entity_id() == view) {
            return self.post_menu_event(e, None, None, cx);
        }
        let held = self.panels.held.values().find_map(|h| match h {
            super::panels::Panel::Thread(Some(s)) if s.posts_view.as_ref().is_some_and(|v| v.entity_id() == view) => s.thread.clone(),
            _ => None,
        });
        let Some(thread) = held else { return };
        self.press_wanted = Some(view);
        self.post_menu_event(e, Some(thread), None, cx);
    }

    /// A menu of another module's items at `at`, on a post (dd-files' file tiles), drawn and keyed as a post's menu
    /// is: each `item(title, Run::Call(MenuCall::new(…)))`, a line above one with `line: true`. Its caller is dd-files'
    /// file_menu.rs, on its own branch until the two merge.
    #[allow(dead_code)]
    pub(crate) fn open_items_menu(&mut self, thread: &str, post: &str, at: Point<Pixels>, items: Vec<Item>, cx: &mut Context<Self>) {
        let m = PostMenu { thread: thread.to_string(), post: post.to_string(), at, mine: false, items, react: false, react_at: None, side: None };
        self.show_post_menu(m, cx);
    }

    /// A post's menu, at `at`; `full`: a right-click's.
    pub(crate) fn open_post_menu(&mut self, thread: &str, post: &str, at: Point<Pixels>, full: bool, side: Option<String>, cx: &mut Context<Self>) {
        let Some(f) = self.menu_facts(thread, post, full, side.as_deref(), cx) else { return };
        let m = PostMenu { thread: thread.to_string(), post: post.to_string(), at, mine: f.mine, items: items(&f), react: false, react_at: None, side };
        self.show_post_menu(m, cx);
    }

    /// `m` open now. The last menu's rects are forgotten first, so React's six go by this one's rows, never by where
    /// another menu's were drawn.
    fn show_post_menu(&mut self, m: PostMenu, cx: &mut Context<Self>) {
        forget(&self.rects, A_POST_MENU..A_POST_MENU_END);
        self.post_menu = Some(m);
        cx.notify();
    }

    /// What the menu needs to know of a post, from the board and the views showing it.
    fn menu_facts(&self, thread: &str, post: &str, full: bool, side: Option<&str>, cx: &Context<Self>) -> Option<Facts> {
        let p = self.find(thread, post)?;
        let in_thread = p.in_thread.as_option().map(|r| r.id.clone());
        let b = self.board.borrow();
        let replies = b.activity(thread).iter().find(|a| a.post.as_option().is_some_and(|x| x.id == post)).and_then(|a| a.thread.as_option().map(|s| s.replies)).unwrap_or(0);
        let has_side = replies > 0 || side == Some(post);
        let local_file = {
            use next_board::pb::__buffa::oneof::block::Family as F;
            p.blocks
                .iter()
                .filter_map(|bl| match &bl.family {
                    Some(F::Files(f)) => Some(f.files.iter().filter_map(|x| x.file.as_option().map(|r| r.id.clone())).collect::<Vec<_>>()),
                    _ => None,
                })
                .flatten()
                .any(|id| b.file(&id).and_then(|f| next_files::local::find(&*b, &f)).is_some())
        };
        Some(Facts {
            full,
            archived: self.thread_archived(thread, cx),
            mine: b.is_mine(&p),
            has_side,
            following: if has_side { b.following(post) } else { None },
            quote: side.is_none() && in_thread.is_none(),
            tasks: p.tasks.iter().map(|t| (if t.id.is_empty() { t.name.clone() } else { t.id.clone() }, t.name.clone())).collect(),
            unlinkable: next_board::post_tasks::unlinkable(&p, &b.activity(thread)),
            author: p.author.as_option().map(|a| a.name.clone()),
            machine: p.machine.as_option().map(|m| (if m.id.is_empty() { m.name.clone() } else { m.id.clone() }, if m.name.is_empty() { m.id.clone() } else { m.name.clone() })),
            pinned: b.pins().map(|_| b.pinned(post)),
            needs: full && b.needs_items().iter().any(|i| i.post == post),
            local_file,
            tables: post_copy::tables(&p).len(),
            chart: post_copy::chart_of(&p).is_some(),
            in_call: b.calls().is_some_and(|s| s.mine().is_some()),
            in_thread,
        })
    }

    /// Whether a thread is archived: as a view showing it says, else as the board's lists have it.
    pub(super) fn thread_archived(&self, thread: &str, cx: &Context<Self>) -> bool {
        let views = self.posts_view.iter().chain(self.panels.held.values().filter_map(|p| match p {
            super::panels::Panel::Thread(Some(s)) => s.posts_view.as_ref(),
            _ => None,
        }));
        for v in views {
            let v = v.read(cx);
            if v.thread_id() == thread {
                return v.archived();
            }
        }
        let b = self.board.borrow();
        b.channel(thread).is_some_and(|t| t.archived_at.as_option().is_some())
    }

    /// Esc while a post's menu is open: React's six close first, then the menu.
    pub(super) fn post_menu_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        if ks.key != "escape" || ks.modifiers.number_of_modifiers() != 0 {
            return false;
        }
        let Some(m) = self.post_menu.as_mut() else { return false };
        if m.react {
            m.react = false;
        } else {
            self.post_menu = None;
        }
        cx.notify();
        true
    }

    /// Each frame, first thing in Root's render, before it forgets the rects it draws (A_REPLY on, this menu's with
    /// them): React's six beside its row as it was drawn last frame. A menu not drawn yet draws its six on the next
    /// frame (a sixtieth of a second on).
    pub(super) fn post_menu_place(&mut self, window: &mut Window) {
        let row = self.post_menu.as_ref().and_then(|m| m.items.iter().position(|i| i.run == Run::React));
        let drawn = row.and_then(|i| self.rects.borrow().get(&(A_POST_MENU + 1 + i as u64)).copied());
        if let Some(m) = self.post_menu.as_mut() {
            m.react_at = drawn.map(|b| react_place(b, window.rem_size() * (MENU_MIN_W / 16.), window.viewport_size().width));
            if m.react && row.is_some() && m.react_at.is_none() {
                window.request_animation_frame();
            }
        }
    }

    /// Each frame: an item pressed from the accessibility tree runs now that there's a window, and the menu's rects
    /// are drawn again below, or not at all.
    pub(super) fn post_menu_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((menu, run)) = self.post_menu_deferred.take() {
            self.post_menu_run(&menu, run, window, cx);
        }
        // and a workflow w asked for once its view is there, a decision's Other… (post_keys.rs)
        self.post_keys_frame(window, cx);
        forget(&self.rects, A_POST_MENU..A_POST_MENU_END);
    }

    /// An item of the open menu pressed from the accessibility tree: React opens its six (the focus on the first);
    /// any other closes it, and runs on the next frame.
    pub(super) fn post_menu_press(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        // Link to Task…'s rows (link_task.rs)
        if self.is_link_task_row(id) {
            return self.link_task_press(id, cx);
        }
        let Some(menu) = self.post_menu.as_mut() else { return false };
        let run = if (A_REACT_MENU + 1..A_REACT_MENU + 1 + REACTIONS.len() as u64).contains(&id) && menu.react {
            Run::Reaction(REACTIONS[(id - A_REACT_MENU - 1) as usize])
        } else {
            match menu.items.get(id.wrapping_sub(A_POST_MENU + 1) as usize).map(|i| i.run.clone()) {
                Some(Run::React) => {
                    menu.react = !menu.react;
                    cx.notify();
                    return true;
                }
                Some(run) if id < A_REACT_MENU => run,
                _ => return false,
            }
        };
        let Some(menu) = self.post_menu.take() else { return false };
        self.post_menu_deferred = Some((menu, run));
        cx.notify();
        true
    }

    /// Whether `id` is one of the open menu's items (or React's six, open).
    pub(super) fn is_post_menu_item(&self, id: u64) -> bool {
        self.is_link_task_row(id) || self.post_menu.as_ref().is_some_and(|m| {
            (A_POST_MENU + 1..A_POST_MENU + 1 + m.items.len() as u64).contains(&id)
                || (m.react && (A_REACT_MENU + 1..A_REACT_MENU + 1 + REACTIONS.len() as u64).contains(&id))
        })
    }

    /// The open menu's nodes: a Menu of its MenuItems, as the thread's More's; the focus on its first item, or on React's
    /// first while its six are open.
    pub(super) fn post_menu_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, kids: &mut Vec<NodeId>) -> Option<NodeId> {
        // Link to Task…'s picker, while it's up (link_task.rs)
        if let Some(focus) = self.link_task_nodes(nodes, kids) {
            return Some(focus);
        }
        let menu = self.post_menu.as_ref()?;
        let rects = self.rects.borrow();
        let node = |nodes: &mut Vec<(NodeId, Node)>, id: u64, title: &str, expanded: Option<bool>| {
            let mut n = Node::new(Role::MenuItem);
            n.set_label(title);
            n.add_action(A11yAction::Click);
            if let Some(open) = expanded {
                n.set_expanded(open);
            }
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(id), n));
            NodeId(id)
        };
        let items: Vec<NodeId> = menu
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let id = node(nodes, A_POST_MENU + 1 + i as u64, &it.title, (it.run == Run::React).then_some(menu.react));
                // dd-calls (VEL-109): Swift's id for it
                if it.run == Run::ShowInCall
                    && let Some((_, n)) = nodes.iter_mut().find(|(k, _)| *k == id)
                {
                    n.set_author_id("show-in-call");
                }
                id
            })
            .collect();
        let mut focus = items.first().copied();
        let mut m = Node::new(Role::Menu);
        m.set_label("Post");
        if let Some(b) = rects.get(&A_POST_MENU) {
            m.set_bounds(arect(*b));
        }
        m.set_children(items);
        nodes.push((NodeId(A_POST_MENU), m));
        kids.push(NodeId(A_POST_MENU));
        if menu.react {
            let six: Vec<NodeId> = REACTIONS.iter().enumerate().map(|(i, e)| node(nodes, A_REACT_MENU + 1 + i as u64, &format!("React {e}"), None)).collect();
            focus = six.first().copied();
            let mut r = Node::new(Role::Menu);
            r.set_label("React");
            if let Some(b) = rects.get(&A_REACT_MENU) {
                r.set_bounds(arect(*b));
            }
            r.set_children(six);
            nodes.push((NodeId(A_REACT_MENU), r));
            kids.push(NodeId(A_REACT_MENU));
        }
        focus
    }

    pub(super) fn post_menu_run(&mut self, menu: &PostMenu, run: Run, window: &mut Window, cx: &mut Context<Self>) {
        if run == Run::React {
            if let Some(m) = self.post_menu.as_mut() {
                m.react = !m.react;
            }
            cx.notify();
            return;
        }
        self.post_menu = None;
        let (thread, post) = (menu.thread.as_str(), menu.post.as_str());
        match run {
            Run::React => {}
            Run::Reaction(e) => self.react(post, e, cx),
            Run::Reply => self.reply_in_side(thread, post, window, cx),
            Run::Quote => self.quote_in_thread(thread, post, cx),
            Run::Follow => {
                self.toggle_follow(post, cx);
            }
            Run::OpenTask(t) => {
                self.open_link(&format!("pm:task:{t}"), cx);
            }
            Run::LinkTask => {
                self.ask_link_task(thread, post, cx);
                window.focus(&self.focus);
            }
            Run::Unlink(id, name) => {
                let done = self.board.borrow_mut().unlink_post(post, &id);
                self.status = match done {
                    Ok(()) => next_board::post_tasks::unlinked_said(&name),
                    Err(why) => why,
                };
                self.posts_stale = true;
            }
            Run::OpenAuthor(h) => {
                self.open_link(&format!("pm:member:{h}"), cx);
            }
            Run::OpenMachine(m) => {
                self.open_link(&format!("pm:machine:{m}"), cx);
            }
            Run::Pin(want) => self.set_pin(post, want, true, cx),
            Run::Needs { dismissed } => {
                let done = self.board.borrow_mut().clear_needs_you(post, dismissed);
                self.status = match done {
                    Ok(()) if dismissed => "Dismissed".into(),
                    Ok(()) => "Marked complete".into(),
                    Err(why) => why,
                };
            }
            Run::ShowInFinder => self.show_in_finder_of(thread, post),
            Run::CopyText => {
                if let Some(p) = self.find(thread, post) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(next_board::post_text(&p)));
                    self.status = "Copied the post".into();
                }
            }
            Run::CopyTables => {
                if let Some((tsv, said)) = self.find(thread, post).and_then(|p| post_copy::copy_tables(&p)) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(tsv));
                    self.status = said.into();
                }
            }
            Run::CopyLink => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(self.post_link(thread, post)));
                self.status = "Copied the post's link".into();
            }
            // Swift's says nothing
            Run::CopyData => {
                if let Some(csv) = self.find(thread, post).and_then(|p| post_copy::chart_of(&p).map(post_copy::chart_csv)) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(csv));
                }
            }
            Run::Edit => self.edit_where_shown(thread, post, window, cx),
            Run::Delete => self.ask_delete(thread, post, window, cx),
            Run::Call(f) => (f.0)(self, window, cx),
            Run::ShowInCall => self.show_post_in_call(thread, post),
        }
        cx.notify();
    }

    /// Reply in Side Thread: its side thread inside its panel, its box ready (o, the Mac's openSide); a side thread's
    /// post: that side thread's box, at it.
    pub(super) fn reply_in_side(&mut self, thread: &str, post: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.find(thread, post) else { return };
        let root = p.in_thread.as_option().map(|r| r.id.clone()).unwrap_or_else(|| post.to_string());
        let at = (root != post).then_some(post);
        self.open_side(thread, &root, at, super::panels::SidePlace::Inside, true, window, cx);
    }

    /// Quote in Thread: the post answered in its thread itself, its quote over the reply box, which has the keys (the
    /// Mac's quoteInThread); the panel showing the thread comes forward first.
    pub(super) fn quote_in_thread(&mut self, thread: &str, post: &str, cx: &mut Context<Self>) {
        if !self.show_thread(thread, cx) {
            return;
        }
        self.ring_off(cx);
        self.area = super::Area::Thread;
        let target = next_reply::Target::answering(thread, post);
        self.reply.update(cx, |r, cx| {
            r.open(target, cx);
            r.focus(cx);
        });
    }

    /// Edit…: a side thread's post in that side thread's box (it comes forward, the keys in its box); the rest in the
    /// thread's own (post_writes.rs).
    pub(super) fn edit_where_shown(&mut self, thread: &str, post: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.find(thread, post) else { return };
        let Some(root) = p.in_thread.as_option().map(|r| r.id.clone()) else {
            self.edit_in_box(thread, post, cx);
            return;
        };
        if !self.board.borrow().is_mine(&p) {
            self.status = "You can only edit your own posts".into();
            return;
        }
        self.open_side(thread, &root, Some(post), super::panels::SidePlace::Inside, true, window, cx);
        let reply = self.panels.inside.values().find(|s| s.thread == thread && s.root == root).map(|s| s.reply.clone()).or_else(|| {
            self.panels.held.values().find_map(|h| match h {
                super::panels::Panel::Side(s) if s.thread == thread && s.root == root => Some(s.reply.clone()),
                _ => None,
            })
        });
        let words = next_board::posts::editable_text(&p);
        match reply {
            Some(r) => r.update(cx, |r, cx| {
                r.edit(thread, post, &words, cx);
                r.focus(cx);
            }),
            None => self.edit_in_box(thread, post, cx),
        }
    }

    /// Show in Finder: the first of the post's files that's on this Mac (LocalFiles.swift's show(post:)).
    fn show_in_finder_of(&mut self, thread: &str, post: &str) {
        use next_board::pb::__buffa::oneof::block::Family as F;
        let Some(p) = self.find(thread, post) else { return };
        let here = {
            let b = self.board.borrow();
            p.blocks
                .iter()
                .filter_map(|bl| match &bl.family {
                    Some(F::Files(f)) => Some(f.files.iter().filter_map(|x| x.file.as_option().map(|r| r.id.clone())).collect::<Vec<_>>()),
                    _ => None,
                })
                .flatten()
                .find_map(|id| b.file(&id).and_then(|f| next_files::local::find(&*b, &f)))
        };
        match here {
            Some(path) if next_files::local::reveal(&path) => {}
            _ => self.status = "That post's file isn't on this Mac".into(),
        }
    }

    /// The open post menu, over everything, kept inside the window, closed by a click outside it (the thread's More
    /// menu's way); React's six beside it once open.
    pub(super) fn post_menu_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.post_menu.clone()?;
        let p = palette(cx).clone();
        let mut kids: Vec<AnyElement> = vec![];
        for (i, it) in menu.items.iter().enumerate() {
            let id = A_POST_MENU + 1 + i as u64;
            if it.line {
                kids.push(div().my(pt(Space::XS)).h(px(1.)).bg(p.edge).into_any_element());
            }
            if let Some(h) = it.heading {
                kids.push(div().my(pt(Space::XS)).h(px(1.)).bg(p.edge).into_any_element());
                kids.push(div().px(pt(Space::S)).pt(pt(2.)).typed(TypeStyle::Caption, &p).text_color(p.dim).child(h).into_any_element());
            }
            let (m, run, react) = (menu.clone(), it.run.clone(), it.run == Run::React);
            // T opens the first of its tasks only
            let first = !matches!(it.run, Run::OpenTask(_)) || !menu.items[..i].iter().any(|o| matches!(o.run, Run::OpenTask(_)));
            let key = it.run.key_id().filter(|_| first).and_then(|k| crate::menus::key(&self.keys, k));
            kids.push(
                crate::menus::row(("post-menu-item", i), it.title.clone(), key, &p)
                    .debug_selector(move || format!("post-menu-{id}"))
                    .child(track(&self.rects, id))
                    .when(it.alert, |d| d.text_color(p.alert))
                    .when(react && menu.react, |d| d.bg(alpha(p.accent, Fill::CHIP)))
                    .when(react, |d| d.child(div().text_color(p.dim).child("›")))
                    // React's six open while the pointer is on it, and close on another item (an NSMenu's submenu)
                    .on_hover(cx.listener(move |r, on: &bool, _, cx| {
                        if let Some(m) = r.post_menu.as_mut()
                            && *on
                            && m.react != react
                        {
                            m.react = react;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |r, _, window, cx| r.post_menu_run(&m, run.clone(), window, cx)))
                    .into_any_element(),
            );
        }
        let panel = |id: &'static str, at: Point<Pixels>, corner: Corner, node: u64, kids: Vec<AnyElement>| {
            anchored().anchor(corner).position(at).snap_to_window_with_margin(gpui::Edges::all(px(8.))).child(
                div()
                    .id(id)
                    .occlude()
                    .relative()
                    // a file's Mac view under it comes off while it's up (VEL-147), as a terminal's is masked out
                    .children(crate::terminals::Terminals::cover())
                    .child(track(&self.rects, node))
                    .min_w(pt(MENU_MIN_W))
                    .p(pt(Space::XS))
                    .rounded(pt(Radius::CONTROL))
                    .border_1()
                    .border_color(p.edge)
                    .bg(p.surface)
                    .shadow_md()
                    .text_color(p.text)
                    .children(kids),
            )
        };
        let six = menu.react_at.filter(|_| menu.react).map(|(at, corner)| {
            let rows: Vec<AnyElement> = REACTIONS
                .iter()
                .enumerate()
                .map(|(i, &e)| {
                    let (m, id) = (menu.clone(), A_REACT_MENU + 1 + i as u64);
                    div()
                        .id(("post-react-item", i))
                        .debug_selector(move || format!("post-menu-{id}"))
                        .relative()
                        .child(track(&self.rects, id))
                        .px(pt(Space::S))
                        .py(pt(Space::XS))
                        .rounded(pt(Radius::CHIP))
                        .cursor_pointer()
                        .hover(|d| d.bg(alpha(p.accent, Fill::CHIP)))
                        .child(e)
                        .on_click(cx.listener(move |r, _, window, cx| r.post_menu_run(&m, Run::Reaction(e), window, cx)))
                        .into_any_element()
                })
                .collect();
            panel("post-react-menu", at, corner, A_REACT_MENU, rows)
        });
        Some(
            div()
                .id("post-menu-away")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|r, _, _, cx| {
                    r.post_menu = None;
                    cx.notify();
                }))
                .on_mouse_down(gpui::MouseButton::Right, cx.listener(|r, _, _, cx| {
                    r.post_menu = None;
                    cx.notify();
                }))
                .child(panel("post-menu", menu.at, Corner::TopLeft, A_POST_MENU, kids))
                .children(six)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::post_writes::tests::{Fixture, draw, emit, status, window};
    use gpui::VisualTestContext;
    use next_board::Board as _;
    use next_ui::a11y::Screen;
    use next_ui::accesskit::{ActionRequest, TreeId};

    /// VEL-211: each row's key is a keys.toml action's
    #[test]
    fn every_post_rows_key_names_an_action_in_keys_toml() {
        let keys = next_actions::Keys::builtin();
        let runs = [Run::React, Run::Reply, Run::Quote, Run::Follow, Run::OpenTask(String::new()), Run::LinkTask, Run::OpenAuthor(String::new()), Run::Pin(None), Run::Pin(Some(true)), Run::ShowInFinder, Run::CopyText, Run::CopyLink, Run::Edit, Run::Delete, Run::ShowInCall];
        for run in runs {
            let id = run.key_id().unwrap();
            assert!(keys.action(id).is_some(), "{run:?}: {id}");
        }
    }

    fn titles(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.title.as_str()).collect()
    }

    /// Someone else's post in a thread, as a right-click finds it: Swift's order, with none of the items it hasn't
    /// a reason for (no side thread, files, tables, chart, task; not yours).
    #[test]
    fn a_right_click_on_someone_elses_post_has_swifts_items_in_order() {
        let f = Facts {
            full: true,
            quote: true,
            author: Some("scene".into()),
            machine: Some(("machine_1".into(), "mac-m4".into())),
            pinned: Some(None),
            ..Default::default()
        };
        let items = items(&f);
        assert_eq!(
            titles(&items),
            ["React", "Reply in Thread", "Quote in Channel", "Link to Task…", "Open @scene", "Open mac-m4", "Pin", "Copy Text", "Copy Link"]
        );
        assert_eq!(items[3].run, Run::LinkTask);
        assert_eq!(items[4].run, Run::OpenAuthor("scene".into()));
        assert_eq!(items[5].run, Run::OpenMachine("machine_1".into()));
        assert_eq!(items[6].run, Run::Pin(Some(false)));
    }

    /// Your post with everything: its side thread to follow and pin with, its task, in your Needs you (a heading over
    /// Mark Complete and Dismiss), a file here, two tables and a chart; Edit… under a line, Delete in the alert's colour.
    #[test]
    fn your_post_with_everything_has_every_item_in_swifts_order() {
        let f = Facts {
            full: true,
            mine: true,
            has_side: true,
            following: Some(false),
            quote: true,
            tasks: vec![("task_12".into(), "VEL-12".into())],
            unlinkable: vec![("task_12".into(), "VEL-12".into())],
            author: Some("james".into()),
            pinned: Some(None),
            needs: true,
            local_file: true,
            tables: 2,
            chart: true,
            ..Default::default()
        };
        let items = items(&f);
        assert_eq!(
            titles(&items),
            [
                "React", "Reply in Thread", "Quote in Channel", "Follow Thread", "Open VEL-12", "Link to Task…", "Unlink VEL-12",
                "Open @james", "Pin",
                "Pin with Thread", "Mark Complete", "Dismiss", "Show in Finder", "Copy Text", "Copy Tables", "Copy Link",
                "Copy Data as CSV", "Edit…", "Delete"
            ]
        );
        let at = |t: &str| items.iter().find(|i| i.title == t).unwrap().clone();
        assert_eq!(at("Open VEL-12").run, Run::OpenTask("task_12".into()));
        assert_eq!(at("Unlink VEL-12").run, Run::Unlink("task_12".into(), "VEL-12".into()));
        assert_eq!(at("Pin with Thread").run, Run::Pin(Some(true)));
        assert_eq!((at("Mark Complete").heading, at("Mark Complete").run), (Some("Needs You"), Run::Needs { dismissed: false }));
        assert_eq!(at("Dismiss").run, Run::Needs { dismissed: true });
        assert!(at("Edit…").line && !at("Edit…").alert);
        assert!(at("Delete").alert);
        assert_eq!(items.iter().filter(|i| i.alert).count(), 1);
        // following already: Unfollow; one table: Copy Table
        let items = super::items(&Facts { following: Some(true), tables: 1, ..f.clone() });
        assert!(titles(&items).contains(&"Unfollow Thread") && titles(&items).contains(&"Copy Table"));
    }

    /// The ⋯'s menu has no Needs You (Swift's `full: false`); an archived thread's posts take no reactions, replies,
    /// quotes, edits or deletes, and keep the rest; pinned: Unpin, and with its side thread no Pin with Side Thread;
    /// pins not known yet: no pin items.
    #[test]
    fn the_more_menu_archived_threads_and_pins_leave_items_out() {
        let f = Facts { full: false, mine: true, needs: true, quote: true, pinned: Some(None), ..Default::default() };
        assert!(!titles(&items(&f)).contains(&"Mark Complete"), "the ⋯'s: no Needs You");
        let archived = items(&Facts { archived: true, ..f.clone() });
        assert_eq!(titles(&archived), ["Pin", "Copy Text", "Copy Link"]);
        let side = Facts { has_side: true, pinned: Some(Some(true)), ..f.clone() };
        let t = items(&side);
        assert!(titles(&t).contains(&"Unpin") && !titles(&t).contains(&"Pin with Thread") && !titles(&t).contains(&"Pin"));
        assert_eq!(items(&Facts { has_side: true, pinned: Some(Some(false)), ..f.clone() }).iter().filter(|i| i.run == Run::Pin(Some(true))).count(), 1);
        let unknown = items(&Facts { pinned: None, ..f.clone() });
        assert!(!unknown.iter().any(|i| matches!(i.run, Run::Pin(_))));
    }

    /// A side thread's reply: Reply, not Reply in Side Thread, no Quote in Thread (a side thread has no thread of its
    /// own to quote into), and no follow or side pin of its own.
    #[test]
    fn a_side_threads_reply_says_reply_and_has_no_quote_follow_or_side_pin() {
        let f = Facts { full: true, in_thread: Some("post_1".into()), has_side: true, following: Some(false), pinned: Some(None), ..Default::default() };
        let t = items(&f);
        assert_eq!(titles(&t)[..2], ["React", "Reply"]);
        assert!(!titles(&t).iter().any(|t| ["Quote in Channel", "Follow Thread", "Pin with Thread"].contains(t)));
    }

    fn req(action: A11yAction, n: u64) -> ActionRequest {
        ActionRequest { action, target_tree: TreeId::ROOT, target_node: NodeId(n), data: None }
    }

    fn menu(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> Option<PostMenu> {
        root.read_with(cx, |r, _| r.post_menu.clone())
    }

    /// The labels of the open menu's items in the accessibility tree, and of React's six once open.
    fn labels(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, of: u64) -> Vec<String> {
        let tree = root.read_with(cx, |r, cx| r.fragment(cx));
        let Some(m) = tree.nodes.iter().find(|(id, _)| id.0 == of).map(|(_, n)| n.clone()) else { return vec![] };
        assert_eq!(m.role(), Role::Menu);
        m.children().iter().filter_map(|c| tree.nodes.iter().find(|(id, _)| id == c)).map(|(_, n)| n.label().unwrap_or_default().to_string()).collect()
    }

    /// presses an item of the open menu by its words, through the accessibility tree, and draws the frame it runs in
    fn press(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, title: &str) {
        let ix = labels(root, cx, A_POST_MENU).iter().position(|l| l == title).unwrap_or_else(|| panic!("{title} in the menu"));
        assert!(root.update(cx, |r, cx| Screen::act(r, &req(A11yAction::Click, A_POST_MENU + 1 + ix as u64), cx)));
        draw(cx);
    }

    fn mine_post(fixture: &Fixture, thread: &str, root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> String {
        let mine = fixture.borrow_mut().reply(thread, "mine").unwrap().id;
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        mine
    }

    /// VEL-101: Show Menu on your drawn post opens Swift's menu over it, a Menu of MenuItems with the focus on the first;
    /// Edit… pressed puts the post in the reply box on the next frame, as a click would, and the menu leaves the tree.
    #[gpui::test]
    fn the_post_menu_has_swifts_items_in_the_accessibility_tree_and_they_press(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let mine = mine_post(&fixture, &thread, &root, cx);
        let ix = fixture.borrow().posts(&thread).iter().position(|p| p.id == mine).unwrap();
        let view = root.read_with(cx, |r, _| r.posts_view.clone()).unwrap();
        view.update(cx, |v, cx| v.select(Some(ix), cx));
        draw(cx);
        let base = view.read_with(cx, |v, _| v.ctx().seen.borrow().iter().find(|(_, i)| **i == ix).map(|(b, _)| *b)).expect("drawn");
        assert!(view.update(cx, |v, cx| v.act(&req(A11yAction::ShowContextMenu, base), cx)));
        draw(cx);
        assert_eq!(menu(&root, cx).map(|m| (m.post, m.mine)), Some((mine.clone(), true)));
        assert_eq!(
            labels(&root, cx, A_POST_MENU),
            ["React", "Reply in Thread", "Quote in Channel", "Link to Task…", "Open @james", "Pin", "Copy Text", "Copy Link", "Edit…", "Delete"]
        );
        assert_eq!(root.read_with(cx, |r, cx| r.fragment(cx)).focus, Some(NodeId(A_POST_MENU + 1)), "the focus on its first item");
        press(&root, cx, "Edit…");
        assert!(menu(&root, cx).is_none(), "closed");
        let reply = root.read_with(cx, |r, _| r.reply.clone());
        assert_eq!(reply.read_with(cx, |r, _| r.editing().map(|e| e.post.clone())), Some(mine));
        assert!(labels(&root, cx, A_POST_MENU).is_empty(), "gone from the tree");
    }

    /// React opens its six beside it (their own Menu, the focus on the first: Swift's React submenu); 👀 pressed puts
    /// your 👀 on the post. Esc closes the six first, then the menu.
    #[gpui::test]
    fn react_opens_its_six_and_one_pressed_reacts(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        let at = gpui::point(px(200.), px(150.));
        emit(&root, cx, next_posts::PostEvent::Menu { post: decision.clone(), at });
        press(&root, cx, "React");
        assert_eq!(menu(&root, cx).map(|m| m.react), Some(true), "still open, its six with it");
        assert_eq!(labels(&root, cx, A_REACT_MENU), ["React 👍", "React 👀", "React ✅", "React ❤️", "React 😂", "React 🔥"]);
        assert_eq!(root.read_with(cx, |r, cx| r.fragment(cx)).focus, Some(NodeId(A_REACT_MENU + 1)));
        let esc = gpui::Keystroke::parse("escape").unwrap();
        assert!(root.update(cx, |r, cx| r.post_menu_key(&esc, cx)));
        assert_eq!(menu(&root, cx).map(|m| m.react), Some(false), "Esc: the six closed, the menu still open");
        press(&root, cx, "React");
        assert!(root.update(cx, |r, cx| Screen::act(r, &req(A11yAction::Click, A_REACT_MENU + 2), cx)));
        draw(cx);
        assert!(menu(&root, cx).is_none());
        let me = next_board::pb::MemberRef { name: "james".into(), ..Default::default() };
        assert!(next_board::reactions::mine(&fixture.borrow().activity(&thread), &decision, "👀", &me), "your 👀 on it");
        emit(&root, cx, next_posts::PostEvent::Menu { post: decision.clone(), at });
        assert!(root.update(cx, |r, cx| r.post_menu_key(&esc, cx)));
        assert!(menu(&root, cx).is_none(), "Esc closed it");
    }

    /// React's six open beside its row, past the menu's right edge and level with it; where the window has no room on
    /// the right, past its left edge (loupe, VEL-116: they were drawn over the menu's first six rows).
    #[test]
    fn reacts_six_go_beside_its_row_and_to_the_left_at_the_windows_edge() {
        let row = gpui::Bounds::new(gpui::point(px(204.), px(154.)), gpui::size(px(152.), px(26.)));
        assert_eq!(react_place(row, px(160.), px(1280.)), (gpui::point(px(360.), px(150.)), Corner::TopLeft));
        assert_eq!(react_place(row, px(160.), px(500.)), (gpui::point(px(200.), px(150.)), Corner::TopRight));
    }

    /// In a drawn window: once React is open, its six are drawn beside the menu, not over it, with React's row in reach.
    #[gpui::test]
    fn reacts_six_are_drawn_beside_the_menu_not_over_it(cx: &mut gpui::TestAppContext) {
        let (root, cx, _fixture, _thread, decision) = window(cx);
        emit(&root, cx, next_posts::PostEvent::Menu { post: decision.clone(), at: gpui::point(px(200.), px(150.)) });
        draw(cx);
        press(&root, cx, "React");
        draw(cx);
        let (m, six, row) = root.read_with(cx, |r, _| {
            let rects = r.rects.borrow();
            (rects.get(&A_POST_MENU).copied(), rects.get(&A_REACT_MENU).copied(), rects.get(&(A_POST_MENU + 1)).copied())
        });
        let (m, six, row) = (m.expect("the menu drawn"), six.expect("the six drawn"), row.expect("React's row drawn"));
        assert!(six.origin.x >= m.origin.x + m.size.width - px(2.) || six.origin.x + six.size.width <= m.origin.x + px(2.), "beside the menu: {m:?} {six:?}");
        assert!((six.origin.y - (row.origin.y - px(4.))).abs() <= px(1.), "level with React: {row:?} {six:?}");
    }

    /// The ⋯ on a hovered post's corner (after its four quick reactions) opens that post's menu where it was clicked;
    /// before, it wasn't there.
    #[gpui::test]
    fn the_hovers_more_button_opens_the_posts_menu(cx: &mut gpui::TestAppContext) {
        let (root, cx, _, _, _) = window(cx);
        cx.simulate_resize(gpui::size(px(1400.), px(900.)));
        root.update(cx, |r, _| r.open_thread_by_id("ch_28818"));
        draw(cx);
        let posts = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the thread's posts");
        let (foot, newest) = posts.read_with(cx, |v, _| {
            let vp = v.list_viewport();
            (gpui::point(vp.center().x, vp.bottom() - px(12.)), v.posts().last().expect("posts").id.clone())
        });
        cx.simulate_mouse_move(foot, None, gpui::Modifiers::none());
        draw(cx);
        assert_eq!(posts.read_with(cx, |v, cx| v.hover_view().read(cx).row().map(|r| r.post.clone())), Some(newest.clone()));
        let at = cx.debug_bounds("hover-more").expect("the ⋯ on its corner").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        draw(cx);
        assert_eq!(menu(&root, cx).map(|m| m.post), Some(newest));
        assert_eq!(labels(&root, cx, A_POST_MENU).first().map(String::as_str), Some("React"));
    }

    /// A post in your Needs you: a right-click's menu has Needs You's Mark Complete and Dismiss; the hover's ⋯ (More)
    /// opens the menu without them, as Swift's `full: false`.
    #[gpui::test]
    fn needs_you_is_on_a_right_click_not_the_more_menu(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, _, _) = window(cx);
        let need = fixture.borrow().needs_items().first().cloned().expect("a post in Needs you");
        root.update(cx, |r, _| r.open_thread_by_id(&need.thread));
        draw(cx);
        let at = gpui::point(px(200.), px(150.));
        emit(&root, cx, next_posts::PostEvent::Menu { post: need.post.clone(), at });
        let all = labels(&root, cx, A_POST_MENU);
        assert!(all.contains(&"Mark Complete".to_string()) && all.contains(&"Dismiss".to_string()), "{all:?}");
        emit(&root, cx, next_posts::PostEvent::More { post: need.post.clone(), at });
        assert_eq!(menu(&root, cx).map(|m| m.post), Some(need.post.clone()), "the ⋯ opens its menu");
        assert!(!labels(&root, cx, A_POST_MENU).contains(&"Mark Complete".to_string()));
    }

    /// A reaction right-clicked: who put it there, each opening their profile; a decision's Other…: the reply box takes
    /// your own words as its answer, the keys in it.
    #[gpui::test]
    fn who_reacted_opens_their_profiles_and_other_answers_in_your_words(cx: &mut gpui::TestAppContext) {
        let (root, cx, _, _, decision) = window(cx);
        let at = gpui::point(px(200.), px(150.));
        emit(&root, cx, next_posts::PostEvent::Reactors { post: decision.clone(), at, who: vec!["velocity".into(), "cairn".into()] });
        assert_eq!(labels(&root, cx, A_POST_MENU), ["Open @velocity", "Open @cairn"]);
        let asked = cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                let m = r.post_menu.clone().unwrap();
                r.post_menu_run(&m, Run::OpenAuthor("cairn".into()), window, cx);
                r.refs_deferred.as_ref().map(|x| x.title.clone())
            })
        });
        assert_eq!(asked.as_deref(), Some("cairn"), "their profile asked for");
        emit(&root, cx, next_posts::PostEvent::Other { post: decision.clone() });
        draw(cx);
        let reply = root.read_with(cx, |r, _| r.reply.clone());
        assert_eq!(reply.read_with(cx, |r, _| r.editing().map(|e| (e.post.clone(), e.answer))), Some((decision, true)));
    }

    /// Another module's menu (dd-files' file tiles): its items drawn and in the tree as a post menu's, the one pressed
    /// run with the window on the next frame.
    #[gpui::test]
    fn another_modules_items_open_as_a_menu_and_run_when_pressed(cx: &mut gpui::TestAppContext) {
        let (root, cx, _, thread, decision) = window(cx);
        let at = gpui::point(px(200.), px(150.));
        root.update(cx, |r, cx| {
            let said = |words: &'static str| MenuCall::new(move |r: &mut Root, _, cx| {
                r.status = words.into();
                cx.notify();
            });
            let items = vec![item("Open File", Run::Call(said("opened"))), item("Copy Link", Run::Call(said("copied")))];
            r.open_items_menu(&thread, &decision, at, items, cx);
        });
        draw(cx);
        assert_eq!(labels(&root, cx, A_POST_MENU), ["Open File", "Copy Link"]);
        press(&root, cx, "Copy Link");
        assert_eq!(status(&root, cx), "copied");
        assert!(menu(&root, cx).is_none());
    }

    /// Copy Text, Copy Link: on the clipboard, the status line saying so (Swift's notices).
    #[gpui::test]
    fn copy_text_and_copy_link_copy_and_say_so(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let mine = mine_post(&fixture, &thread, &root, cx);
        let at = gpui::point(px(200.), px(150.));
        let clip = |cx: &mut VisualTestContext| cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
        emit(&root, cx, next_posts::PostEvent::Menu { post: mine.clone(), at });
        press(&root, cx, "Copy Link");
        assert_eq!(clip(cx), Some(crate::links::post(&thread, &mine, None)));
        assert_eq!(status(&root, cx), "Copied the post's link");
        emit(&root, cx, next_posts::PostEvent::Menu { post: mine.clone(), at });
        press(&root, cx, "Copy Text");
        assert_eq!(clip(cx).as_deref(), Some("mine"));
        assert_eq!(status(&root, cx), "Copied the post");
    }

    /// Pin from the menu pins the post (with Undo, as ⇧P); Unpin then takes it off.
    #[gpui::test]
    fn pin_and_unpin_from_the_menu(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let mine = mine_post(&fixture, &thread, &root, cx);
        let at = gpui::point(px(200.), px(150.));
        emit(&root, cx, next_posts::PostEvent::Menu { post: mine.clone(), at });
        press(&root, cx, "Pin");
        assert_eq!(fixture.borrow().pinned(&mine), Some(false), "pinned");
        emit(&root, cx, next_posts::PostEvent::Menu { post: mine.clone(), at });
        press(&root, cx, "Unpin");
        assert_eq!(fixture.borrow().pinned(&mine), None, "unpinned");
    }

    /// A right-click in a side thread's posts opens that post's menu (it went nowhere): on its root, Follow and Pin with
    /// Side Thread, no Quote in Thread; on a reply, Reply.
    #[gpui::test]
    fn a_right_click_in_a_side_thread_opens_its_menu(cx: &mut gpui::TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        fixture.borrow_mut().add_side(&thread, &decision, 2, "velocity", |i| format!("reply {i}"));
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        let t = thread.clone();
        let d = decision.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.open_side(&t, &d, None, super::super::panels::SidePlace::Inside, false, window, cx)));
        draw(cx);
        let side = root.read_with(cx, |r, _| r.panels.inside.values().next().map(|s| s.posts.clone())).expect("the side thread inside the panel");
        let ctx = side.read_with(cx, |v, _| v.ctx().clone());
        let reply = fixture.borrow().side_posts(&thread, &decision).last().map(|p| p.id.clone()).expect("a reply");
        let at = gpui::point(px(300.), px(150.));
        cx.update(|_, cx| ctx.emit(next_posts::PostEvent::Menu { post: decision.clone(), at }, cx));
        draw(cx);
        assert_eq!(menu(&root, cx).map(|m| (m.thread, m.post, m.side)), Some((thread.clone(), decision.clone(), Some(decision.clone()))));
        let on_root = labels(&root, cx, A_POST_MENU);
        assert!(on_root.contains(&"Follow Thread".to_string()) && on_root.contains(&"Pin with Thread".to_string()), "{on_root:?}");
        assert!(!on_root.contains(&"Quote in Channel".to_string()));
        cx.update(|_, cx| ctx.emit(next_posts::PostEvent::Menu { post: reply.clone(), at }, cx));
        draw(cx);
        let on_reply = labels(&root, cx, A_POST_MENU);
        assert_eq!(on_reply[..2], ["React".to_string(), "Reply".to_string()], "{on_reply:?}");
        assert!(on_reply.contains(&"Open @velocity".to_string()));
    }

    /// A right-click in a thread panel that isn't the window's opens its post's menu (it went nowhere), on that panel's
    /// thread, and the panel takes the keys, as a click on it does.
    #[gpui::test]
    fn a_right_click_in_another_thread_panel_opens_its_menu_there(cx: &mut gpui::TestAppContext) {
        let (root, cx, _, _, _) = window(cx);
        cx.update(|window, cx| window.focus(&root.read(cx).focus));
        cx.update(|window, cx| root.update(cx, |r, cx| r.run("panels.split_right", window, cx)));
        draw(cx);
        cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&gpui::Keystroke::parse("1").unwrap(), window, cx)));
        draw(cx);
        root.update(cx, |r, _| r.open_item(1));
        draw(cx);
        let (left, left_thread) = root.read_with(cx, |r, _| {
            let key = r.panels.tiles.leaves()[0].content.key().expect("the left panel");
            let Some(super::super::panels::Panel::Thread(Some(slot))) = r.panels.held.get(&key) else { panic!("the left panel has its own views") };
            (slot.posts_view.clone().expect("its posts"), slot.thread.clone().expect("its thread"))
        });
        let post = left.read_with(cx, |v, _| v.posts().last().map(|p| p.id.clone())).expect("a post");
        let ctx = left.read_with(cx, |v, _| v.ctx().clone());
        cx.update(|_, cx| ctx.emit(next_posts::PostEvent::Menu { post: post.clone(), at: gpui::point(px(100.), px(100.)) }, cx));
        draw(cx);
        draw(cx);
        assert_eq!(menu(&root, cx).map(|m| (m.thread, m.post)), Some((left_thread, post)));
        assert_eq!(root.read_with(cx, |r, _| r.posts_view().map(|v| v.entity_id())), Some(left.entity_id()), "the left panel is the window's");
    }
}
