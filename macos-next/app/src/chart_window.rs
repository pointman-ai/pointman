//! dd-files (VEL-102): a chart post's chart in a window of its own, as the Mac app's ChartWindow (Views/ChartWindow.swift):
//! the post's words over it, the chart big (440 pt), and every row of its data under it, up to 500 (a table's rows are
//! the chart). It follows the post, so a chart an agent keeps updating (update_block) redraws here too: the board is
//! looked at twice a second. Its bar: Copy Data as CSV, Open the Post (in the main window) and Copy Link (the chart's
//! thread). One window a chart: asking again brings the open one to the front. A chart post's card opens it by the
//! button at its top right (next-posts' chart_post.rs).
//!
//! A child module of root.rs.

use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, IntoElement, Render, SharedString, Task, TitlebarOptions, WeakEntity,
    Window, WindowBounds, WindowId, WindowOptions, div, prelude::*, px, size,
};
use next_board::{SharedBoard, pb};
use next_posts::blocks::{Cell, table};
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{icon, palette};
use next_ui::a11y::{Fragment, Screen};
use next_ui::accesskit::{Action as A11yAction, ActionRequest, Node, NodeId, Role};
use next_ui::{Rects, arect, track};
use pb::__buffa::oneof::block::Family;

use super::Root;

/// The window's nodes: the window's own, then its bar's buttons.
pub const A_CHART: u64 = 147_100;
pub const A_CHART_CSV: u64 = 147_101;
pub const A_CHART_POST: u64 = 147_102;
pub const A_CHART_LINK: u64 = 147_103;

/// The bar's buttons: their names, their symbols and their help (ChartWindow.swift's toolbar).
pub const CSV: &str = "Copy Data as CSV";
pub const POST: &str = "Open the Post";
pub const LINK: &str = "Copy Link";
const BUTTONS: [(u64, &str, &str, &str); 3] = [
    (A_CHART_CSV, CSV, "tablecells", "Copy the chart's data as CSV"),
    (A_CHART_POST, POST, "text.bubble", "Open the chart's post in its thread"),
    (A_CHART_LINK, LINK, "link", "Copy a link to the chart's thread"),
];

/// the chart's height in its window (ChartWindowView's ChartCard), and the most rows under it (ChartTable's limit)
const BIG: f32 = 440.;
pub const MOST_ROWS: usize = 500;
/// how often it looks at the board for a change to its post
const LOOK: Duration = Duration::from_millis(500);

/// What the window shows of its post now.
pub enum Shown {
    /// the post isn't on the board (yet)
    Loading,
    /// the post has no such chart now
    NoChart,
    /// its chart, and the words over it
    Chart(Box<pb::Chart>, Option<String>),
}

pub struct ChartWindow {
    board: SharedBoard,
    thread: String,
    post: String,
    block: String,
    /// the main window's root, for Open the Post, and its window
    root: WeakEntity<Root>,
    main: WindowId,
    titled: String,
    seen: u64,
    rects: Rects,
    /// what Copy said, for a moment
    said: Option<&'static str>,
    _look: Task<()>,
}

