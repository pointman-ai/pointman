//! A table in a post, as the Mac app draws one (PostTables.swift's `PostTable`, VEL-122): the header semibold on a light
//! strip, a hairline under each row, a rounded edge round it, each column as wide as its cells up to 24 em, past which
//! they wrap. In a narrower post the widest columns give way first, never narrower than their longest word; past that,
//! a table in a post's words stacks its rows (the first cell semibold, then "Header: value" lines), and a table block
//! (`scrolls`) keeps its widths, wider than its parent, for the parent to scroll sideways. Its cells are markdown (bold,
//! code, links, @names): a press on a link opens it, anywhere else a drag picks cells (select.rs). One measured element,
//! laid out once a width, as grid.rs is (VEL-61); its parent lays it out `flex_col` and `items_start`, so it's measured
//! in the parent's width and can answer narrower (as wide as its cells) or, scrolling, wider.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, BorderStyle, Bounds, Corners, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, Pixels, Point, SharedString,
    Size, Style, TextAlign, TextRun, TextStyle, Window, WrappedLine, fill, outline, point, px, size,
};
use next_theme::Palette;
use next_theme::tokens::{Fill, Radius, Space};

use crate::ctx::{PostCtx, PostEvent};
use crate::md::{Align, Inline};
use crate::text::{Base, hsla, runs, with_alpha};

/// how wide a column grows before its cells wrap: in ems, and at most (TableCell.wrapAt and .widest, on the Mac)
const WRAP_EMS: f32 = 24.;
const WIDEST: f32 = 480.;

pub struct Table {
    t: Rc<Spec>,
    /// its key in the post's state (`{post}-b{block}…`): its pick, and its cells for VoiceOver
    key: String,
    laid: Rc<RefCell<Vec<Laid>>>,
    style: Option<TextStyle>,
}

/// What it draws, shared with taffy's measure (which runs after the element is gone).
struct Spec {
    header: Vec<Inline>,
    rows: Vec<Vec<Inline>>,
    align: Vec<Align>,
    p: Palette,
    scrolls: bool,
    ctx: Rc<PostCtx>,
}

/// A table of `header` and `rows` (as many cells each), its columns lined up by `align`. `scrolls`: too wide to fit,
/// it keeps its columns' widths (in a row that scrolls sideways); else it stacks its rows.
pub fn table(header: Vec<Inline>, rows: Vec<Vec<Inline>>, align: Vec<Align>, p: &Palette, ctx: &Rc<PostCtx>, key: String, scrolls: bool) -> Table {
    let t = Rc::new(Spec { header, rows, align, p: p.clone(), scrolls, ctx: ctx.clone() });
    Table { t, key, laid: Rc::default(), style: None }
}

/// A run of words in the table: a cell, or a line of a stacked row.
struct Piece {
    /// from the table's top left
    at: Point<Pixels>,
    /// the width it's lined up in
    width: Pixels,
    line: WrappedLine,
    align: TextAlign,
    links: Vec<(Range<usize>, String)>,
}

/// The table as laid out to fit one width.
struct Laid {
    fit: Pixels,
    size: Size<Pixels>,
    stacked: bool,
    line_height: Pixels,
    /// each row's top and height, the header's first (stacked: no header)
    rows: Vec<(Pixels, Pixels)>,
    /// each column's left and width (stacked: one, the whole width)
    cols: Vec<(Pixels, Pixels)>,
    /// each row's pieces: a grid's, a cell a column
    pieces: Vec<Vec<Piece>>,
    /// what each cell says, for a pick's copy, and what VoiceOver reads ("Column: value")
    words: Vec<Vec<String>>,
    labels: Vec<Vec<String>>,
}

fn sum(v: &[Pixels]) -> Pixels {
    v.iter().fold(px(0.), |a, b| a + *b)
}

/// The columns' widths in `fit` (TableLayout.widths): each as wide as its widest cell (`natural`), or, too wide for
/// that, the widest giving way first, down to their `floors`.
fn widths(natural: &[Pixels], floors: &[Pixels], fit: Pixels) -> Vec<Pixels> {
    let capped = |m: Pixels| natural.iter().zip(floors).map(|(n, f)| (*n).min(m.max(*f))).collect::<Vec<_>>();
    if sum(natural) <= fit {
        return natural.to_vec();
    }
    let (mut lo, mut hi) = (px(0.), natural.iter().copied().fold(px(0.), Pixels::max));
    for _ in 0..20 {
        let mid = (lo + hi) / 2.;
        if sum(&capped(mid)) <= fit { lo = mid } else { hi = mid }
    }
    capped(lo.floor())
}

