//! One accessibility tree per window, built from every screen's fragment, so agent-desktop can read and click
//! what's on screen. A screen implements `Screen` (its nodes, and what a click or set-value does), the window's
//! host adds it with `add_screen`, and the screen's render calls `request` so the tree is sent once the frame is
//! laid out (that is when the rects it tracked are known).
//!
//! Node ids are the screens' own: give each view a range (the app keeps 0 for the window itself, sidebar 100s,
//! thread list 2000s, posts 10000s; the example crate's are 50000s). Two screens of one kind in one window (two
//! thread panels' posts) each get a scope (`set_scope`): the tree has their ids at `k * SCOPE` up, and a request for
//! one reaches its screen with the screen's own id.
//!
//! The tree always has a focused node below the window while a screen is shown: the node a screen says has GPUI's focus,
//! else the node of a shown screen's input that holds it, else the window's root view (the shell's top node). macOS's
//! adapter answers AXFocusedUIElement with nothing for the window's own node, and agent-desktop's headless `press` then
//! has no focused element to deliver keys to.
//!
//! While nothing reads the tree (until VoiceOver, agent-desktop or an AT-SPI client asks for it; on Linux, while AT-SPI
//! is off) no frame builds it: it's built once the window settles, `IDLE` after the last change, and kept for a reader
//! to come. So a scroll builds nothing while it lasts, and a reader's first query gets the whole tree (at most `IDLE`
//! old), with a fresh one from the host's next poll (20 ms), whether the window draws or not.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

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
    /// own `focus` (state it keeps itself) wins over this. A shell that hands its keys to a screen it hosts may name
    /// that screen's node, by its id in the tree: a claim counts once every shown screen's nodes are in.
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
    /// Nothing reads the tree and it changed: when it's built and kept for a reader (`IDLE` after the last change, by
    /// the executor's clock). None: nothing to keep.
    idle: Option<Instant>,
    /// what the last send saw of the window: size, active, focused handle
    seen: Option<(gpui::Size<gpui::Pixels>, bool, Option<FocusHandle>)>,
    /// each scoped screen's scope (`set_scope`): its ids in the tree are its own plus `k * SCOPE`
    scopes: HashMap<EntityId, u64>,
    /// the window's shell (the screen that calls `request_if_changed`: its root view), whose top node has the focus
    /// when nothing else does
    shell: Option<EntityId>,
}

impl Host {
    /// Nothing reads the tree: its adapter hasn't been asked for it (or, on Linux, was let go), so a send builds
    /// nothing. A host with no adapter (`attach_untethered`) builds only when asked (`nodes`, `tree_update`).
    fn unread(&self) -> bool {
        self.a11y.as_ref().is_some_and(|a| !a.is_active())
    }

    fn is_shown(&self, id: EntityId) -> bool {
        self.shown.as_ref().is_none_or(|s| s.contains(&id))
    }

    fn scope_of(&self, id: EntityId) -> u64 {
        self.scopes.get(&id).copied().unwrap_or(0)
    }
}

/// A scope's size: a screen in scope `k` has its node `n` in the tree as `k * SCOPE + n`. Screens' own ids stay under it.
pub const SCOPE: u64 = 1_000_000_000;

/// A node id as the tree has it, for a screen in scope `k`.
pub fn scoped(k: u64, id: NodeId) -> NodeId {
    NodeId(k * SCOPE + id.0)
}