impl ChartWindow {
    pub fn new(board: SharedBoard, thread: String, post: String, block: String, root: WeakEntity<Root>, main: WindowId, cx: &mut Context<Self>) -> Self {
        let look = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let Ok(()) = this.update(cx, |v, cx| {
                    let now = v.board.borrow().version();
                    if now != v.seen {
                        v.seen = now;
                        cx.notify();
                    }
                }) else {
                    break;
                };
            }
        });
        let seen = board.borrow().version();
        ChartWindow { board, thread, post, block, root, main, titled: String::new(), seen, rects: Rects::default(), said: None, _look: look }
    }

    /// The post's chart as the board has it now.
    pub fn shown(&self) -> Shown {
        let posts = self.board.borrow().posts(&self.thread);
        let Some(post) = posts.iter().find(|p| p.id == self.post) else { return Shown::Loading };
        let chart = post.blocks.iter().find(|b| b.id == self.block).and_then(|b| match &b.family {
            Some(Family::Chart(c)) => Some(c.clone()),
            _ => None,
        });
        match chart {
            Some(c) => Shown::Chart(c, next_posts::chart_post::caption(post)),
            None => Shown::NoChart,
        }
    }

    /// The window's title: the chart's, else Chart.
    pub fn title(&self) -> String {
        match self.shown() {
            Shown::Chart(c, _) if !c.title.trim().is_empty() => c.title.trim().to_string(),
            _ => "Chart".into(),
        }
    }

    /// What a button on its bar does (by its node).
    pub fn press(&mut self, node: u64, cx: &mut Context<Self>) -> bool {
        match node {
            A_CHART_CSV => {
                let Shown::Chart(c, _) = self.shown() else { return false };
                cx.write_to_clipboard(ClipboardItem::new_string(next_board::post_copy::chart_csv(&c)));
                self.said = Some("Copied the data");
            }
            A_CHART_LINK => {
                cx.write_to_clipboard(ClipboardItem::new_string(format!("pointman://thread/{}", self.thread.trim_start_matches("thr_"))));
                self.said = Some("Copied the link");
            }
            A_CHART_POST => {
                let link = super::post_menu::post_link(&self.thread, &self.post);
                let main = self.main;
                let _ = self.root.update(cx, |r, cx| {
                    r.open_link(&link, cx);
                    cx.notify();
                });
                if let Some(w) = cx.windows().into_iter().find(|w| w.window_id() == main) {
                    let _ = w.update(cx, |_, window, _| window.activate_window());
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let hover = alpha(p.dim, 0.12);
        let mut bar = div().flex().items_center().gap(pt(Space::S)).px(pt(Space::L)).py(pt(Space::S)).border_b_1().border_color(p.edge);
        bar = bar.child(div().flex_1().min_w_0().truncate().typed(TypeStyle::Headline, &p).child(self.title()));
        if let Some(said) = self.said {
            bar = bar.child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(said));
        }
        for (node, name, symbol, help) in BUTTONS {
            bar = bar.child(
                div()
                    .id(SharedString::from(name))
                    .flex()
                    .items_center()
                    .gap(pt(4.))
                    .px(pt(Space::S))
                    .py(pt(4.))
                    .rounded(pt(Radius::CONTROL))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child(track(&self.rects, node))
                    .child(icon(symbol).size(TypeStyle::Caption.size()).color(p.dim))
                    .child(div().typed(TypeStyle::Caption, &p).child(name))
                    .tooltip(next_ui::tip(help))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.press(node, cx);
                    })),
            );
        }
        bar.into_any_element()
    }
}

/// A chart's rows as the grid draws them, up to `most`: each column named as its channel labels it, each cell in its
/// channel's number format.
pub fn rows_of(c: &pb::Chart, most: usize) -> (Vec<SharedString>, Vec<Vec<SharedString>>, Vec<bool>) {
    let t = table(c);
    let channel = |field: &str| {
        c.encoding.as_option().and_then(|e| {
            [&e.x, &e.y, &e.series, &e.size, &e.label, &e.x2].into_iter().filter_map(|ch| ch.as_option()).find(|ch| ch.field == field)
        })
    };
    let header = t.columns.iter().map(|n| channel(n).and_then(|ch| ch.label.clone()).unwrap_or_else(|| n.clone()).into()).collect();
    let numeric = (0..t.columns.len())
        .map(|i| !t.rows.is_empty() && t.rows.iter().all(|r| matches!(r.get(i), Some(Cell::Num(_)) | Some(Cell::Empty) | None)))
        .collect();
    let rows = t
        .rows
        .iter()
        .take(most)
        .map(|r| {
            (0..t.columns.len())
                .map(|i| match r.get(i) {
                    Some(Cell::Num(n)) => next_posts::fmt::number(*n, channel(&t.columns[i]).and_then(|ch| ch.format.as_option())).into(),
                    Some(Cell::Text(s)) => s.clone().into(),
                    _ => SharedString::default(),
                })
                .collect()
        })
        .collect();
    (header, rows, numeric)
}

