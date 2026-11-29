//! Text that doesn't fit ends in "…" at the edge (VEL-65), with vendored GPUI's text element: a one-line `truncate()`
//! in a column narrower than its row, and the last line of any `line_clamp(n)`, plain or styled. The test platform's
//! text system gives every character one width, so the cuts are exact.

use gpui::{
    AvailableSpace, FontWeight, HighlightStyle, IntoElement, ParentElement, Styled, StyledText, TestAppContext,
    TextLayout, VisualTestContext, div, point, px, size,
};

const WORDS: &str = "Orchestration and planning for the velocity features, the terminal, the panels and the rest of it.";

/// Draws `element` once in a window `width` wide, and gives the text's lines and each one's width as drawn.
fn draw(cx: &mut VisualTestContext, layout: &TextLayout, width: f32, element: impl IntoElement + 'static) -> (Vec<String>, Vec<f32>) {
    let mut element = Some(element);
    cx.draw(point(px(0.), px(0.)), size(AvailableSpace::Definite(px(width)), AvailableSpace::MinContent), move |_, _| {
        element.take().expect("drawn once").into_any_element()
    });
    let lines: Vec<String> = layout.wrapped_text().lines().map(str::to_string).collect();
    let widths = cx.update(|window, _| {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        lines
            .iter()
            .map(|l| f32::from(window.text_system().layout_line(l, font_size, &[style.to_run(l.len())], None).width))
            .collect()
    });
    (lines, widths)
}

/// The thread list's second line, the sidebar's rows and the toolbar's title: one line, in a column beside a fixed
/// one, cut at that column's edge. GPUI kept the text's first layout, measured before its column's width was known,
/// so the line ran under the edge, clipped mid-word with no "…".
#[gpui::test]
fn a_one_line_truncate_ends_in_an_ellipsis_at_its_columns_edge(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let text = StyledText::new(WORDS);
    let layout = text.layout().clone();
    let row = div()
        .flex()
        .flex_row()
        .w(px(300.))
        .child(div().flex_1().min_w_0().truncate().child(text))
        .child(div().flex_none().w(px(100.)).h(px(10.)));
    let (lines, widths) = draw(cx, &layout, 300., row);
    assert_eq!(lines.len(), 1, "one line: {lines:?}");
    assert!(lines[0].ends_with('…'), "it ends in an ellipsis: {lines:?}");
    assert!(widths[0] <= 200., "it fits the 200 px its column has, not the row's 300: {widths:?} {lines:?}");
    assert!(WORDS.starts_with(lines[0].trim_end_matches('…').trim_end()), "the start of the text: {lines:?}");
}

/// A one-line truncate() that fits is left as it is.
#[gpui::test]
fn a_one_line_truncate_that_fits_is_left_as_it_is(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let text = StyledText::new("Planning");
    let layout = text.layout().clone();
    let row = div().flex().flex_row().w(px(300.)).child(div().flex_1().min_w_0().truncate().child(text)).child(div().w(px(100.)));
    let (lines, _) = draw(cx, &layout, 300., row);
    assert_eq!(lines, vec!["Planning".to_string()]);
}

/// A clamp with no text_ellipsis: its last line ends in "…" too, as Swift's lineLimit does, inside the box. GPUI left
/// all the rest of the text on the last line, clipped mid-letter.
#[gpui::test]
fn a_clamp_with_no_ellipsis_ends_its_last_line_in_one(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let text = StyledText::new(WORDS);
    let layout = text.layout().clone();
    let (lines, widths) = draw(cx, &layout, 240., div().w(px(240.)).line_clamp(2).child(text));
    assert_eq!(lines.len(), 2, "two lines: {lines:?}");
    assert!(lines[1].ends_with('…'), "the last ends in an ellipsis: {lines:?}");
    assert!(!lines[0].ends_with('…'), "only the last: {lines:?}");
    assert!(widths.iter().all(|w| *w <= 240.), "every line fits the 240 px: {widths:?} {lines:?}");
    let shown = lines.concat();
    assert!(WORDS.starts_with(shown.trim_end_matches('…').trim_end()), "the start of the text: {shown}");
}

/// Styled text (a bold name, then a highlight across the cut) keeps its styles up to the cut and ends in "…".
#[gpui::test]
fn a_styled_clamp_ends_its_last_line_in_an_ellipsis(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() };
    let marked = HighlightStyle { background_color: Some(gpui::red()), ..Default::default() };
    let cut_through = WORDS.find("panels").expect("in the words");
    let text = StyledText::new(WORDS).with_highlights([(0..13, bold), (cut_through..WORDS.len(), marked)]);
    let layout = text.layout().clone();
    let (lines, widths) = draw(cx, &layout, 180., div().w(px(180.)).line_clamp(2).child(text));
    assert_eq!(lines.len(), 2, "two lines: {lines:?}");
    assert!(lines[1].ends_with('…'), "the last ends in an ellipsis: {lines:?}");
    assert!(widths.iter().all(|w| *w <= 180.), "every line fits the 180 px: {widths:?} {lines:?}");
}

/// A clamp whose text fits in fewer lines than it allows is left as it is: no "…".
#[gpui::test]
fn a_clamp_that_fits_is_left_as_it_is(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let text = StyledText::new("Thanks, that's it.");
    let layout = text.layout().clone();
    let (lines, _) = draw(cx, &layout, 240., div().w(px(240.)).line_clamp(2).child(text));
    assert_eq!(lines, vec!["Thanks, that's it.".to_string()]);
}

/// A word's "…" wraps with its word: "bbb…" doesn't fit after "aaa ", so it goes to the next line whole. GPUI's wrapper
/// kept only Zed's "⋯" with the word before it and broke before a "…", so a folded post in a narrow panel ended a line
/// in "bbb" and put its "…" alone on the next.
#[gpui::test]
fn a_words_ellipsis_wraps_with_it(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let one = cx.update(|window, _| {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        f32::from(window.text_system().layout_line("a", font_size, &[style.to_run(1)], None).width)
    });
    let width = one * 7.5;
    let text = StyledText::new("aaa bbb…");
    let layout = text.layout().clone();
    let (lines, _) = draw(cx, &layout, width, div().w(px(width)).child(text));
    assert_eq!(lines, vec!["aaa ".to_string(), "bbb…".to_string()], "\"bbb…\" on a line of its own, not \"…\"");
}
