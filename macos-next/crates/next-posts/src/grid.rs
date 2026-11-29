//! A table block's rows as one element (VEL-61): laid out as a single measured node rather than a div per cell, whose
//! text taffy would measure one cell at a time (a 20×7 table was ~150 measured nodes, about half of the frame that opens a
//! thread ending in one). It draws what `table_body`'s divs drew: the header in `dim` and semibold, each row under a
//! hairline, columns of equal width (none under 2 rem) `GAP` apart, numbers to the right, words wrapping in their column.
//! Asked how wide it would like to be (min- or max-content), it answers from the cells' lengths as the divs' widths did,
//! without shaping a word; only a width it's given is laid out, once, and kept for its paint.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, FontWeight, GlobalElementId, Hsla, InspectorElementId, IntoElement,
    LayoutId, Pixels, SharedString, Style, TextAlign, TextStyle, Window, WrappedLine, fill, point, px, rems, size,
};

/// between two columns
pub const GAP: f32 = 0.75;
/// above and below each row's words
pub const PAD: f32 = 0.25;
/// the narrowest a column gets
pub const MIN_COL: f32 = 2.0;
/// a column's width it would like, in rems per character of its longest cell (the divs' `w`), 4 to 30 characters
const REM_PER_CHAR: f32 = 0.45;

pub struct Grid {
    header: Vec<SharedString>,
    rows: Vec<Vec<SharedString>>,
    numeric: Vec<bool>,
    dim: Hsla,
    edge: Hsla,
    /// the widths it was laid out at in this frame, each with its rows
    laid: Rc<RefCell<Vec<Laid>>>,
    /// the text style it's laid out in, taken when it asks for its layout (taffy measures after its parents' styles are
    /// gone from the window)
    style: Option<TextStyle>,
    /// dd-posts (VEL-101, select.rs): a post's table picks its cells by drag: its post's state, its key, the pick's
    /// colour
    picks: Option<(Rc<crate::ctx::PostCtx>, String, Hsla)>,
}

/// The rows as laid out at one width.
struct Laid {
    width: Pixels,
    col: Pixels,
    gap: Pixels,
    line_height: Pixels,
    rows: Vec<Row>,
    height: Pixels,
}

struct Row {
    /// from the grid's top
    top: Pixels,
    height: Pixels,
    header: bool,
    cells: Vec<Vec<WrappedLine>>,
}

pub fn grid(header: Vec<SharedString>, rows: Vec<Vec<SharedString>>, numeric: Vec<bool>, dim: Hsla, edge: Hsla) -> Grid {
    Grid { header, rows, numeric, dim, edge, laid: Rc::default(), style: None, picks: None }
}

impl Grid {
    /// Its cells pick by drag (select.rs), kept in the post's state under `key`, painted in `color`.
    pub fn picks(mut self, ctx: Rc<crate::ctx::PostCtx>, key: String, color: Hsla) -> Grid {
        self.picks = Some((ctx, key, color));
        self
    }
}

impl Grid {
    fn cols(&self) -> usize {
        self.header.len().max(self.rows.iter().map(Vec::len).max().unwrap_or(0))
    }
}

/// What it answers to a min- or max-content question, in pixels: the width (all columns at their narrowest, or at the
/// width their longest cell would like) and a height of one line a row.
fn wish(header: &[SharedString], rows: &[Vec<SharedString>], cols: usize, widest: bool, ts: &TextStyle, rem: Pixels) -> gpui::Size<Pixels> {
    let font_size = ts.font_size.to_pixels(rem);
    let line_height = ts.line_height.to_pixels(font_size.into(), rem);
    let (gap, pad, min_col) = (rems(GAP).to_pixels(rem), rems(PAD).to_pixels(rem), rems(MIN_COL).to_pixels(rem));
    let gaps = gap * cols.saturating_sub(1) as f32;
    let width = if widest {
        (0..cols)
            .map(|i| {
                let longest = std::iter::once(header).chain(rows.iter().map(Vec::as_slice)).filter_map(|r| r.get(i)).map(|c| c.chars().count()).max().unwrap_or(0);
                rems((longest as f32).clamp(4.0, 30.0) * REM_PER_CHAR).to_pixels(rem).max(min_col)
            })
            .fold(px(0.), |a, b| a + b)
            + gaps
    } else {
        min_col * cols as f32 + gaps
    };
    let height = line_height + pad + (px(1.) + pad + line_height + pad) * rows.len() as f32;
    size(width, height)
}