/// A fragment's ids moved into scope `k`: its nodes, their children, its top node and its focus.
fn shift(f: Fragment, k: u64) -> Fragment {
    if k == 0 {
        return f;
    }
    let nodes = f
        .nodes
        .into_iter()
        .map(|(id, mut n)| {
            let kids: Vec<NodeId> = n.children().iter().map(|c| scoped(k, *c)).collect();
            if !kids.is_empty() {
                n.set_children(kids);
            }
            (scoped(k, id), n)
        })
        .collect();
    Fragment { root: scoped(k, f.root), nodes, focus: f.focus.map(|id| scoped(k, id)) }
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

/// A window's host on gpui-a11y's detached A11y, which has no adapter: it sends as `attach`'s does, so until a reader
/// asks (`ask`) no frame builds the tree, only the host's poll once the window settles. For tests and benches on GPUI's
/// test platform, whose windows have no adapter.
pub fn attach_detached(window: &mut Window, cx: &mut App, label: &str) {
    let (a11y, rx) = A11y::detached();
    start(window, cx, label, Some(a11y), rx);
}

/// A reader asking for a detached host's tree (`attach_detached`), as VoiceOver's first query does: what it got, the
/// tree kept at idle, or None for the placeholder if none was kept yet. The host sends a fresh tree from its next poll.
pub fn ask(cx: &App, window: WindowId) -> Option<TreeUpdate> {
    host_of(cx, window)?.borrow().a11y.as_ref()?.ask()
}

/// Runs the send a `request` put on the next frame, now: for tests and benches on GPUI's test platform, which draws no
/// frames (its windows never run their next-frame callbacks).
pub fn flush(window: &mut Window, cx: &mut App) {
    let Some(host) = host_of(cx, window.window_handle().window_id()) else { return };
    if host.borrow().pending {
        send(&host, window, cx);
    }
}

fn start(window: &mut Window, cx: &mut App, label: &str, a11y: Option<A11y>, rx: std::sync::mpsc::Receiver<ActionRequest>) {
    let host = Rc::new(RefCell::new(Host {
        a11y,
        label: label.to_string(),
        fragments: vec![],
        foci: vec![],
        handles: vec![],
        acts: vec![],
        shown: None,
        dirty: true,
        pending: false,
        idle: None,
        seen: None,
        scopes: HashMap::new(),
        shell: None,
    }));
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
            // A reader just asked for the tree (its first query, or AT-SPI coming on): it has the tree kept at idle, or
            // the placeholder, so a fresh one goes now, not on the next frame: a window that's hidden draws none. Or
            // nothing reads it and the window has settled: build it and keep it for a reader.
            let now = cx.background_executor().now();
            let (asked, due) = {
                let mut h = host.borrow_mut();
                let asked = h.a11y.as_ref().is_some_and(A11y::take_asked);
                // nothing kept for a reader (Linux: AT-SPI let go, and the adapter forgot the tree): keep one once the
                // window settles
                if h.unread() && h.idle.is_none() && !h.a11y.as_ref().is_some_and(A11y::has_tree) {
                    h.dirty = true;
                    h.idle = Some(now + IDLE);
                }
                (asked, h.idle.is_some_and(|t| now >= t))
            };
            if asked || due {
                let ok = cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, cx| if asked { send(&host, window, cx) } else { keep(&host, window, cx) });
                });
                if ok.is_err() {
                    return;
                }
            }
        }
    })
    .detach();
}

