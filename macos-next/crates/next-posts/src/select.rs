//! Selecting a post's words by drag, and copying them (VEL-101, VEL-62), as the Mac app's posts are selectable text:
//! a press on a post's words starts a selection there, a drag carries it across the post's paragraphs, headings, list
//! items and quotes (one post at a time), ⇧ and a press moves its end; a press anywhere else lets it go. The app's ⌘C
//! copies it: each run's part, a new line between runs (`ThreadView::selected_text`).
//!
//! Each run of words (text.rs's `rich`) says where it was laid out as it's painted (`Run`), paints its part of the
//! selection behind its words, and the run a drag started in follows the pointer anywhere in the window until the
//! button comes up.
//!
//! A table's cells pick as the Mac's TablePicks do: a drag across a table picks the block of cells between where it
//! started and where it is, header included; ⌘C copies them as rows of tab-separated cells (grid.rs paints them).

use std::ops::Range;
use std::rc::Rc;

use gpui::{App, Bounds, DispatchPhase, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, TextLayout, Window, canvas, prelude::*, px};

use crate::ctx::PostCtx;

/// A run of words as it was last painted: its post, its place in the post (text.rs's region: block × 1000 + its
/// place in the block), its layout and its words.
#[derive(Clone)]
pub struct Run {
    pub post: String,
    pub region: usize,
    pub layout: TextLayout,
    pub text: String,
}

/// What's selected: in one post, from where the press was (`anchor`) to where the pointer is (`head`), each a run's
/// region and a byte in its words.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub post: String,
    pub anchor: (usize, usize),
    pub head: (usize, usize),
    /// the button's still down: the head follows the pointer
    pub dragging: bool,
}

