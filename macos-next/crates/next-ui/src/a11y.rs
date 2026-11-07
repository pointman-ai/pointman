//! One accessibility tree per window, built from every screen's fragment, so agent-desktop can read and click
//! what's on screen. A screen implements `Screen` (its nodes, and what a click or set-value does), the window's
//! host adds it with `add_screen`, and the screen's render calls `request` so the tree is sent once the frame is
//! laid out (that is when the rects it tracked are known).
//!
//! Node ids are the screens' own: give each view a range (the app keeps 0 for the window itself, sidebar 100s,
//! thread list 2000s, posts 10000s; the example crate's are 50000s).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{App, Context, Entity, EntityId, FocusHandle, Global, Window, WindowId};
use gpui_a11y::A11y;
use gpui_a11y::accesskit::{ActionRequest, Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};

use crate::{Rects, arect};

pub struct Fragment {
    /// the screen's top node: a child of the window
    pub root: NodeId,
    pub nodes: Vec<(NodeId, Node)>,
    /// the node with the keyboard focus, if it's in this screen
    pub focus: Option<NodeId>,
}

pub trait Screen: Sized + 'static {
    /// where the screen's tracked elements ended up
    fn rects(&self) -> Rects;
    fn fragment(&self, cx: &App) -> Fragment;
    /// The node with GPUI's keyboard focus, when it's in this screen: its input when that has the focus, else the
    /// selected row or the screen's own top node while the screen has it. None: the focus isn't here. A fragment's
    /// own `focus` (state it keeps itself) wins over this.
    fn focus(&self, _window: &Window, _cx: &App) -> Option<NodeId> {
        None
    }
    /// The screen's inputs by node: a Focus (or set-value) on one of these nodes from outside gives its handle GPUI's
    /// focus, before the screen's `act` sees the request.
    fn focus_handles(&self, _cx: &App) -> Vec<(NodeId, FocusHandle)> {
        vec![]
    }
    /// A click, a set-value or a focus from outside, for `req.target_node`: true if this screen has that node.
    fn act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> bool;
}

struct Host {
    /// None for a host made by `attach_untethered`: it builds its tree but sends it nowhere
    a11y: Option<A11y>,
    label: String,
    /// each screen's entity, and how to read its nodes
    fragments: Vec<(EntityId, Box<dyn Fn(&App) -> Option<Fragment>>)>,
    /// each screen's focused node, as GPUI has it
    foci: Vec<(EntityId, Box<dyn Fn(&Window, &App) -> Option<NodeId>>)>,
    /// each screen's inputs, by node
    handles: Vec<(EntityId, Box<dyn Fn(&App) -> Vec<(NodeId, FocusHandle)>>)>,
    acts: Vec<(EntityId, Box<dyn Fn(&ActionRequest, &mut App) -> bool>)>,
    /// the screens on screen (set by the window's shell with `show_only`); None: every screen counts as shown
    shown: Option<HashSet<EntityId>>,
    /// the tree changed (a screen rendered, the shown set moved) since the last send
    dirty: bool,
    /// a send is waiting for the next frame
    pending: bool,
    /// what the last send saw of the window: size, active, focused handle
    seen: Option<(gpui::Size<gpui::Pixels>, bool, Option<FocusHandle>)>,
}

impl Host {
    fn is_shown(&self, id: EntityId) -> bool {
        self.shown.as_ref().is_none_or(|s| s.contains(&id))
    }
}

/// Every window's host, by window; `last` is the one attached most recently, which `add_screen` adds to.
#[derive(Default)]
struct Hosts {
    by_window: HashMap<WindowId, Rc<RefCell<Host>>>,
    last: Option<WindowId>,
}
impl Global for Hosts {}

fn host_of(cx: &App, window: WindowId) -> Option<Rc<RefCell<Host>>> {
    cx.try_global::<Hosts>().and_then(|h| h.by_window.get(&window).cloned())
}

/// Attaches the tree to this window: once, from the window's open callback, which then calls `add_screen` for each of
/// its screens. Every window has a host of its own, so a second window (Settings) doesn't take the first one's tree.
/// `label` names the window.
pub fn attach(window: &mut Window, cx: &mut App, label: &str) {
    if std::env::var("POINTMAN_NEXT_A11Y").is_ok_and(|v| v == "0") {
        return;
    }
    let (a11y, rx) = A11y::attach(window);
    start(window, cx, label, Some(a11y), rx);
}