impl Render for ChartWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        let title = self.title();
        if title != self.titled {
            window.set_window_title(&title);
            self.titled = title;
        }
        let shown = self.shown();
        let mut body = div().id("chart-window-body").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(pt(16.)).p(pt(20.));
        body = match shown {
            Shown::Loading => body.child(div().typed(TypeStyle::Body, &p).text_color(p.dim).child("Loading…")),
            Shown::NoChart => body.child(div().typed(TypeStyle::Body, &p).text_color(p.dim).child("This post has no chart")),
            Shown::Chart(c, caption) => {
                let kind = c.r#type.to_i32();
                let mut b = body.children(caption.map(|w| div().typed(TypeStyle::Body, &p).child(w)));
                // a stat: its card; a table: its rows (they're the chart); the rest drawn big, their rows under them
                b = match kind {
                    7 => b.child(next_posts::blocks::stat_view(&c, &p)),
                    1 => b,
                    _ => b.child(div().w_full().h(pt(BIG)).child(next_trace::chart::draw(&p, &c))),
                };
                if kind != 7 {
                    let (header, rows, numeric) = rows_of(&c, MOST_ROWS);
                    b = b.child(div().typed(TypeStyle::Callout, &p).child(next_posts::grid::grid(header, rows, numeric, p.dim.into(), p.edge.into())));
                }
                b
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.top)
            .text_color(p.text)
            .child(track(&self.rects, A_CHART))
            .child(self.bar(cx))
            .child(body)
    }
}

impl Screen for ChartWindow {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut kids = vec![];
        for (id, name, _, help) in BUTTONS {
            let Some(b) = rects.get(&id) else { continue };
            let mut n = Node::new(Role::Button);
            n.set_label(name);
            n.set_description(help);
            n.add_action(A11yAction::Click);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            kids.push(NodeId(id));
        }
        let mut root = Node::new(Role::Group);
        root.set_label(format!("Chart: {}", self.title()));
        root.set_author_id("chart-window");
        root.set_children(kids);
        if let Some(b) = rects.get(&A_CHART) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_CHART), root));
        Fragment { root: NodeId(A_CHART), nodes, focus: None }
    }

    fn act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> bool {
        req.action == A11yAction::Click && self.press(req.target_node.0, cx)
    }
}