impl Selection {
    /// its start and end, in the post's order
    pub fn span(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The part of a run (`region` in `post`, its words `len` bytes) that's selected.
    pub fn part(&self, post: &str, region: usize, len: usize) -> Option<Range<usize>> {
        if post != self.post {
            return None;
        }
        let ((r0, i0), (r1, i1)) = self.span();
        if region < r0 || region > r1 {
            return None;
        }
        let a = if region == r0 { i0.min(len) } else { 0 };
        let b = if region == r1 { i1.min(len) } else { len };
        (a < b).then_some(a..b)
    }
}

/// The selected words: each run's part, in the post's order, a new line between runs.
pub fn text(sel: &Selection, runs: &[(usize, String)]) -> String {
    let mut runs: Vec<&(usize, String)> = runs.iter().collect();
    runs.sort_by_key(|x| x.0);
    runs.dedup_by_key(|x| x.0);
    runs.iter()
        .filter_map(|(r, t)| sel.part(&sel.post, *r, t.len()).and_then(|range| t.get(range)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Where in a post's words a point is: the run under it, else the nearest above or below it (its start or its end).
pub fn hit(runs: &[Run], post: &str, at: Point<Pixels>) -> Option<(usize, usize)> {
    let mut best: Option<(&Run, Pixels)> = None;
    for r in runs.iter().filter(|r| r.post == post) {
        let b = r.layout.bounds();
        let d = if at.y < b.top() { b.top() - at.y } else if at.y > b.bottom() { at.y - b.bottom() } else { px(0.) };
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((r, d));
        }
    }
    let (r, _) = best?;
    let b = r.layout.bounds();
    let ix = if at.y < b.top() {
        0
    } else if at.y > b.bottom() {
        r.text.len()
    } else {
        match r.layout.index_for_position(at) {
            Ok(i) | Err(i) => i,
        }
    };
    Some((r.region, ix.min(r.text.len())))
}

/// The rects a part of a run covers, a line at a time: its first line from where it starts, its last to where it
/// ends, the lines between the run's width.
pub fn rects(layout: &TextLayout, part: Range<usize>) -> Vec<Bounds<Pixels>> {
    let (Some(a), Some(b)) = (layout.position_for_index(part.start), layout.position_for_index(part.end)) else { return vec![] };
    let (whole, lh) = (layout.bounds(), layout.line_height());
    let line = |x0: Pixels, x1: Pixels, y: Pixels| Bounds::from_corners(gpui::point(x0, y), gpui::point(x1.max(x0 + px(2.)), y + lh));
    if a.y == b.y {
        return vec![line(a.x, b.x, a.y)];
    }
    let mut out = vec![line(a.x, whole.right(), a.y)];
    let mut y = a.y + lh;
    while y < b.y - px(0.5) {
        out.push(line(whole.left(), whole.right(), y));
        y += lh;
    }
    out.push(line(whole.left(), b.x, b.y));
    out
}

/// Starts a selection at a press on a run (⇧: the open one's end moves there), a drag carrying it.
pub fn press(ctx: &Rc<PostCtx>, post: &str, e: &MouseDownEvent, cx: &mut App) {
    let at = hit(&ctx.runs.borrow(), post, e.position);
    let Some(at) = at else { return };
    {
        let mut sel = ctx.selection.borrow_mut();
        match sel.as_mut().filter(|s| e.modifiers.shift && s.post == post) {
            Some(s) => {
                s.head = at;
                s.dragging = true;
            }
            None => *sel = Some(Selection { post: post.to_string(), anchor: at, head: at, dragging: true }),
        }
    }
    (ctx.redraw)(cx);
}

/// Lets go of the selection and a table's pick (a press elsewhere), drawing again if there was one.
pub fn clear(ctx: &Rc<PostCtx>, cx: &mut App) {
    let had = ctx.selection.borrow_mut().take().is_some();
    let picked = ctx.pick.borrow_mut().take().is_some();
    if had || picked {
        (ctx.redraw)(cx);
    }
}

/// A table's cells as last painted (grid.rs, table.rs): each row's cells' bounds, the header's first, and their words.
#[derive(Clone, Debug, Default)]
pub struct TableMap {
    pub cells: Vec<Vec<Bounds<Pixels>>>,
    pub words: Vec<Vec<String>>,
    /// what VoiceOver reads for each, if not its words ("Column: value", table.rs)
    pub labels: Vec<Vec<String>>,
}

/// The cells a drag across a table picked: its key (`{post}-b{block}`), from the cell it started on to the one it's
/// on, each (row, column), the header row 0.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub table: String,
    pub from: (usize, usize),
    pub to: (usize, usize),
    pub dragging: bool,
    /// the pointer has moved to another cell since the press: a press alone picks nothing
    pub moved: bool,
}

impl Pick {
    pub fn rows(&self) -> std::ops::RangeInclusive<usize> {
        self.from.0.min(self.to.0)..=self.from.0.max(self.to.0)
    }

    pub fn cols(&self) -> std::ops::RangeInclusive<usize> {
        self.from.1.min(self.to.1)..=self.from.1.max(self.to.1)
    }

    pub fn has(&self, row: usize, col: usize) -> bool {
        self.rows().contains(&row) && self.cols().contains(&col)
    }
}

/// a post's tables' nodes for VoiceOver (VEL-62): 100_000_000 up, under the tree's scope (next-ui's SCOPE)
pub const A_TABLE0: u64 = 100_000_000;

/// The node of post `ix`'s table `t` (its `t`th), of its row `r`, or of that row's cell `c`: tables 2_000 ids apart
/// (rows 40 apart, at most 48 rows and 39 cells a row), posts 20_000.
pub fn table_node(ix: usize, t: usize, at: Option<(usize, Option<usize>)>) -> u64 {
    let base = A_TABLE0 + ix as u64 * 20_000 + t.min(9) as u64 * 2_000;
    match at {
        None => base,
        Some((r, None)) => base + 1 + r.min(48) as u64 * 40,
        Some((r, Some(c))) => base + 2 + r.min(48) as u64 * 40 + c.min(38) as u64,
    }
}

/// The picked cells as rows of tab-separated words (a tab or new line in a cell a space), as TablePicks copies them.
pub fn tsv(words: &[Vec<String>], pick: &Pick) -> String {
    pick.rows()
        .filter_map(|r| words.get(r))
        .map(|row| pick.cols().map(|c| row.get(c).map(|w| w.replace(['\t', '\n'], " ")).unwrap_or_default()).collect::<Vec<_>>().join("\t"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The cell nearest a point: the row it's level with (else the nearest), then that row's column it's over (else the
/// nearest).
pub fn cell_at(cells: &[Vec<Bounds<Pixels>>], at: Point<Pixels>) -> Option<(usize, usize)> {
    let away = |lo: Pixels, hi: Pixels, v: Pixels| if v < lo { lo - v } else if v > hi { v - hi } else { px(0.) };
    let row = (0..cells.len()).filter(|r| !cells[*r].is_empty()).min_by_key(|r| away(cells[*r][0].top(), cells[*r][0].bottom(), at.y))?;
    let col = (0..cells[row].len()).min_by_key(|c| away(cells[row][*c].left(), cells[row][*c].right(), at.x))?;
    Some((row, col))
}

/// A press on a table's cells, painted at `cells`: a pick starts there (any words' selection let go).
pub fn press_cell(ctx: &Rc<PostCtx>, table: &str, cells: &[Vec<Bounds<Pixels>>], at: Point<Pixels>, cx: &mut App) {
    let Some(c) = cell_at(cells, at) else { return };
    ctx.selection.borrow_mut().take();
    *ctx.pick.borrow_mut() = Some(Pick { table: table.to_string(), from: c, to: c, dragging: true, moved: false });
    (ctx.redraw)(cx);
}

/// While a drag across `table` is on: its pick follows the pointer to the cell nearest it, until the button comes up
/// (a press with no move picks nothing).
pub fn follow_pick(ctx: &Rc<PostCtx>, table: &str, cells: Vec<Vec<Bounds<Pixels>>>, window: &mut Window) {
    let (c1, t1) = (ctx.clone(), table.to_string());
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
        if phase != DispatchPhase::Bubble || e.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let at = cell_at(&cells, e.position);
        let moved = match (c1.pick.borrow_mut().as_mut(), at) {
            (Some(p), Some(at)) if p.dragging && p.table == t1 && p.to != at => {
                p.to = at;
                p.moved = true;
                true
            }
            _ => false,
        };
        if moved {
            (c1.redraw)(cx);
        }
    });
    let c2 = ctx.clone();
    window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
        if phase != DispatchPhase::Bubble || e.button != MouseButton::Left {
            return;
        }
        let keep = match c2.pick.borrow_mut().as_mut() {
            Some(p) => {
                p.dragging = false;
                p.moved
            }
            None => true,
        };
        if !keep {
            c2.pick.borrow_mut().take();
        }
        (c2.redraw)(cx);
    });
}

/// Behind a run's words: says where it was laid out (for `hit`), paints its part of the selection, and, in the run a
/// drag started in, follows the pointer until the button comes up.
pub fn behind(ctx: &Rc<PostCtx>, post: &str, region: usize, layout: TextLayout, text: String, color: Hsla) -> impl IntoElement + use<> {
    let (ctx, post) = (ctx.clone(), post.to_string());
    canvas(
        |_, _, _| {},
        move |_, _, window: &mut Window, _| {
            ctx.runs.borrow_mut().push(Run { post: post.clone(), region, layout: layout.clone(), text: text.clone() });
            let sel = ctx.selection.borrow().clone();
            let Some(sel) = sel else { return };
            if let Some(part) = sel.part(&post, region, text.len()) {
                for r in rects(&layout, part) {
                    window.paint_quad(gpui::fill(r, color));
                }
            }
            if !(sel.dragging && sel.post == post && sel.anchor.0 == region) {
                return;
            }
            let (c1, p1) = (ctx.clone(), post.clone());
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble || e.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let at = hit(&c1.runs.borrow(), &p1, e.position);
                let moved = match (c1.selection.borrow_mut().as_mut(), at) {
                    (Some(s), Some(at)) if s.dragging && s.head != at => {
                        s.head = at;
                        true
                    }
                    _ => false,
                };
                if moved {
                    (c1.redraw)(cx);
                }
            });
            let c2 = ctx.clone();
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble || e.button != MouseButton::Left {
                    return;
                }
                let empty = match c2.selection.borrow_mut().as_mut() {
                    Some(s) => {
                        s.dragging = false;
                        s.is_empty()
                    }
                    None => false,
                };
                // a press with no drag selects nothing
                if empty {
                    c2.selection.borrow_mut().take();
                }
                (c2.redraw)(cx);
            });
        },
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(anchor: (usize, usize), head: (usize, usize)) -> Selection {
        Selection { post: "post_1".into(), anchor, head, dragging: false }
    }

    /// A selection's part of each run, either way it was dragged: its first run from where it starts, the runs
    /// between whole, its last to where it ends; another post's runs, or runs outside it, none.
    #[test]
    fn each_run_has_its_part_of_a_selection_either_way_it_was_dragged() {
        for s in [sel((0, 3), (2000, 4)), sel((2000, 4), (0, 3))] {
            assert_eq!(s.part("post_1", 0, 10), Some(3..10));
            assert_eq!(s.part("post_1", 1000, 7), Some(0..7));
            assert_eq!(s.part("post_1", 2000, 9), Some(0..4));
            assert_eq!(s.part("post_1", 3000, 9), None);
            assert_eq!(s.part("post_2", 0, 10), None);
        }
        assert_eq!(sel((0, 5), (0, 2)).part("post_1", 0, 10), Some(2..5));
        assert!(sel((0, 5), (0, 5)).is_empty() && sel((0, 5), (0, 5)).part("post_1", 0, 10).is_none());
    }

    /// A pick is the block between its corners, either way it was dragged; it copies as tab-separated rows, a tab or
    /// a new line in a cell a space.
    #[test]
    fn a_tables_pick_is_the_block_between_its_corners_and_copies_tab_separated() {
        let words: Vec<Vec<String>> = [["Check", "Result", "Note"], ["iOS", "pass", "a\tb"], ["Mac", "fail", "c"]]
            .iter()
            .map(|r| r.iter().map(|w| w.to_string()).collect())
            .collect();
        let p = Pick { table: "post_1-b0".into(), from: (2, 2), to: (1, 1), dragging: false, moved: true };
        assert!(p.has(1, 1) && p.has(2, 2) && !p.has(0, 1) && !p.has(1, 0));
        assert_eq!(tsv(&words, &p), "pass\ta b\nfail\tc");
        let all = Pick { from: (0, 0), to: (2, 2), ..p.clone() };
        assert_eq!(tsv(&words, &all), "Check\tResult\tNote\niOS\tpass\ta b\nMac\tfail\tc");
        let b = |x: f32, y: f32| Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(50.), px(20.)));
        let cells = vec![vec![b(0., 0.), b(60., 0.)], vec![b(0., 25.), b(60., 25.)]];
        assert_eq!(cell_at(&cells, gpui::point(px(70.), px(30.))), Some((1, 1)));
        assert_eq!(cell_at(&cells, gpui::point(px(-40.), px(-40.))), Some((0, 0)), "past its edge: the nearest");
    }

    /// The copied words: each run's part in the post's order, a new line between them, each run once.
    #[test]
    fn the_copied_words_are_each_runs_part_a_line_apart() {
        let runs = [(1000, "second para".to_string()), (0, "first line".to_string()), (1000, "second para".to_string())];
        assert_eq!(text(&sel((0, 6), (1000, 6)), &runs), "line\nsecond");
        assert_eq!(text(&sel((1000, 7), (1000, 11)), &runs), "para");
    }
}