/// Each cell's lines at `width`, in `ts` (the text style the grid's parent set).
fn lay(header: &[SharedString], rows: &[Vec<SharedString>], cols: usize, dim: Hsla, width: Pixels, ts: &TextStyle, window: &mut Window) -> Laid {
    let rem = window.rem_size();
    let font_size = ts.font_size.to_pixels(rem);
    let line_height = ts.line_height.to_pixels(font_size.into(), rem);
    let (gap, pad, min_col) = (rems(GAP).to_pixels(rem), rems(PAD).to_pixels(rem), rems(MIN_COL).to_pixels(rem));
    let gaps = gap * cols.saturating_sub(1) as f32;
    let col = if cols > 0 { ((width - gaps) / cols as f32).max(min_col) } else { min_col };
    let mut head = ts.clone();
    head.font_weight = FontWeight::SEMIBOLD;
    head.color = dim;
    let shape = |text: &SharedString, header: bool, window: &mut Window| -> Vec<WrappedLine> {
        let style = if header { &head } else { ts };
        let runs = [style.to_run(text.len())];
        window.text_system().shape_text(text.clone(), font_size, &runs, Some(col), None).map(|l| l.into_iter().collect()).unwrap_or_default()
    };
    let mut out = vec![];
    let mut top = px(0.);
    let all = std::iter::once((true, header)).chain(rows.iter().map(|r| (false, r.as_slice())));
    for (is_header, cells) in all {
        let cells: Vec<Vec<WrappedLine>> = (0..cols).map(|i| shape(cells.get(i).unwrap_or(&SharedString::default()), is_header, window)).collect();
        let lines = cells.iter().map(|c| c.iter().map(|l| l.wrap_boundaries().len() + 1).sum::<usize>().max(1)).max().unwrap_or(1);
        // the header has room under it; a row has room above and below, and its hairline on top
        let height = if is_header { line_height * lines as f32 + pad } else { px(1.) + pad + line_height * lines as f32 + pad };
        out.push(Row { top, height, header: is_header, cells });
        top += height;
    }
    Laid { width, col, gap, line_height, rows: out, height: top }
}