/// A window's host with no accessibility connection: it builds the same tree (see `nodes`) and sends it nowhere.
/// For tests, where there is no real window to attach to.
pub fn attach_untethered(window: &mut Window, cx: &mut App, label: &str) {
    let (_, rx) = std::sync::mpsc::channel();
    start(window, cx, label, None, rx);
}

fn start(window: &mut Window, cx: &mut App, label: &str, a11y: Option<A11y>, rx: std::sync::mpsc::Receiver<ActionRequest>) {
    let host = Rc::new(RefCell::new(Host { a11y, label: label.to_string(), fragments: vec![], foci: vec![], handles: vec![], acts: vec![], shown: None, dirty: true, pending: false, seen: None }));
    let id = window.window_handle().window_id();
    if cx.try_global::<Hosts>().is_none() {
        cx.set_global(Hosts::default());
    }
    let hosts = cx.global_mut::<Hosts>();
    hosts.by_window.insert(id, host.clone());
    hosts.last = Some(id);
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(std::time::Duration::from_millis(20)).await;
            while let Ok(req) = rx.try_recv() {
                let ok = cx.update(|cx| dispatch(cx, &host, &req, |cx, hd| { let _ = handle.update(cx, |_, window, _| window.focus(&hd)); }));
                if ok.is_err() {
                    return;
                }
            }
        }
    })
    .detach();
}

/// Runs one request from outside: focus first (`focus` gives the input its handle), then the screens' `act`.
fn dispatch(cx: &mut App, host: &Rc<RefCell<Host>>, req: &ActionRequest, focus: impl FnOnce(&mut App, FocusHandle)) {
    if let Some(handle) = focus_target(cx, host, req) {
        focus(cx, handle);
    }
    let acts = std::mem::take(&mut host.borrow_mut().acts);
    for (e, a) in &acts {
        if host.borrow().is_shown(*e) && a(req, cx) {
            break;
        }
    }
    host.borrow_mut().acts.splice(0..0, acts);
}

/// Handles `req` as if assistive tech had sent it to this window, at once instead of from the queue: for tests (called
/// from inside the window's update, where the queue's own path, which updates the window, can't run).
pub fn perform(cx: &mut App, window: &mut Window, req: ActionRequest) {
    if let Some(host) = host_of(cx, window.window_handle().window_id()) {
        dispatch(cx, &host, &req, |_, handle| window.focus(&handle));
    }
}

/// The input a Focus, or a set-value, from outside is for: its handle.
fn focus_target(cx: &App, host: &Rc<RefCell<Host>>, req: &ActionRequest) -> Option<FocusHandle> {
    if !matches!(req.action, gpui_a11y::accesskit::Action::Focus | gpui_a11y::accesskit::Action::SetValue) {
        return None;
    }
    let h = host.borrow();
    h.handles
        .iter()
        .filter(|(e, _)| h.is_shown(*e))
        .find_map(|(_, f)| f(cx).into_iter().find(|(n, _)| *n == req.target_node).map(|(_, hd)| hd))
}

/// Adds a screen's nodes to the tree of the window attached last (call it right after `attach`, in the same open
/// callback). Does nothing where no tree is attached.
pub fn add_screen<V: Screen>(cx: &mut App, screen: &Entity<V>) {
    let Some(host) = cx.try_global::<Hosts>().and_then(|h| h.last.and_then(|w| h.by_window.get(&w).cloned())) else { return };
    add_to(&host, screen);
}

/// Adds a screen's nodes to a given window's tree: for a screen made after the window opened (a view the window
/// shows later). `window` is `window.window_handle().window_id()`.
pub fn add_screen_for<V: Screen>(cx: &mut App, window: WindowId, screen: &Entity<V>) {
    if let Some(host) = host_of(cx, window) {
        add_to(&host, screen);
    }
}

fn add_to<V: Screen>(host: &Rc<RefCell<Host>>, screen: &Entity<V>) {
    let weak = screen.downgrade();
    let mut h = host.borrow_mut();
    let w = weak.clone();
    let id = screen.entity_id();
    h.fragments.push((id, Box::new(move |cx| w.upgrade().map(|e| e.read(cx).fragment(cx)))));
    let w = weak.clone();
    h.foci.push((id, Box::new(move |window, cx| w.upgrade().and_then(|e| e.read(cx).focus(window, cx)))));
    let w = weak.clone();
    h.handles.push((id, Box::new(move |cx| w.upgrade().map(|e| e.read(cx).focus_handles(cx)).unwrap_or_default())));
    h.acts.push((id, Box::new(move |req, cx| weak.update(cx, |v, cx| v.act(req, cx)).unwrap_or(false))));
}