fn lay(t: &Spec, fit: Pixels, ts: &TextStyle, window: &mut Window) -> Laid {
    let rem = window.rem_size();
    let font_size = ts.font_size.to_pixels(rem);
    let lh = ts.line_height.to_pixels(font_size.into(), rem);
    let (hpad, vpad) = (px(Space::S), px(Space::XS));
    let shape = |text: &str, runs: &[TextRun], wrap: Option<Pixels>, window: &mut Window| {
        window.text_system().shape_text(SharedString::from(text.to_string()), font_size, runs, wrap, None).ok().and_then(|l| l.into_iter().next())
    };
    let lines = |l: &WrappedLine| (l.wrap_boundaries().len() + 1) as f32;
    let links = |inl: &Inline, at: usize| -> Vec<(Range<usize>, String)> {
        inl.spans.iter().filter_map(|s| crate::ring::target(&s.kind).map(|t| (s.range.start + at..s.range.end + at, t))).collect()
    };
    let (base, bold) = (Base::new(&t.p), Base::new(&t.p).bold());
    let all: Vec<(bool, &[Inline])> = std::iter::once((true, t.header.as_slice())).chain(t.rows.iter().map(|r| (false, r.as_slice()))).collect();
    let n = t.header.len();
    // each column's widest (a cell on one line, padded, up to the cap) and narrowest (its longest word)
    let cap = (font_size * WRAP_EMS).min(px(WIDEST));
    let (mut natural, mut floors) = (vec![px(0.); n], vec![px(0.); n]);
    for (head, cells) in &all {
        for (c, inl) in cells.iter().enumerate().take(n) {
            let Some(line) = shape(&inl.text, &runs(inl, if *head { &bold } else { &base }, &t.p, &t.ctx.me), None, window) else { continue };
            natural[c] = natural[c].max((line.unwrapped_layout.width + hpad * 2.).min(cap).ceil());
            let mut start = None;
            for (i, ch) in inl.text.char_indices().chain([(inl.text.len(), ' ')]) {
                match (ch.is_whitespace(), start) {
                    (false, None) => start = Some(i),
                    (true, Some(s)) => {
                        let word = line.unwrapped_layout.x_for_index(i) - line.unwrapped_layout.x_for_index(s);
                        floors[c] = floors[c].max((word + hpad * 2. + px(1.)).ceil());
                        start = None;
                    }
                    _ => {}
                }
            }
        }
    }
    let narrowest: Vec<Pixels> = natural.iter().zip(&floors).map(|(a, b)| (*a).min(*b)).collect();
    let stacked = !t.scrolls && sum(&narrowest) > fit;
    let mut l = Laid { fit, size: size(px(0.), px(0.)), stacked, line_height: lh, rows: vec![], cols: vec![], pieces: vec![], words: vec![], labels: vec![] };
    let mut top = px(0.);
    if stacked {
        // a block a row: its first cell semibold, then "Header: value" lines (PostTable.stacked)
        let wrap = (fit - hpad * 2.).max(px(1.));
        l.cols = vec![(px(0.), fit)];
        for row in &t.rows {
            let (mut y, mut pieces, mut said) = (top + hpad, vec![], vec![]);
            for (c, inl) in row.iter().enumerate().filter(|(_, i)| !i.text.is_empty()) {
                let head = t.header.get(c).map(|h| h.text.as_str()).filter(|h| !h.is_empty() && c > 0);
                let prefix = head.map(|h| format!("{h}: ")).unwrap_or_default();
                let mut r = if prefix.is_empty() { vec![] } else { runs(&Inline { text: prefix.clone(), spans: vec![] }, &base.clone().color(t.p.dim), &t.p, &t.ctx.me) };
                r.extend(runs(inl, if c == 0 { &bold } else { &base }, &t.p, &t.ctx.me));
                let text = format!("{prefix}{}", inl.text);
                let Some(line) = shape(&text, &r, Some(wrap), window) else { continue };
                let h = lh * lines(&line);
                pieces.push(Piece { at: point(hpad, y), width: wrap, line, align: TextAlign::Left, links: links(inl, prefix.len()) });
                said.push(text);
                y += h + px(Space::XS);
            }
            let height = (y - px(Space::XS) - top + hpad).max(lh + hpad * 2.);
            l.rows.push((top, height));
            l.pieces.push(pieces);
            l.words.push(vec![said.join(", ")]);
            top += height;
        }
        l.labels = l.words.clone();
        l.size = size(fit, top);
        return l;
    }
    let widths = if t.scrolls && sum(&narrowest) > fit { natural } else { widths(&natural, &floors, fit) };
    let mut x = px(0.);
    for w in &widths {
        l.cols.push((x, *w));
        x += *w;
    }
    for (r, (head, cells)) in all.iter().enumerate() {
        let (mut pieces, mut height) = (vec![], lh + vpad * 2.);
        for (c, (left, w)) in l.cols.iter().enumerate() {
            let inl = cells.get(c).cloned().unwrap_or_default();
            let wrap = *w - hpad * 2.;
            let Some(line) = shape(&inl.text, &runs(&inl, if *head { &bold } else { &base }, &t.p, &t.ctx.me), Some(wrap), window) else { continue };
            height = height.max(lh * lines(&line) + vpad * 2.);
            let align = match t.align.get(c) {
                Some(Align::Center) => TextAlign::Center,
                Some(Align::Trailing) => TextAlign::Right,
                _ => TextAlign::Left,
            };
            pieces.push(Piece { at: point(*left + hpad, top + vpad), width: wrap, line, align, links: links(&inl, 0) });
        }
        let words: Vec<String> = (0..n).map(|c| cells.get(c).map(|i| i.text.clone()).unwrap_or_default()).collect();
        let column = |c: usize| t.header.get(c).map(|h| h.text.as_str()).filter(|h| !h.is_empty() && r > 0);
        l.labels.push(words.iter().enumerate().map(|(c, w)| column(c).map_or(w.clone(), |h| format!("{h}: {w}"))).collect());
        l.words.push(words);
        l.rows.push((top, height));
        l.pieces.push(pieces);
        top += height;
    }
    l.size = size(x, top);
    l
}