impl Root {
    /// A chart post's chart in its window (OpenChart from the posts of `thread`): the open one to the front, else one
    /// opens, 860 by 720 as the Mac's.
    pub(crate) fn open_chart_window(&mut self, thread: Option<String>, post: &str, block: &str, cx: &mut Context<Self>) {
        let Some(thread) = thread.or_else(|| self.current_thread()) else { return };
        // windows closed since are let go
        self.chart_windows.retain(|(_, w)| w.update(cx, |_, _, _| ()).is_ok());
        if let Some((_, w)) = self.chart_windows.iter().find(|(b, _)| b == block) {
            let _ = w.update(cx, |_, window, _| window.activate_window());
            return;
        }
        let (board, root, main) = (self.board.clone(), cx.entity().downgrade(), self.window_id);
        let (post, block) = (post.to_string(), block.to_string());
        let bounds = Bounds::centered(None, size(px(860.), px(720.)), cx);
        let made = block.clone();
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(560.), px(420.))),
                titlebar: Some(TitlebarOptions { title: Some("Chart".into()), ..Default::default() }),
                ..Default::default()
            },
            move |window, cx| {
                super::scheme::follow_theme(window, cx);
                let view = cx.new(|cx| ChartWindow::new(board, thread, post, made, root, main, cx));
                next_ui::a11y::attach(window, cx, "Chart");
                next_ui::a11y::add_screen(cx, &view);
                view
            },
        );
        match opened {
            Ok(w) => {
                let _ = w.update(cx, |_, window, cx| {
                    window.activate_window();
                    cx.notify();
                });
                self.chart_windows.push((block, w.into()));
            }
            Err(e) => {
                self.status = format!("Chart: {e}");
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Entity, TestAppContext, VisualTestContext, WindowHandle};
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A chart post of a test's own in Every block (thr_30003): its words, then a bar chart with a palette.
    fn chart_post(rows: serde_json::Value, title: &str) -> next_board::Post {
        serde_json::from_value(json!({"id": "post_79001", "thread": {"id": "thr_30003"}, "author": {"id": "mem_2", "name": "James"},
            "createdAt": "2026-11-12T10:00:00Z", "blocks": [
                {"id": "block_79001", "text": {"markdown": "Builds this week"}},
                {"id": "block_79002", "chart": {"type": "TYPE_BAR", "title": title, "palette": "PALETTE_CATEGORICAL",
                    "data": {"columns": ["day", "builds"], "rows": rows},
                    "encoding": {"x": {"field": "day", "type": "FIELD_TYPE_NOMINAL"}, "y": {"field": "builds", "type": "FIELD_TYPE_QUANTITATIVE"}}}}]}))
        .expect("a post the API's types read")
    }

    fn window(cx: &mut TestAppContext) -> (Rc<RefCell<next_board::FixtureBoard>>, Entity<Root>, &mut VisualTestContext) {
        // the chart window attaches to AppKit's accessibility, which the test platform's windows don't have
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        cx.update(|cx| next_theme::install(cx, "day"));
        let board = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        board.borrow_mut().put_post("thr_30003", chart_post(json!([["Mon", 3], ["Tue", 5]]), "Builds"));
        let shared: SharedBoard = board.clone();
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(shared, next_theme::settings::Settings::default(), window, cx));
        (board, root, cx)
    }

    fn charts(cx: &mut VisualTestContext) -> Vec<WindowHandle<ChartWindow>> {
        cx.update(|_, cx| cx.windows().iter().filter_map(|w| w.downcast::<ChartWindow>()).collect())
    }

    /// What a chart window shows: its title, its rows and the words over it.
    fn showing(w: WindowHandle<ChartWindow>, cx: &mut VisualTestContext) -> (String, usize, Option<String>) {
        cx.update(|_, cx| {
            let v = w.read(cx).expect("its window");
            match v.shown() {
                Shown::Chart(c, caption) => (v.title(), rows_of(&c, MOST_ROWS).1.len(), caption),
                _ => (v.title(), 0, None),
            }
        })
    }

    fn press(w: WindowHandle<ChartWindow>, node: u64, cx: &mut VisualTestContext) -> bool {
        cx.update(|_, cx| w.update(cx, |v, _, cx| v.press(node, cx))).unwrap_or(false)
    }

    /// The chart post's button opens its chart in a window of its own, titled as the chart, its rows under it; asking
    /// again brings the same window forward.
    #[gpui::test]
    fn a_chart_opens_in_a_window_of_its_own_once(cx: &mut TestAppContext) {
        let (_, root, cx) = window(cx);
        root.update(cx, |r, cx| r.open_chart_window(Some("thr_30003".into()), "post_79001", "block_79002", cx));
        cx.run_until_parked();
        let open = charts(cx);
        assert_eq!(open.len(), 1, "its window");
        assert_eq!(showing(open[0], cx), ("Builds".to_string(), 2, Some("Builds this week".to_string())));
        root.update(cx, |r, cx| r.open_chart_window(Some("thr_30003".into()), "post_79001", "block_79002", cx));
        cx.run_until_parked();
        assert_eq!(charts(cx).len(), 1, "the same window, not a second");
    }

    /// Its bar copies the chart's data as CSV and its thread's link, and opens the post in the main window.
    #[gpui::test]
    fn its_bar_copies_the_data_and_the_link_and_opens_the_post(cx: &mut TestAppContext) {
        let (board, root, cx) = window(cx);
        root.update(cx, |r, cx| r.open_chart_window(Some("thr_30003".into()), "post_79001", "block_79002", cx));
        cx.run_until_parked();
        let w = charts(cx).remove(0);
        let csv = {
            let b = board.borrow();
            let posts = next_board::Board::posts(&*b, "thr_30003");
            let post = posts.iter().find(|p| p.id == "post_79001").unwrap();
            let (_, c) = next_posts::chart_post::of(post).unwrap();
            next_board::post_copy::chart_csv(c)
        };
        let clip = |cx: &mut VisualTestContext| cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
        assert!(press(w, A_CHART_CSV, cx));
        assert_eq!(clip(cx), Some(csv), "the chart's data");
        assert!(press(w, A_CHART_LINK, cx));
        assert_eq!(clip(cx).as_deref(), Some("pointman://thread/30003"), "its thread's link");
        assert!(press(w, A_CHART_POST, cx));
        cx.run_until_parked();
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("thr_30003"), "its thread in the main window");
    }

    /// It follows the post: a chart changed on the board redraws in its window.
    #[gpui::test]
    fn it_follows_its_post(cx: &mut TestAppContext) {
        let (board, root, cx) = window(cx);
        root.update(cx, |r, cx| r.open_chart_window(Some("thr_30003".into()), "post_79001", "block_79002", cx));
        cx.run_until_parked();
        let w = charts(cx).remove(0);
        board.borrow_mut().put_post("thr_30003", chart_post(json!([["Mon", 3], ["Tue", 5], ["Wed", 8]]), "Builds, 3 days"));
        let (title, rows, _) = showing(w, cx);
        assert_eq!((title.as_str(), rows), ("Builds, 3 days", 3));
    }
}
