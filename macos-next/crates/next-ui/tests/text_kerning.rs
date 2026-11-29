//! One-line `truncate()` with Core Text's own shaping (VEL-79): a text in a box exactly its shaped width isn't cut, a
//! flag counts as the one glyph it's drawn as, and a text too wide for its box still ends in "…" inside it.
//!
//! GPUI's `truncate_line` added up each letter laid out alone, without kerning, so "Workflows" in a box its own shaped
//! width added up wider and drew as "Workflo…". The test platform's no-op text system gives every letter one width
//! with no kerning, so it can't show that: these tests shape with Core Text (vendored GPUI's `GPUI_TEST_TEXT=mac`),
//! which every test here turns on before its platform is made. That's why they're a test binary of their own.
#![cfg(target_os = "macos")]

use gpui::{
    AvailableSpace, FontWeight, IntoElement, ParentElement, Styled, StyledText, TestAppContext, TextLayout,
    VisualTestContext, div, point, px, size,
};
use std::sync::Once;

/// The band title's look at 200%: semibold, 26 pt.
const SIZE: f32 = 26.;

/// A test app whose windows shape text with Core Text.
fn core_text() -> TestAppContext {
    static ONCE: Once = Once::new();
    // SAFETY: set once, before any platform of this binary reads it; nothing else here writes the environment.
    ONCE.call_once(|| unsafe { std::env::set_var("GPUI_TEST_TEXT", "mac") });
    TestAppContext::single()
}

/// `text`'s width shaped whole, semibold at `SIZE`, as Core Text draws it.
fn shaped(cx: &mut VisualTestContext, text: &str) -> f32 {
    cx.update(|window, _| {
        let mut style = window.text_style();
        style.font_weight = FontWeight::SEMIBOLD;
        style.font_size = px(SIZE).into();
        f32::from(window.text_system().layout_line(text, px(SIZE), &[style.to_run(text.len())], None).width)
    })
}

/// Draws `text` once, semibold at `SIZE`, truncated in a column `width` wide (a row's flexible column, beside a fixed
/// one, as a toolbar's title is), and gives its lines as drawn. The layout measures the text at the column's width
/// only when that's under the text's own width rounded up, so `width` between the shaped width and the next whole
/// point is where the cut is decided.
fn drawn(cx: &mut VisualTestContext, text: &'static str, width: f32) -> Vec<String> {
    let styled = StyledText::new(text);
    let layout: TextLayout = styled.layout().clone();
    let mut element = Some(
        div()
            .flex()
            .flex_row()
            .w(px(width + 40.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(SIZE))
            .child(div().flex_1().min_w_0().truncate().child(styled))
            .child(div().flex_none().w(px(40.)).h(px(10.))),
    );
    cx.draw(point(px(0.), px(0.)), size(AvailableSpace::Definite(px(width + 140.)), AvailableSpace::MinContent), move |_, _| {
        element.take().expect("drawn once").into_any_element()
    });
    layout.wrapped_text().lines().map(str::to_string).collect()
}

/// The band title's case: a word in a column exactly its shaped width is drawn whole. Upstream added up its letters
/// without kerning (126.6 pt for "Workflows", shaped 125.0) and drew "Workflo…".
#[test]
fn a_word_in_a_box_its_own_shaped_width_isnt_cut() {
    let mut app = core_text();
    let cx = app.add_empty_window();
    let width = shaped(cx, "Workflows");
    assert_eq!(drawn(cx, "Workflows", width), vec!["Workflows".to_string()], "in {width} pt");
}

/// A flag is one glyph: "🇸🇬 Singapore" in a column its own shaped width is drawn whole. Its two regional indicators,
/// each laid out alone, add up to twice the flag drawn.
#[test]
fn a_flag_and_a_word_in_a_box_their_own_width_arent_cut() {
    let mut app = core_text();
    let cx = app.add_empty_window();
    let width = shaped(cx, "🇸🇬 Singapore");
    assert_eq!(drawn(cx, "🇸🇬 Singapore", width), vec!["🇸🇬 Singapore".to_string()], "in {width} pt");
}

/// A pixel too narrow, the word is cut, ends in "…", and the "…" is inside the box.
#[test]
fn a_word_a_pixel_too_wide_ends_in_an_ellipsis_inside_its_box() {
    let mut app = core_text();
    let cx = app.add_empty_window();
    let width = shaped(cx, "Workflows").floor() - 1.;
    let lines = drawn(cx, "Workflows", width);
    assert_eq!(lines.len(), 1, "one line: {lines:?}");
    assert!(lines[0].ends_with('…') && lines[0].starts_with("Work"), "cut with an ellipsis: {lines:?}");
    let drew = shaped(cx, &lines[0]);
    assert!(drew <= width, "{lines:?} is {drew} pt, in a {width} pt box");
}

/// A text far over its box is cut as before, ending in "…" inside it.
#[test]
fn a_long_text_is_cut_inside_its_box() {
    const WORDS: &str = "Orchestration and planning for the velocity features, the terminal, the panels and the rest.";
    let mut app = core_text();
    let cx = app.add_empty_window();
    let lines = drawn(cx, WORDS, 200.);
    assert_eq!(lines.len(), 1, "one line: {lines:?}");
    assert!(lines[0].ends_with('…'), "it ends in an ellipsis: {lines:?}");
    assert!(WORDS.starts_with(lines[0].trim_end_matches('…')), "the start of the text: {lines:?}");
    let drew = shaped(cx, &lines[0]);
    assert!(drew <= 200., "{lines:?} is {drew} pt, in a 200 pt box");
}

/// A cut never splits a flag: what's left before the "…" is whole flags, never a lone regional indicator.
#[test]
fn a_cut_never_splits_a_flag() {
    const FLAGS: &str = "🇸🇬🇸🇬🇸🇬🇸🇬🇸🇬🇸🇬🇸🇬🇸🇬";
    let mut app = core_text();
    let cx = app.add_empty_window();
    let one = shaped(cx, "🇸🇬");
    for width in [one * 2.5, one * 3.5, one * 4.5] {
        let lines = drawn(cx, FLAGS, width.round());
        assert_eq!(lines.len(), 1, "one line: {lines:?}");
        assert!(lines[0].ends_with('…'), "cut: {lines:?}");
        let indicators = lines[0].chars().filter(|c| ('\u{1F1E6}'..='\u{1F1FF}').contains(c)).count();
        assert!(indicators > 0 && indicators % 2 == 0, "whole flags only: {lines:?} in {width} pt");
    }
}

/// A family emoji is one glyph too, of five code points: "👨‍👩‍👧 Tan" counted a code point at a time adds up to far
/// more than 25% over its column, so it was cut as a long text would be. Counted a cluster at a time it's within, is
/// shaped, and fits.
#[test]
fn a_family_emoji_label_in_a_box_its_own_width_isnt_cut() {
    let mut app = core_text();
    let cx = app.add_empty_window();
    let width = shaped(cx, "👨‍👩‍👧 Tan");
    assert_eq!(drawn(cx, "👨‍👩‍👧 Tan", width), vec!["👨‍👩‍👧 Tan".to_string()], "in {width} pt");
}
