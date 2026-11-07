//! One accessibility tree per window, built from every screen's fragment, so agent-desktop can read and click
//! what's on screen. A screen implements `Screen` (its nodes, and what a click or set-value does), the window's
//! host adds it with `add_screen`, and the screen's render calls `request` so the tree is sent once the frame is
//! laid out (that is when the rects it tracked are known).
//!
//! Node ids are the screens' own: give each view a range (the app keeps 0 for the window itself, sidebar 100s,
//! thread list 2000s, posts 10000s; the example crate's are 50000s).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Context, Entity, Global, Window, WindowId};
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
    /// A click, a set-value or a focus from outside, for `req.target_node`: true if this screen has that node.
    fn act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> bool;
}

struct Host {
    a11y: A11y,
    label: String,
    fragments: Vec<Box<dyn Fn(&App) -> Option<Fragment>>>,
    acts: Vec<Box<dyn Fn(&ActionRequest, &mut App) -> bool>>,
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
    let (tx, rx) = std::sync::mpsc::channel::<ActionRequest>();
    let a11y = A11y::attach(window, move |r| {
        let _ = tx.send(r);
    });
    let host = Rc::new(RefCell::new(Host { a11y, label: label.to_string(), fragments: vec![], acts: vec![] }));
    let id = window.window_handle().window_id();
    if cx.try_global::<Hosts>().is_none() {
        cx.set_global(Hosts::default());
    }
    let hosts = cx.global_mut::<Hosts>();
    hosts.by_window.insert(id, host.clone());
    hosts.last = Some(id);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(std::time::Duration::from_millis(20)).await;
            while let Ok(req) = rx.try_recv() {
                let ok = cx.update(|cx| {
                    let acts = std::mem::take(&mut host.borrow_mut().acts);
                    for a in &acts {
                        if a(&req, cx) {
                            break;
                        }
                    }
                    host.borrow_mut().acts.splice(0..0, acts);
                });
                if ok.is_err() {
                    return;
                }
            }
        }
    })
    .detach();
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
    h.fragments.push(Box::new(move |cx| w.upgrade().map(|e| e.read(cx).fragment(cx))));
    h.acts.push(Box::new(move |req, cx| weak.update(cx, |v, cx| v.act(req, cx)).unwrap_or(false)));
}

/// Sends the tree once this frame is laid out. A screen calls it at the end of its render.
pub fn request<V: 'static>(window: &mut Window, cx: &mut Context<V>) {
    let Some(host) = host_of(cx, window.window_handle().window_id()) else { return };
    window.on_next_frame(move |window, cx| send(&host, window, cx));
}

fn send(host: &Rc<RefCell<Host>>, window: &mut Window, cx: &mut App) {
    let h = host.borrow();
    h.a11y.set_window_focused(window.is_window_active());
    let size = window.bounds().size;
    let mut nodes = vec![];
    let mut roots = vec![];
    let mut focus = NodeId(0);
    for f in &h.fragments {
        if let Some(f) = f(cx) {
            roots.push(f.root);
            if let Some(id) = f.focus {
                focus = id;
            }
            nodes.extend(f.nodes);
        }
    }
    let mut root = Node::new(Role::Window);
    root.set_label(h.label.clone());
    root.set_bounds(arect(gpui::Bounds { origin: gpui::point(gpui::px(0.), gpui::px(0.)), size }));
    root.set_children(roots);
    nodes.push((NodeId(0), root));
    h.a11y.update(TreeUpdate { nodes, tree: Some(TreeInfo::new(NodeId(0))), tree_id: TreeId::ROOT, focus });
}