/// Says which screens are on screen in this window: the rest leave the tree (and can't be acted on), because a view
/// that isn't shown has no nodes. The window's shell calls it every render, with the entity of each screen it draws.
pub fn show_only(cx: &App, window: WindowId, screens: &[EntityId]) {
    if let Some(host) = host_of(cx, window) {
        let now: HashSet<EntityId> = screens.iter().copied().collect();
        let mut h = host.borrow_mut();
        if h.shown.as_ref() != Some(&now) {
            h.dirty = true;
        }
        h.shown = Some(now);
    }
}

/// The nodes the window's tree would be sent with now (what `request` sends), for tests.
pub fn nodes(cx: &App, window: WindowId) -> Vec<(NodeId, Node)> {
    let Some(host) = host_of(cx, window) else { return vec![] };
    let h = host.borrow();
    build(&h, cx, gpui::size(gpui::px(0.), gpui::px(0.)), None).0
}

/// The node the window's tree would send as focused now (what `request` sends), for tests: the window's own top
/// node (0) when no screen has the focus.
pub fn focused(cx: &App, window: &Window) -> NodeId {
    let Some(host) = host_of(cx, window.window_handle().window_id()) else { return NodeId(0) };
    let h = host.borrow();
    build(&h, cx, gpui::size(gpui::px(0.), gpui::px(0.)), Some(window)).1
}

/// Sends the tree once this frame is laid out. A screen calls it at the end of its render: a screen renders only when
/// its view changed (a notify), so that is the dirty flag.
pub fn request<V: 'static>(window: &mut Window, cx: &mut Context<V>) {
    let Some(host) = host_of(cx, window.window_handle().window_id()) else { return };
    host.borrow_mut().dirty = true;
    schedule(&host, window);
}

/// For the window's shell, which renders on every frame: sends the tree only if something changed since the last send
/// (a screen rendered, the shown screens moved, or the window's size, activity or focus did).
pub fn request_if_changed<V: 'static>(window: &mut Window, cx: &mut Context<V>) {
    let Some(host) = host_of(cx, window.window_handle().window_id()) else { return };
    let now = (window.bounds().size, window.is_window_active(), window.focused(cx));
    {
        let mut h = host.borrow_mut();
        if h.seen.as_ref() != Some(&now) {
            h.dirty = true;
        }
    }
    schedule(&host, window);
}

fn schedule(host: &Rc<RefCell<Host>>, window: &mut Window) {
    {
        let mut h = host.borrow_mut();
        if !h.dirty || h.pending {
            return;
        }
        h.pending = true;
    }
    let host = host.clone();
    window.on_next_frame(move |window, cx| send(&host, window, cx));
}

fn send(host: &Rc<RefCell<Host>>, window: &mut Window, cx: &mut App) {
    let mut h = host.borrow_mut();
    h.pending = false;
    h.dirty = false;
    h.seen = Some((window.bounds().size, window.is_window_active(), window.focused(cx)));
    let h = &*h;
    let Some(a11y) = &h.a11y else { return };
    a11y.set_window_focused(window.is_window_active());
    let (nodes, focus) = build(h, cx, window.bounds().size, Some(window));
    a11y.update(TreeUpdate { nodes, tree: Some(TreeInfo::new(NodeId(0))), tree_id: TreeId::ROOT, focus });
}

fn build(h: &Host, cx: &App, size: gpui::Size<gpui::Pixels>, window: Option<&Window>) -> (Vec<(NodeId, Node)>, NodeId) {
    let mut nodes = vec![];
    let mut roots = vec![];
    let mut focus = NodeId(0);
    for (e, f) in &h.fragments {
        if !h.is_shown(*e) {
            continue;
        }
        if let Some(f) = f(cx) {
            roots.push(f.root);
            let has = |id: NodeId, nodes: &[(NodeId, Node)]| nodes.iter().any(|(n, _)| *n == id);
            let own = f.focus.or_else(|| {
                let w = window?;
                let (_, of) = h.foci.iter().find(|(id, _)| id == e)?;
                of(w, cx)
            });
            nodes.extend(f.nodes);
            if let Some(id) = own
                && has(id, &nodes)
            {
                focus = id;
            }
        }
    }
    let mut root = Node::new(Role::Window);
    root.set_label(h.label.clone());
    root.set_bounds(arect(gpui::Bounds { origin: gpui::point(gpui::px(0.), gpui::px(0.)), size }));
    root.set_children(roots);
    nodes.push((NodeId(0), root));
    (nodes, focus)
}