impl IntoElement for Table {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for Table {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, _: &mut App) -> (LayoutId, ()) {
        let (spec, laid, ts) = (self.t.clone(), self.laid.clone(), window.text_style());
        self.style = Some(ts.clone());
        let id = window.request_measured_layout(Style::default(), move |known, available, window, _| {
            let fit = match (known.width, available.width) {
                (Some(w), _) | (None, AvailableSpace::Definite(w)) => w,
                (None, AvailableSpace::MaxContent) => Pixels::MAX,
                // stacked, or scrolled, it fits any width
                (None, AvailableSpace::MinContent) => return size(px(0.), px(0.)),
            };
            if let Some(l) = laid.borrow().iter().find(|l| l.fit == fit) {
                return l.size;
            }
            let l = lay(&spec, fit, &ts, window);
            let s = l.size;
            laid.borrow_mut().push(l);
            s
        });
        (id, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, _: &mut App) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        // the layout it was measured at, its size the bounds it's given; else laid out at their width
        let near = |l: &Laid| (l.size.width - bounds.size.width).abs() < px(1.);
        let found = self.laid.borrow().iter().rposition(near);
        if found.is_none() {
            let ts = self.style.clone().unwrap_or_else(|| window.text_style());
            let l = lay(&self.t, bounds.size.width, &ts, window);
            self.laid.borrow_mut().push(l);
        }
        let all = self.laid.borrow();
        let Some(l) = found.map_or(all.last(), |i| all.get(i)) else { return };
        let (p, ctx, o) = (&self.t.p, self.t.ctx.clone(), bounds.origin);
        let (r, width) = (px(Radius::CONTROL), l.size.width);
        let edge = hsla(p.edge);
        // the header's strip, its top corners the table's (PostTable's TableCell background)
        if let (false, Some((_, h))) = (l.stacked, l.rows.first()) {
            let corners = Corners { top_left: r, top_right: r, bottom_left: px(0.), bottom_right: px(0.) };
            let strip = if l.rows.len() == 1 { Corners::all(r) } else { corners };
            window.paint_quad(fill(Bounds::new(o, size(width, *h)), hsla(with_alpha(p.text, Fill::CARD))).corner_radii(strip));
        }
        let pick = ctx.pick.borrow().clone().filter(|pk| pk.table == self.key && !l.stacked);
        let mut places: Vec<Vec<Bounds<Pixels>>> = vec![];
        for (ri, (top, h)) in l.rows.iter().enumerate() {
            places.push(l.cols.iter().map(|(x, w)| Bounds::new(o + point(*x, *top), size(*w, *h))).collect());
            for (ci, b) in places[ri].iter().enumerate() {
                if pick.as_ref().is_some_and(|pk| pk.has(ri, ci)) {
                    window.paint_quad(fill(*b, hsla(with_alpha(p.accent, 0.25))));
                }
            }
            if ri + 1 < l.rows.len() {
                window.paint_quad(fill(Bounds::new(o + point(px(0.), *top + *h - px(1.)), size(width, px(1.))), edge));
            }
        }
        // the link h/l have ringed on this post, if it's in a cell (text.rs's `rich` rings the rest)
        let ringed = ctx.ring.borrow().as_ref().and_then(|(post, item)| {
            self.key.starts_with(&format!("{post}-")).then(|| item.strip_prefix("words ").map(str::to_string)).flatten()
        });
        for piece in l.pieces.iter().flatten() {
            let at = o + piece.at;
            let b = Some(Bounds::new(at, size(piece.width, l.line_height)));
            let _ = piece.line.paint_background(at, l.line_height, piece.align, b, window, cx);
            let _ = piece.line.paint(at, l.line_height, piece.align, b, window, cx);
            let Some((range, _)) = piece.links.iter().find(|(_, t)| ringed.as_deref() == Some(t.as_str())) else { continue };
            let (Some(a), Some(z)) = (piece.line.position_for_index(range.start, l.line_height), piece.line.position_for_index(range.end, l.line_height)) else { continue };
            let z = if z.y == a.y { z } else { point(piece.width, z.y) };
            let ring = Bounds::from_corners(at + point(a.x - px(2.), a.y), at + point(z.x + px(2.), z.y + l.line_height));
            ctx.rects.borrow_mut().insert(crate::ring::A_RING, ring);
            window.paint_quad(outline(ring, p.accent, BorderStyle::Solid).border_widths(px(2.)).corner_radii(px(4.)));
        }
        window.paint_quad(outline(Bounds::new(o, l.size), edge, BorderStyle::Solid).border_widths(px(1.)).corner_radii(r));
        // stacked, a row is one cell (as VoiceOver reads it, PostTable.stacked's .combine)
        let cells = if l.stacked { places.iter().map(|r| vec![r[0]]).collect() } else { places.clone() };
        ctx.tables.borrow_mut().insert(self.key.clone(), crate::select::TableMap { cells: cells.clone(), words: l.words.clone(), labels: l.labels.clone() });
        // a press on a link opens it; anywhere else in a grid, it starts a pick
        let links: Vec<(Point<Pixels>, WrappedLine, Vec<(Range<usize>, String)>)> =
            l.pieces.iter().flatten().filter(|pc| !pc.links.is_empty()).map(|pc| (o + pc.at, pc.line.clone(), pc.links.clone())).collect();
        let (c, key, hitbox, lh, picks) = (ctx.clone(), self.key.clone(), hitbox.clone(), l.line_height, !l.stacked);
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || !hitbox.is_hovered(window) {
                return;
            }
            for (at, line, targets) in &links {
                let Ok(ix) = line.index_for_position(e.position - *at, lh) else { continue };
                if let Some((_, t)) = targets.iter().find(|(r, _)| r.contains(&ix)) {
                    c.emit(PostEvent::Open(t.clone()), cx);
                    cx.stop_propagation();
                    return;
                }
            }
            if picks {
                crate::select::press_cell(&c, &key, &cells, e.position, cx);
            }
        });
        if pick.is_some_and(|pk| pk.dragging) {
            crate::select::follow_pick(&ctx, &self.key, places, window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The columns: each its widest cell when the table fits; else the widest gives way first, none under its longest
    /// word; and at their floors when even that doesn't fit (the caller stacks or scrolls then).
    #[test]
    fn the_widest_column_gives_way_first() {
        let (natural, floors) = ([px(60.), px(300.), px(80.)], [px(40.), px(90.), px(50.)]);
        assert_eq!(widths(&natural, &floors, px(500.)), natural, "it fits: every column at its widest");
        let w = widths(&natural, &floors, px(300.));
        assert!(sum(&w) <= px(300.) && sum(&w) > px(295.), "fills the width: {w:?}");
        assert_eq!((w[0], w[2]), (px(60.), px(80.)), "the narrow ones keep their widths");
        assert_eq!(widths(&natural, &floors, px(150.)), [px(40.), px(90.), px(50.)], "too narrow: every column at its floor");
    }

    /// VEL-122: a pipe table in a post's words is drawn as a table between its paragraphs, its columns as wide as their
    /// cells, VoiceOver reading "Column: value"; a press on a link in a cell opens it; a wide one is a grid while its
    /// longest words fit, and in a narrow window stacks its rows, each one cell for VoiceOver.
    #[gpui::test]
    fn a_table_in_a_posts_words(cx: &mut gpui::TestAppContext) {
        use gpui::{Modifiers, VisualTestContext};
        cx.update(|cx| next_theme::install(cx, "day"));
        let words = "Before the table.\n\n| Check | Result |\n|---|---|\n| Captions over the borders | on top at every caption |\n| Sound | [same](https://example.org/sound) |\n\nAfter the table.";
        let wide = "| Agent | Branch | Tests | Summary | Note |\n|---|---|--:|---|---|\n| chatblocks | loupe/chatblocks | 2,410 | core, MCP and prompting, all of it run again after the rebase | the apps' half is drawn in the post above this one |";
        let mut f = next_board::FixtureBoard::new();
        for (id, md) in [("post_79221", words), ("post_79222", wide)] {
            f.arrive(serde_json::from_value(serde_json::json!({"id": id, "thread": {"id": "thr_30003"}, "author": {"id": "mem_20805", "name": "velocity"},
                "createdAt": "2026-11-13T05:00:00Z", "blocks": [{"text": {"markdown": md}}]})).unwrap());
        }
        let board: next_board::SharedBoard = Rc::new(RefCell::new(f));
        let (view, cx) = cx.add_window_view(|_, cx| crate::ThreadView::new(board, "thr_30003", cx));
        let opened = Rc::new(RefCell::new(vec![]));
        let seen = opened.clone();
        view.update(cx, |v, _| v.on_event(move |e, _| if let PostEvent::Open(l) = e { seen.borrow_mut().push(l) }));
        let draw = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        };
        let map = |cx: &mut VisualTestContext, key: &str| view.read_with(cx, |v, _| v.ctx().tables.borrow().get(key).cloned()).expect(key);
        cx.simulate_resize(size(px(900.), px(900.)));
        draw(cx);
        let t = map(cx, "post_79221-b0-t1");
        assert_eq!(t.words, [["Check", "Result"], ["Captions over the borders", "on top at every caption"], ["Sound", "same"]]);
        assert_eq!(t.labels[2], ["Check: Sound", "Result: same"], "VoiceOver says each cell's column");
        assert!(t.cells[0][0].size.width != t.cells[0][1].size.width, "columns as wide as their cells: {:?}", t.cells[0]);
        // where the paragraphs' words were painted (select.rs's runs, as the pointer finds them)
        let at = |cx: &mut VisualTestContext, w: &str| {
            view.read_with(cx, |v, _| v.ctx().runs.borrow().iter().find(|r| r.post == "post_79221" && r.text == w).map(|r| r.layout.bounds())).expect(w)
        };
        let (before, after) = (at(cx, "Before the table."), at(cx, "After the table."));
        assert!(before.bottom() <= t.cells[0][0].top() && t.cells[2][0].bottom() <= after.top(), "between its paragraphs: {before:?}, {:?}, {after:?}", t.cells);
        let link = t.cells[2][1].origin + point(px(Space::S + 6.), px(Space::XS + 6.));
        cx.simulate_mouse_down(link, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(link, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert_eq!(*opened.borrow(), ["https://example.org/sound"], "a press on a cell's link opens it");
        let w = map(cx, "post_79222-b0-t0");
        assert_eq!((w.cells.len(), w.cells[0].len()), (2, 5), "room for its longest words: a grid, its header and row");
        let cols: Vec<_> = w.cells[0].iter().map(|b| b.size.width).collect();
        assert!(cols[3] < px(WRAP_EMS * 14.) && cols[4] < px(WRAP_EMS * 14.), "its two long columns gave way, under 24 em: {cols:?}");
        cx.simulate_resize(size(px(360.), px(900.)));
        draw(cx);
        let w = map(cx, "post_79222-b0-t0");
        assert_eq!((w.cells.len(), w.cells[0].len()), (1, 1), "narrow: its row stacked, one cell for VoiceOver");
        assert_eq!(w.labels[0][0], "chatblocks, Branch: loupe/chatblocks, Tests: 2,410, Summary: core, MCP and prompting, all of it run again after the rebase, Note: the apps' half is drawn in the post above this one");
    }
}