/// Runs one request from outside: focus first (`focus` gives the input its handle), then the screens' `act`. A request
/// for a node in scope `k` goes only to the screens in that scope, with their own id.
fn dispatch(cx: &mut App, host: &Rc<RefCell<Host>>, req: &ActionRequest, focus: impl FnOnce(&mut App, FocusHandle)) {
    if let Some(handle) = focus_target(cx, host, req) {
        focus(cx, handle);
    }
    let k = req.target_node.0 / SCOPE;
    let own = ActionRequest { target_node: NodeId(req.target_node.0 % SCOPE), ..req.clone() };
    let acts = std::mem::take(&mut host.borrow_mut().acts);
    for (e, a) in &acts {
        let here = {
            let h = host.borrow();
            h.is_shown(*e) && h.scope_of(*e) == k
        };
        if here && a(&own, cx) {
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
        .find_map(|(e, f)| f(cx).into_iter().find(|(n, _)| scoped(h.scope_of(*e), *n) == req.target_node).map(|(_, hd)| hd))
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

/// Puts a screen's nodes in scope `k` of this window's tree (`k * SCOPE` up), or back at its own ids (`k` = 0): for a
/// second screen of a kind already shown, whose own ids would be the first one's. The window's shell sets it each
/// render, as it calls `show_only`.
pub fn set_scope(cx: &App, window: WindowId, screen: EntityId, k: u64) {
    if let Some(host) = host_of(cx, window) {
        let mut h = host.borrow_mut();
        let before = h.scopes.get(&screen).copied();
        if k == 0 {
            h.scopes.remove(&screen);
        } else {
            h.scopes.insert(screen, k);
        }
        if before != h.scopes.get(&screen).copied() {
            h.dirty = true;
        }
    }
}

/// The nodes the window's tree would be sent with now (what `request` sends), for tests.
pub fn nodes(cx: &App, window: WindowId) -> Vec<(NodeId, Node)> {
    let Some(host) = host_of(cx, window) else { return vec![] };
    let h = host.borrow();
    build(&h, cx, gpui::size(gpui::px(0.), gpui::px(0.)), None).0
}

/// The update the window's tree would be sent with now (what `request` sends), for tests that hand it to macOS's
/// adapter's consumer, as the app's window does.
pub fn tree_update(cx: &App, window: &Window) -> TreeUpdate {
    let Some(host) = host_of(cx, window.window_handle().window_id()) else {
        return TreeUpdate { nodes: vec![(NodeId(0), Node::new(Role::Window))], tree: Some(TreeInfo::new(NodeId(0))), tree_id: TreeId::ROOT, focus: NodeId(0) };
    };
    let h = host.borrow();
    update_of(&h, cx, window)
}

/// The node the window's tree would send as focused now (what `request` sends), for tests. Never the window's own
/// node (0) while a screen is shown.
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
    schedule(&host, window, cx.background_executor().now());
}

/// For the window's shell, which renders on every frame: sends the tree only if something changed since the last send
/// (a screen rendered, the shown screens moved, or the window's size, activity or focus did).
pub fn request_if_changed<V: 'static>(window: &mut Window, cx: &mut Context<V>) {
    let Some(host) = host_of(cx, window.window_handle().window_id()) else { return };
    let now = (window.bounds().size, window.is_window_active(), window.focused(cx));
    {
        let mut h = host.borrow_mut();
        h.shell = Some(cx.entity_id());
        // POINTMAN_NEXT_A11Y_EVERY=1: the tree on every frame while a reader reads it, as before round 3 (for A/B)
        static EVERY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let every = *EVERY.get_or_init(|| std::env::var("POINTMAN_NEXT_A11Y_EVERY").is_ok_and(|v| v == "1"));
        if every || h.seen.as_ref() != Some(&now) {
            h.dirty = true;
        }
    }
    schedule(&host, window, cx.background_executor().now());
}

/// How long the tree waits, while nothing reads it, after the last change before it's built and kept for a reader:
/// longer than a frame, so a scroll or an animation builds nothing until it stops.
pub const IDLE: Duration = Duration::from_millis(150);

fn schedule(host: &Rc<RefCell<Host>>, window: &mut Window, now: Instant) {
    {
        let mut h = host.borrow_mut();
        if !h.dirty || h.pending {
            return;
        }
        // nothing reads the tree: no send on the frame; it's built and kept once the window settles (`IDLE` from now)
        if h.unread() {
            h.idle = Some(now + IDLE);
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
    // the reader let go after this send was put on the frame (Linux): nothing to build, and it stays dirty
    if h.unread() {
        return;
    }
    give(&mut h, window, cx);
}

/// The idle build, from the host's poll once `idle` has passed: nothing reads the tree, and it hasn't changed for
/// `IDLE`. Built and handed to the adapter, which keeps it for a reader's first query. (Read by now: frames send it.)
fn keep(host: &Rc<RefCell<Host>>, window: &mut Window, cx: &mut App) {
    let mut h = host.borrow_mut();
    h.idle = None;
    if h.dirty && h.unread() {
        give(&mut h, window, cx);
    }
}

/// Builds the tree and hands it to the adapter: sent to a reader, or kept for one to come.
fn give(h: &mut Host, window: &Window, cx: &App) {
    let _s = gpui::frame_stats::span("a11y: tree build + send");
    h.dirty = false;
    h.idle = None;
    h.seen = Some((window.bounds().size, window.is_window_active(), window.focused(cx)));
    let h = &*h;
    let Some(a11y) = &h.a11y else { return };
    a11y.set_window_focused(window.is_window_active());
    let u = update_of(h, cx, window);
    let _u = gpui::frame_stats::span("a11y: update handed to AppKit bridge");
    a11y.update(u);
}

/// The tree as `send` hands it to the adapter: every shown screen's nodes under the window's, and the focused node.
fn update_of(h: &Host, cx: &App, window: &Window) -> TreeUpdate {
    let _b = gpui::frame_stats::span("a11y: tree build (fragments)");
    let (nodes, focus) = build(h, cx, window.bounds().size, Some(window));
    TreeUpdate { nodes, tree: Some(TreeInfo::new(NodeId(0))), tree_id: TreeId::ROOT, focus }
}

fn build(h: &Host, cx: &App, size: gpui::Size<gpui::Pixels>, window: Option<&Window>) -> (Vec<(NodeId, Node)>, NodeId) {
    let mut nodes = vec![];
    let mut roots = vec![];
    // each shown screen's top node, and the nodes screens say have the focus, both in the order the screens were added
    let mut tops = vec![];
    let mut claims = vec![];
    for (e, f) in &h.fragments {
        if !h.is_shown(*e) {
            continue;
        }
        if let Some(f) = f(cx) {
            let k = h.scope_of(*e);
            let f = shift(f, k);
            roots.push(f.root);
            tops.push((*e, f.root));
            let own = f.focus.or_else(|| {
                let w = window?;
                let (_, of) = h.foci.iter().find(|(id, _)| id == e)?;
                of(w, cx).map(|id| scoped(k, id))
            });
            claims.extend(own);
            nodes.extend(f.nodes);
        }
    }
    let mut nodes = hung(nodes, &roots);
    let has = |id: NodeId| nodes.iter().any(|(n, _)| *n == id);
    // the last claim whose node is in the tree, else the input GPUI's focus is in, else the window's root view
    let focus = claims
        .iter()
        .rev()
        .copied()
        .find(|id| has(*id))
        .or_else(|| window.and_then(|w| holder(h, cx, w).filter(|id| has(*id))))
        .or_else(|| h.shell.and_then(|s| tops.iter().find(|(e, _)| *e == s)).or(tops.first()).map(|(_, id)| *id))
        .unwrap_or(NodeId(0));
    let mut root = Node::new(Role::Window);
    root.set_label(h.label.clone());
    root.set_bounds(arect(gpui::Bounds { origin: gpui::point(gpui::px(0.), gpui::px(0.)), size }));
    root.set_children(roots);
    nodes.push((NodeId(0), root));
    (nodes, focus)
}

/// The nodes that hang from the screens' top nodes, each once. macOS's adapter (accesskit_consumer) panics, and the app
/// aborts, on an update with a node it already has that changed but that no node lists as a child (the sidebar's, as
/// ⌘B hid it), or with a node it hasn't had sent twice.
fn hung(nodes: Vec<(NodeId, Node)>, roots: &[NodeId]) -> Vec<(NodeId, Node)> {
    let mut at: HashMap<NodeId, usize> = HashMap::with_capacity(nodes.len());
    for (i, (id, _)) in nodes.iter().enumerate() {
        at.entry(*id).or_insert(i);
    }
    let mut keep = vec![false; nodes.len()];
    let mut stack: Vec<NodeId> = roots.to_vec();
    while let Some(id) = stack.pop() {
        let Some(&i) = at.get(&id) else { continue };
        if std::mem::replace(&mut keep[i], true) {
            continue;
        }
        stack.extend(nodes[i].1.children().iter().copied());
    }
    if keep.iter().all(|k| *k) {
        return nodes;
    }
    nodes.into_iter().zip(keep).filter_map(|(n, k)| k.then_some(n)).collect()
}

/// The node of a shown screen's input (`focus_handles`) that has GPUI's focus, or failing that, holds it.
fn holder(h: &Host, cx: &App, window: &Window) -> Option<NodeId> {
    let handles: Vec<(NodeId, FocusHandle)> = h
        .handles
        .iter()
        .filter(|(e, _)| h.is_shown(*e))
        .flat_map(|(e, f)| f(cx).into_iter().map(|(n, hd)| (scoped(h.scope_of(*e), n), hd)))
        .collect();
    handles
        .iter()
        .find(|(_, hd)| hd.is_focused(window))
        .or_else(|| handles.iter().find(|(_, hd)| hd.contains_focused(window, cx)))
        .map(|(n, _)| *n)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui::{Render, TestAppContext, prelude::*};
    use gpui_a11y::accesskit::Action;

    use super::*;

    /// a screen with two nodes, 7 (its list) and 8 (a row), and the last id a request reached it with
    struct Rows {
        name: &'static str,
        got: Rc<Cell<u64>>,
    }

    impl Render for Rows {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::Empty
        }
    }

    impl Screen for Rows {
        fn rects(&self) -> Rects {
            Rects::default()
        }
        fn fragment(&self, _: &App) -> Fragment {
            let mut row = Node::new(Role::ListItem);
            row.set_label(format!("{} row", self.name));
            let mut list = Node::new(Role::List);
            list.set_label(self.name);
            list.set_children(vec![NodeId(8)]);
            Fragment { root: NodeId(7), nodes: vec![(NodeId(8), row), (NodeId(7), list)], focus: Some(NodeId(8)) }
        }
        fn act(&mut self, req: &ActionRequest, _: &mut Context<Self>) -> bool {
            if req.target_node.0 == 8 {
                self.got.set(8);
                return true;
            }
            false
        }
    }

    #[gpui::test]
    fn two_screens_of_a_kind_each_in_a_scope(cx: &mut TestAppContext) {
        let (west_got, east_got) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (wg, eg) = (west_got.clone(), east_got.clone());
        let (west, cx) = cx.add_window_view(move |window, cx| {
            attach_untethered(window, cx, "Two");
            Rows { name: "West", got: wg }
        });
        let east = cx.update(|_, cx| cx.new(|_| Rows { name: "East", got: eg }));
        let window = cx.update(|window, _| window.window_handle().window_id());
        cx.update(|_, cx| {
            add_screen(cx, &west);
            add_screen(cx, &east);
            set_scope(cx, window, east.entity_id(), 3);
        });
        let nodes = cx.update(|_, cx| super::nodes(cx, window));
        let label = |id: u64| nodes.iter().find(|(n, _)| n.0 == id).and_then(|(_, n)| n.label().map(str::to_string));
        assert_eq!(label(7).as_deref(), Some("West"), "the unscoped one at its own ids");
        assert_eq!(label(3 * SCOPE + 7).as_deref(), Some("East"), "the scoped one at k * SCOPE up");
        assert_eq!(label(3 * SCOPE + 8).as_deref(), Some("East row"));
        let east_list = nodes.iter().find(|(n, _)| n.0 == 3 * SCOPE + 7).unwrap();
        assert_eq!(east_list.1.children(), [NodeId(3 * SCOPE + 8)], "its children moved with it");
        let window_kids = nodes.iter().find(|(n, _)| n.0 == 0).unwrap().1.children().to_vec();
        assert_eq!(window_kids, [NodeId(7), NodeId(3 * SCOPE + 7)], "both under the window");

        // a click on the scoped row reaches East with its own id, and not West
        let click = |id: u64| ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: NodeId(id), data: None };
        cx.update(|window, cx| perform(cx, window, click(3 * SCOPE + 8)));
        assert_eq!((west_got.get(), east_got.get()), (0, 8));
        cx.update(|window, cx| perform(cx, window, click(8)));
        assert_eq!(west_got.get(), 8, "the unscoped id is West's");

        // back to its own ids
        cx.update(|_, cx| set_scope(cx, window, east.entity_id(), 0));
        let nodes = cx.update(|_, cx| super::nodes(cx, window));
        assert!(!nodes.iter().any(|(n, _)| n.0 >= SCOPE), "no scoped ids left");
    }

    /// a window's shell: its top node 30, and it calls `request_if_changed` as it renders, as the app's root view does
    struct Shell;

    impl Render for Shell {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            request_if_changed(window, cx);
            gpui::Empty
        }
    }

    impl Screen for Shell {
        fn rects(&self) -> Rects {
            Rects::default()
        }
        fn fragment(&self, _: &App) -> Fragment {
            let mut n = Node::new(Role::Group);
            n.set_label("Shell");
            Fragment { root: NodeId(30), nodes: vec![(NodeId(30), n)], focus: None }
        }
        fn act(&mut self, _: &ActionRequest, _: &mut Context<Self>) -> bool {
            false
        }
    }

    /// a screen with one input (node 21 in its group 20) that names it in `focus_handles` but never says it has the focus
    struct Field {
        handle: FocusHandle,
    }

    impl Render for Field {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::Empty
        }
    }

    impl Screen for Field {
        fn rects(&self) -> Rects {
            Rects::default()
        }
        fn fragment(&self, _: &App) -> Fragment {
            let mut input = Node::new(Role::TextInput);
            input.set_label("Field");
            let mut group = Node::new(Role::Group);
            group.set_children(vec![NodeId(21)]);
            Fragment { root: NodeId(20), nodes: vec![(NodeId(21), input), (NodeId(20), group)], focus: None }
        }
        fn focus_handles(&self, _: &App) -> Vec<(NodeId, FocusHandle)> {
            vec![(NodeId(21), self.handle.clone())]
        }
        fn act(&mut self, _: &ActionRequest, _: &mut Context<Self>) -> bool {
            false
        }
    }

    /// a screen whose top node 40 lists its part 41 only while it's shown but sends 41 either way, named for which (as
    /// Root sent its sidebar while ⌘B hid it), and that can send a new node, 42, twice
    struct Hiding {
        shown: Rc<Cell<bool>>,
        twice: Rc<Cell<bool>>,
    }

    impl Render for Hiding {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::Empty
        }
    }

    impl Screen for Hiding {
        fn rects(&self) -> Rects {
            Rects::default()
        }
        fn fragment(&self, _: &App) -> Fragment {
            let shown = self.shown.get();
            let mut part = Node::new(Role::List);
            part.set_label(if shown { "Part" } else { "Part, hidden" });
            let mut top = Node::new(Role::Group);
            let mut kids = if shown { vec![NodeId(41)] } else { vec![] };
            let mut nodes = vec![(NodeId(41), part)];
            if self.twice.get() {
                kids.push(NodeId(42));
                nodes.push((NodeId(42), Node::new(Role::Button)));
                nodes.push((NodeId(42), Node::new(Role::Button)));
            }
            top.set_children(kids);
            nodes.push((NodeId(40), top));
            Fragment { root: NodeId(40), nodes, focus: None }
        }
        fn act(&mut self, _: &ActionRequest, _: &mut Context<Self>) -> bool {
            false
        }
    }

    /// a screen that counts its fragments (nodes 7 and 8, the row with the focus), and asks for a send each render
    struct Counted {
        built: Rc<Cell<usize>>,
    }

    impl Render for Counted {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            request(window, cx);
            gpui::Empty
        }
    }

    impl Screen for Counted {
        fn rects(&self) -> Rects {
            Rects::default()
        }
        fn fragment(&self, _: &App) -> Fragment {
            self.built.set(self.built.get() + 1);
            let mut row = Node::new(Role::ListItem);
            row.set_label("Counted row");
            let mut list = Node::new(Role::List);
            list.set_children(vec![NodeId(8)]);
            Fragment { root: NodeId(7), nodes: vec![(NodeId(8), row), (NodeId(7), list)], focus: Some(NodeId(8)) }
        }
        fn act(&mut self, _: &ActionRequest, _: &mut Context<Self>) -> bool {
            false
        }
    }

    /// a window's shell (top node 30) that draws a `Counted` and asks for a send each render, as the app's root view
    struct Holder {
        counted: Entity<Counted>,
    }

    impl Render for Holder {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            request_if_changed(window, cx);
            gpui::div().child(self.counted.clone())
        }
    }

    impl Screen for Holder {
        fn rects(&self) -> Rects {
            Rects::default()
        }
        fn fragment(&self, _: &App) -> Fragment {
            Fragment { root: NodeId(30), nodes: vec![(NodeId(30), Node::new(Role::Group))], focus: None }
        }
        fn act(&mut self, _: &ActionRequest, _: &mut Context<Self>) -> bool {
            false
        }
    }

    /// No reader (VoiceOver and agent-desktop off): while renders keep asking (a scroll), no frame's send builds a
    /// fragment. Once they stop for `IDLE`, the poll builds it once, at idle, and gpui-a11y keeps it, so a reader's first
    /// query gets the whole tree, not the placeholder; a fresh one follows from the next poll, with no frame drawn.
    #[gpui::test]
    fn a_tree_nobody_reads_is_built_only_once_the_window_settles_and_a_first_reader_gets_it_whole(cx: &mut TestAppContext) {
        let built = Rc::new(Cell::new(0));
        let b = built.clone();
        let (holder, cx) = cx.add_window_view(move |window, cx| {
            attach_detached(window, cx, "Unread");
            Holder { counted: cx.new(|_| Counted { built: b }) }
        });
        let counted = holder.read_with(cx, |h, _| h.counted.clone());
        let window = cx.update(|window, _| window.window_handle().window_id());
        cx.update(|_, cx| {
            add_screen(cx, &holder);
            add_screen(cx, &counted);
            show_only(cx, window, &[holder.entity_id(), counted.entity_id()]);
        });
        let host = cx.update(|_, cx| host_of(cx, window).expect("the window's host"));
        let kept = |host: &Rc<RefCell<Host>>| host.borrow().a11y.as_ref().and_then(A11y::tree);
        let wait = |cx: &mut gpui::VisualTestContext, ms: u64| {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
        };
        let render = |cx: &mut gpui::VisualTestContext| {
            counted.update(cx, |_, cx| cx.notify());
            cx.update(|window, cx| window.draw(cx).clear());
        };
        let whole = |tree: &TreeUpdate| {
            let mut ids: Vec<u64> = tree.nodes.iter().map(|(id, _)| id.0).collect();
            ids.sort();
            assert_eq!(ids, [0, 7, 8, 30], "every shown screen's nodes, under the window");
            let window_kids = tree.nodes.iter().find(|(id, _)| id.0 == 0).unwrap().1.children().to_vec();
            assert_eq!(window_kids, [NodeId(30), NodeId(7)]);
            assert_eq!(tree.focus, NodeId(8), "and the focus");
        };

        // a render every 25 ms (a scroll): nothing built, by a frame or at idle
        for _ in 0..50 {
            render(cx);
            assert!(!host.borrow().pending, "no send put on a frame");
            cx.update(|window, cx| {
                flush(window, cx);
                send(&host, window, cx); // as a send put on a frame before the reader let go
            });
            wait(cx, 25);
        }
        assert_eq!(built.get(), 0, "no fragment built while renders keep coming");
        assert!(kept(&host).is_none(), "nothing kept");

        // they stop: one build, about IDLE after the last
        wait(cx, 115);
        assert_eq!(built.get(), 0, "140 ms after the last render: not yet");
        wait(cx, 40);
        assert_eq!(built.get(), 1, "built once, at idle");
        wait(cx, 1_000);
        assert_eq!(built.get(), 1, "and not again while nothing changes");
        whole(&kept(&host).expect("the tree, kept for a reader"));

        // a change while still unread: one more build once it settles
        render(cx);
        wait(cx, 100);
        assert_eq!(built.get(), 1);
        wait(cx, 80);
        assert_eq!(built.get(), 2, "the change, built once it settled");

        // a reader's first query: the whole tree, not the placeholder; a fresh one from the next poll (no frame drawn)
        whole(&cx.update(|_, cx| ask(cx, window)).expect("the tree kept at idle"));
        wait(cx, 25);
        assert_eq!(built.get(), 3, "a fresh tree for the reader");
        whole(&kept(&host).expect("the tree, sent"));

        // read now: a render's request puts a send on the frame, which builds it
        render(cx);
        assert!(host.borrow().pending, "a send on the frame");
        cx.update(flush);
        assert_eq!(built.get(), 4);

        // the reader lets go (Linux: AT-SPI off), and the adapter forgets the tree: a new one is kept at idle
        host.borrow().a11y.as_ref().unwrap().let_go();
        assert!(kept(&host).is_none(), "forgotten");
        wait(cx, 200);
        assert_eq!(built.get(), 5, "built again at idle, with no render");
        whole(&cx.update(|_, cx| ask(cx, window)).expect("a reader that comes back gets it whole"));
    }

    /// The adapter's side of an update (AppKit's notifications): nothing to tell here.
    struct Unheard;

    impl accesskit_consumer::TreeChangeHandler for Unheard {
        fn node_added(&mut self, _: &accesskit_consumer::NodeRef) {}
        fn node_updated(&mut self, _: &accesskit_consumer::NodeRef, _: &accesskit_consumer::NodeRef) {}
        fn focus_moved(&mut self, _: Option<&accesskit_consumer::NodeRef>, _: Option<&accesskit_consumer::NodeRef>) {}
        fn node_removed(&mut self, _: &accesskit_consumer::NodeRef) {}
    }

    /// Only nodes that hang from the window are sent, each once: macOS's adapter panicked (and the app aborted) on the
    /// update after a node it had stopped being anyone's child while it changed, and on a new node sent twice.
    #[gpui::test]
    fn the_tree_sends_only_what_hangs_from_the_window_once(cx: &mut TestAppContext) {
        let (shown, twice) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(false)));
        let (s, t) = (shown.clone(), twice.clone());
        let (hiding, cx) = cx.add_window_view(move |window, cx| {
            attach_untethered(window, cx, "Hiding");
            Hiding { shown: s, twice: t }
        });
        cx.update(|_, cx| add_screen(cx, &hiding));
        let ids = |u: &TreeUpdate| u.nodes.iter().map(|(id, _)| id.0).collect::<Vec<_>>();
        let first = sent(cx);
        assert!(ids(&first).contains(&41), "the part while it's shown");
        let mut tree = accesskit_consumer::Tree::new(first, true);

        shown.set(false);
        let hidden = sent(cx);
        assert!(!ids(&hidden).contains(&41), "the hidden part isn't sent");
        tree.update_and_process_changes(hidden, &mut Unheard);

        shown.set(true);
        twice.set(true);
        let again = sent(cx);
        assert_eq!(ids(&again).iter().filter(|id| **id == 42).count(), 1, "a node sent twice goes once");
        assert!(ids(&again).contains(&41), "the part is back");
        tree.update_and_process_changes(again, &mut Unheard);
    }

    /// What macOS's adapter answers AXFocusedUIElement with, for this tree in a key window: accesskit_macos's `focus`
    /// (accesskit_consumer's focused node, if the filter keeps it and it isn't the window). None: no focused element,
    /// which agent-desktop's headless `press` refuses.
    fn answered(update: TreeUpdate) -> Option<(u64, Role)> {
        let tree = accesskit_consumer::Tree::new(update, true);
        let state = tree.state();
        let node = state.focus()?;
        let kept = accesskit_consumer::common_filter(&node) == accesskit_consumer::FilterResult::Include;
        (kept && node.role() != Role::Window).then(|| ((u128::from(node.id()) >> 64) as u64, node.role()))
    }

    fn sent(cx: &mut gpui::VisualTestContext) -> TreeUpdate {
        cx.update(|window, cx| {
            let host = host_of(cx, window.window_handle().window_id()).expect("the window's host");
            let h = host.borrow();
            update_of(&h, cx, window)
        })
    }

    #[gpui::test]
    fn the_tree_always_has_a_focused_node_the_adapter_answers(cx: &mut TestAppContext) {
        let (shell, cx) = cx.add_window_view(|window, cx| {
            attach_untethered(window, cx, "Focus");
            Shell
        });
        let field = cx.update(|_, cx| cx.new(|cx| Field { handle: cx.focus_handle() }));
        let rows = cx.update(|_, cx| cx.new(|_| Rows { name: "Rows", got: Rc::new(Cell::new(0)) }));
        let window = cx.update(|window, _| window.window_handle().window_id());
        cx.update(|_, cx| {
            add_screen(cx, &field); // added before the shell, as the app's reply box is
            add_screen(cx, &shell);
            show_only(cx, window, &[field.entity_id(), shell.entity_id()]);
        });
        cx.update(|window, cx| window.draw(cx).clear());

        // nothing has GPUI's focus: the window's root view, the shell (not the screen added first, nor the window)
        assert_eq!(cx.update(|window, cx| focused(cx, window)), NodeId(30));
        assert_eq!(answered(sent(cx)), Some((30, Role::Group)), "the adapter answers the shell's node");

        // the field's handle has it, and the field doesn't say so: its node from `focus_handles`
        cx.update(|window, cx| window.focus(&field.read(cx).handle.clone()));
        assert_eq!(cx.update(|window, cx| focused(cx, window)), NodeId(21));
        assert_eq!(answered(sent(cx)), Some((21, Role::TextInput)));

        // a screen that says where its focus is wins over both
        cx.update(|_, cx| {
            add_screen(cx, &rows);
            show_only(cx, window, &[field.entity_id(), shell.entity_id(), rows.entity_id()]);
        });
        assert_eq!(answered(sent(cx)), Some((8, Role::ListItem)));

        // a claim of a node that isn't in the tree doesn't count: back to the field
        cx.update(|_, cx| show_only(cx, window, &[field.entity_id(), shell.entity_id()]));
        assert_eq!(answered(sent(cx)), Some((21, Role::TextInput)));

        // the window's own node only when no screen is shown at all, and the adapter answers nothing for it
        cx.update(|window, cx| {
            window.blur();
            show_only(cx, window.window_handle().window_id(), &[]);
        });
        assert_eq!(cx.update(|window, cx| focused(cx, window)), NodeId(0));
        assert_eq!(answered(sent(cx)), None, "a window's node is never the adapter's focused element");
    }
}
