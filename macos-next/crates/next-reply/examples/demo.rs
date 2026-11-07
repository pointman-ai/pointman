//! The reply box alone in a window with fixtures, under the posts it answers, with buttons to switch thread and target:
//! `cargo run -p next-reply --example demo`. Drafts are kept in memory here, so the demo never touches yours.
use gpui::{Context, Entity, IntoElement, Render, Window, div, prelude::*, rems};
use next_actions::Keys;
use next_board::{SharedBoard, post_text};
use next_reply::{ReplyBox, Target};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

const THREADS: [(&str, &str); 3] = [("thr_30001", "Shell"), ("thr_28818", "Planning"), ("thr_30002", "Spike")];
// demo-only nodes, inside next-reply's 110_000..120_000
const D_ROOT: u64 = 119_000;
const D_BTN0: u64 = 119_010;

struct Demo {
    board: SharedBoard,
    reply: Entity<ReplyBox>,
    thread: usize,
    rects: Rects,
}

impl Demo {
    fn go(&mut self, ix: usize, how: &str, cx: &mut Context<Self>) {
        if ix < THREADS.len() {
            self.thread = ix;
        }
        let id = THREADS[self.thread].0;
        let last = self.board.borrow().posts(id).last().map(|p| p.id.clone()).unwrap_or_default();
        let target = match how {
            "answer" => Target::answering(id, &last),
            "side" => Target::side(id, &last),
            _ => Target::thread(id),
        };
        self.reply.update(cx, |r, cx| r.open(target, cx));
        cx.notify();
    }
}

const BUTTONS: [(&str, usize, &str); 5] = [
    ("Shell", 0, "thread"),
    ("Planning", 1, "thread"),
    ("Spike", 2, "thread"),
    ("Answer last post", usize::MAX, "answer"),
    ("Side thread of last post", usize::MAX, "side"),
];

impl Render for Demo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, D_ROOT..D_ROOT + 100);
        a11y::request(window, cx);
        let p = next_theme::palette(cx);
        let posts = self.board.borrow().posts(THREADS[self.thread].0);
        let tail: Vec<String> = posts.iter().rev().take(5).rev().map(|p| format!("{}: {}", p.author.as_option().map(|a| a.name.clone()).unwrap_or_default(), post_text(p))).collect();
        let buttons = BUTTONS.iter().enumerate().map(|(i, (label, ix, how))| {
            let (ix, how) = (*ix, *how);
            div()
                .id(("demo-button", i))
                .relative()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(p.surface)
                .border_1()
                .border_color(p.edge)
                .cursor_pointer()
                .child(track(&self.rects, D_BTN0 + i as u64))
                .child(*label)
                .on_click(cx.listener(move |v, _, _, cx| {
                    let ix = if ix == usize::MAX { v.thread } else { ix };
                    v.go(ix, how, cx)
                }))
        });
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .child(track(&self.rects, D_ROOT))
            .child(div().flex().flex_row().gap_2().p_2().children(buttons))
            .child(div().flex_1().flex().flex_col().gap_2().p_4().text_color(p.dim).children(tail.into_iter().map(|t| div().max_h(rems(4.)).overflow_hidden().child(t))))
            .child(self.reply.clone())
    }
}

impl Screen for Demo {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn fragment(&self, _: &gpui::App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes = vec![];
        let mut kids = vec![];
        for (i, (label, _, _)) in BUTTONS.iter().enumerate() {
            let id = D_BTN0 + i as u64;
            let mut n = Node::new(Role::Button);
            n.set_label(*label);
            n.add_action(A11yAction::Click);
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
            kids.push(NodeId(id));
            nodes.push((NodeId(id), n));
        }
        let mut root = Node::new(Role::Group);
        root.set_label("Demo controls");
        root.set_children(kids);
        nodes.push((NodeId(D_ROOT), root));
        Fragment { root: NodeId(D_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if id >= D_BTN0 && req.action == A11yAction::Click {
            let i = (id - D_BTN0) as usize;
            if let Some((_, ix, how)) = BUTTONS.get(i) {
                let ix = if *ix == usize::MAX { self.thread } else { *ix };
                self.go(ix, how, cx);
                return true;
            }
        }
        false
    }
}

fn main() {
    next_ui::demo::run("Pointman Next: reply box", |_window, cx| {
        let mut keys = Keys::builtin();
        keys.register(next_reply::actions());
        next_reply::bind_keys(cx, &keys);
        let board = next_board::fixture();
        let reply = next_reply::view_with(board.clone(), next_reply::drafts::Drafts::in_memory(), cx);
        a11y::add_screen(cx, &reply);
        let demo = cx.new(|cx| {
            let mut d = Demo { board, reply, thread: 0, rects: Rects::default() };
            d.go(0, "thread", cx);
            d
        });
        a11y::add_screen(cx, &demo);
        demo.into()
    });
}