impl IntoElement for Grid {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for Grid {
    type RequestLayoutState = ();
    /// where a press picks cells, when it picks
    type PrepaintState = Option<gpui::Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let (header, rows, cols, dim, laid) = (self.header.clone(), self.rows.clone(), self.cols(), self.dim, self.laid.clone());
        let ts = window.text_style();
        self.style = Some(ts.clone());
        let id = window.request_measured_layout(Style::default(), move |known, available, window, _| {
            let width = match (known.width, available.width) {
                (Some(w), _) | (None, AvailableSpace::Definite(w)) => w,
                (None, AvailableSpace::MinContent) => return wish(&header, &rows, cols, false, &ts, window.rem_size()),
                (None, AvailableSpace::MaxContent) => return wish(&header, &rows, cols, true, &ts, window.rem_size()),
            };
            // taffy asks again at the same width (its passes, and the frame's final one): laid out once per width
            if let Some(l) = laid.borrow().iter().find(|l| l.width == width) {
                return size(l.width, l.height);
            }
            let l = lay(&header, &rows, cols, dim, width, &ts, window);
            let s = size(l.width, l.height);
            laid.borrow_mut().push(l);
            s
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        self.picks.is_some().then(|| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // the width it was measured at, rounded to the pixel in the bounds it's given; else laid out at this one
        let near = |l: &Laid| (l.width - bounds.size.width).abs() < px(1.);
        if !self.laid.borrow().iter().any(near) {
            let ts = self.style.clone().unwrap_or_else(|| window.text_style());
            let l = lay(&self.header, &self.rows, self.cols(), self.dim, bounds.size.width, &ts, window);
            self.laid.borrow_mut().push(l);
        }
        let laid = self.laid.borrow();
        let Some(l) = laid.iter().find(|l| near(l)) else { return };
        let pad = rems(PAD).to_pixels(window.rem_size());
        // dd-posts: the picked cells, and each cell's place for a press to find (select.rs)
        let pick = self.picks.as_ref().and_then(|(ctx, key, _)| ctx.pick.borrow().clone().filter(|p| &p.table == key));
        let mut places: Vec<Vec<Bounds<Pixels>>> = vec![];
        for (r, row) in l.rows.iter().enumerate() {
            let mut y = bounds.top() + row.top;
            if !row.header {
                window.paint_quad(fill(Bounds::new(point(bounds.left(), y), size(bounds.size.width, px(1.))), self.edge));
                y += px(1.) + pad;
            }
            places.push(vec![]);
            for (i, cell) in row.cells.iter().enumerate() {
                let x = bounds.left() + (l.col + l.gap) * i as f32;
                let cell_bounds = Bounds::new(point(x, y), size(l.col, row.height));
                places[r].push(cell_bounds);
                if let (Some(p), Some((_, _, color))) = (&pick, &self.picks)
                    && p.has(r, i)
                {
                    let half = l.gap * 0.5;
                    let around = Bounds::from_corners(point(x - half, y - pad), point(x + l.col + half, y + row.height + pad));
                    window.paint_quad(fill(around, *color));
                }
                let align = if self.numeric.get(i).copied().unwrap_or(false) { TextAlign::Right } else { TextAlign::Left };
                let mut line_y = y;
                for line in cell {
                    let _ = line.paint(point(x, line_y), l.line_height, align, Some(cell_bounds), window, cx);
                    line_y += line.size(l.line_height).height;
                }
            }
        }
        let Some((ctx, key, _)) = self.picks.clone() else { return };
        let words: Vec<Vec<String>> =
            std::iter::once(&self.header).chain(self.rows.iter()).map(|r| r.iter().map(|w| w.to_string()).collect()).collect();
        ctx.tables.borrow_mut().insert(key.clone(), crate::select::TableMap { cells: places.clone(), words, labels: vec![] });
        if let Some(hitbox) = hitbox.clone() {
            let (c, k, cells) = (ctx.clone(), key.clone(), places.clone());
            window.on_mouse_event(move |e: &gpui::MouseDownEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Bubble && e.button == gpui::MouseButton::Left && hitbox.is_hovered(window) {
                    crate::select::press_cell(&c, &k, &cells, e.position, cx);
                }
            });
        }
        if pick.is_some_and(|p| p.dragging) {
            crate::select::follow_pick(&ctx, &key, places, window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, IntoElement, ParentElement, Render, Styled, TestAppContext, div};

    struct Host(Rc<RefCell<Vec<Laid>>>, f32);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let s = |t: &str| SharedString::from(t.to_string());
            let mut g = grid(
                vec![s("#"), s("Route"), s("Calls")],
                vec![vec![s("1"), s("threads/{id}"), s("12")], vec![s("2"), s("inbox"), s("7")]],
                vec![true, false, true],
                gpui::black(),
                gpui::black(),
            );
            g.laid = self.0.clone();
            div().w(px(self.1)).flex().flex_col().text_size(rems(0.8125)).child(g)
        }
    }

    /// One node lays the table out: a header and a row each, equal columns `GAP` apart, none under 2 rem, the rows as
    /// tall as their words and padding (and a hairline each).
    #[gpui::test]
    fn a_table_lays_out_as_one_node_with_equal_columns(cx: &mut TestAppContext) {
        for width in [600., 50.] {
            let laid: Rc<RefCell<Vec<Laid>>> = Rc::default();
            let l2 = laid.clone();
            let (_, cx) = cx.add_window_view(|_, _| Host(l2, width));
            cx.update(|window, cx| window.draw(cx).clear());
            let (rem, lh) = cx.update(|window, _| {
                let rem = window.rem_size();
                let ts = window.text_style();
                let fs = rems(0.8125).to_pixels(rem);
                (rem, ts.line_height.to_pixels(fs.into(), rem))
            });
            let all = laid.borrow();
            let l = all.iter().find(|l| l.width == px(width)).expect("laid out at the width it was given");
            assert_eq!(all.len(), 1, "only the width it was given is laid out ({width})");
            let (gap, pad, min) = (rems(GAP).to_pixels(rem), rems(PAD).to_pixels(rem), rems(MIN_COL).to_pixels(rem));
            assert_eq!(l.rows.len(), 3, "the header and two rows");
            assert!(l.rows[0].header && !l.rows[1].header);
            assert!(l.rows.iter().all(|r| r.cells.len() == 3));
            let want = ((px(width) - gap * 2.) / 3.).max(min);
            assert_eq!(l.col, want, "equal columns at {width}");
            // a row is as many lines tall as its longest cell wraps to
            let lines = |r: &Row| r.cells.iter().map(|c| c.iter().map(|l| l.wrap_boundaries().len() + 1).sum::<usize>()).max().unwrap() as f32;
            if width > 100. {
                assert!(l.rows.iter().all(|r| lines(r) == 1.), "each row on one line at {width}");
            } else {
                assert!(lines(&l.rows[0]) > 1., "a narrow column wraps its words");
            }
            assert_eq!(l.rows[0].height, lh * lines(&l.rows[0]) + pad, "the header: its lines and the room under them");
            for r in &l.rows[1..] {
                assert_eq!(r.height, px(1.) + pad + lh * lines(r) + pad, "a row: its hairline, room above and below its lines");
            }
            assert_eq!(l.rows[2].top, l.rows[0].height + l.rows[1].height);
            assert_eq!(l.height, l.rows.iter().map(|r| r.height).fold(px(0.), |a, b| a + b));
        }
    }
}
