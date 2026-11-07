//! The trace navigator and the telemetry board alone in a window with fixtures: `cargo run -p next-trace --example demo-trace`.
//! Two tabs: Traces (the planning thread's live trace open on the right) and Telemetry. `NEXT_TRACE_TAB=telemetry`
//! starts on Telemetry.

use gpui::{App, Context, Entity, Focusable, FontWeight, IntoElement, Render, Window, div, prelude::*, rems};
use next_theme::palette;
use next_trace::{NavigatorView, TelemetryView};
use next_ui::a11y::{Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

const A_TABS: u64 = 169_900;
const A_TAB0: u64 = 169_901;

struct Demo {
    tab: usize,
    traces: Entity<NavigatorView>,
    telemetry: Entity<TelemetryView>,
    rects: Rects,
}

impl Demo {
    fn pick(&mut self, tab: usize, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.tab = tab;
        if let Some(window) = window {
            match tab {
                0 => window.focus(&self.traces.focus_handle(cx)),
                _ => window.focus(&self.telemetry.focus_handle(cx)),
            }
        }
        cx.notify();
    }
}

impl Render for Demo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, A_TABS..A_TABS + 10);
        next_ui::a11y::request(window, cx);
        let p = palette(cx).clone();
        let tabs = ["Traces", "Telemetry"];
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(p.edge)
                    .child(track(&self.rects, A_TABS))
                    .children(tabs.iter().enumerate().map(|(k, name)| {
                        let on = self.tab == k;
                        div()
                            .id(("demo-tab", k))
                            .relative()
                            .px_3()
                            .py(rems(0.2))
                            .rounded_md()
                            .cursor_pointer()
                            .when(on, |d| d.bg(p.surface).border_1().border_color(p.edge).font_weight(FontWeight::SEMIBOLD))
                            .when(!on, |d| d.text_color(p.dim))
                            .child(track(&self.rects, A_TAB0 + k as u64))
                            .child(*name)
                            .on_click(cx.listener(move |v, _, window, cx| v.pick(k, Some(window), cx)))
                    })),
            )
            .child(div().flex_1().min_h_0().child(if self.tab == 0 {
                self.traces.clone().into_any_element()
            } else {
                self.telemetry.clone().into_any_element()
            }))
    }
}

impl Screen for Demo {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes = vec![];
        let mut tabs = vec![];
        for (k, name) in ["Traces", "Telemetry"].iter().enumerate() {
            let id = A_TAB0 + k as u64;
            let mut n = Node::new(Role::Tab);
            n.set_label(*name);
            n.set_selected(self.tab == k);
            n.add_action(A11yAction::Click);
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(id), n));
            tabs.push(NodeId(id));
        }
        let inner = if self.tab == 0 { self.traces.read(cx).fragment(cx) } else { self.telemetry.read(cx).fragment(cx) };
        let mut list = Node::new(Role::TabList);
        list.set_label("Traces and telemetry");
        list.set_children(tabs);
        if let Some(b) = rects.get(&A_TABS) {
            list.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_TABS), list));
        nodes.extend(inner.nodes);
        let mut root = Node::new(Role::Group);
        root.set_label("Pointman Next: traces");
        root.set_children(vec![NodeId(A_TABS), inner.root]);
        nodes.push((NodeId(A_TABS + 9), root));
        Fragment { root: NodeId(A_TABS + 9), nodes, focus: inner.focus }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if (A_TAB0..A_TAB0 + 2).contains(&id) && req.action == A11yAction::Click {
            self.pick((id - A_TAB0) as usize, None, cx);
            return true;
        }
        if self.tab == 0 {
            self.traces.update(cx, |v, cx| v.act(req, cx))
        } else {
            self.telemetry.update(cx, |v, cx| v.act(req, cx))
        }
    }
}

fn main() {
    next_ui::demo::run("Pointman Next: traces", |window, cx| {
        let board = next_board::fixture();
        let traces = next_trace::view(board.clone(), cx);
        traces.update(cx, |v, cx| v.open("thr_28818", false, cx));
        let telemetry = next_trace::telemetry_view(board, cx);
        let tab = usize::from(std::env::var("NEXT_TRACE_TAB").is_ok_and(|t| t == "telemetry"));
        let demo = cx.new(|_| Demo { tab, traces: traces.clone(), telemetry, rects: Rects::default() });
        window.focus(&traces.focus_handle(cx));
        next_ui::a11y::add_screen(cx, &demo);
        demo.into()
    });
}
