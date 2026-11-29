//! dd-files (VEL-102): a chart post, as the Mac app tells one (V1Models.swift:49): after its first words, one chart
//! that says its palette, and nothing else drawn (its files, asks, a spawn's card and an extension's answer aside). Its
//! card has a button at its top right that opens the chart in a window of its own (MessageViews.swift:317,
//! ChartWindow.swift); a chart among a post's other blocks has none (PostComponentsView's).

use gpui::{AnyElement, IntoElement, MouseButton, SharedString, div, prelude::*};
use next_board::{Post, pb};
use next_theme::tokens::{Radius, TypeStyle, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::track;
use pb::__buffa::oneof::block::Family;

use crate::blocks::{Bx, OFF_CHART};
use crate::ctx::PostEvent;

/// The button's name in the tree, and its help (MessageViews.swift:323).
pub const OPEN: &str = "Open in a Window";
pub const OPEN_HELP: &str = "Open the chart and its data in a window";

/// A chart post's chart: its block and the chart. None for any other post.
pub fn of(post: &Post) -> Option<(&pb::Block, &pb::Chart)> {
    let mut blocks = post.blocks.as_slice();
    // its first words are its body (a heading isn't)
    if let Some((first, rest)) = blocks.split_first()
        && matches!(&first.family, Some(Family::Text(t)) if t.heading.as_option().is_none())
    {
        blocks = rest;
    }
    let mut shown = blocks
        .iter()
        .filter(|b| !matches!(&b.family, Some(Family::Files(_) | Family::Ask(_) | Family::Spawn(_) | Family::ExtensionAnswer(_))));
    let b = shown.next()?;
    if shown.next().is_some() {
        return None;
    }
    let Some(Family::Chart(c)) = &b.family else { return None };
    (c.palette.to_i32() != 0).then_some((b, c.as_ref()))
}

/// The words over a chart post's chart in its window: its first words, unless they're only the chart's title
/// (Message.chartCaption).
pub fn caption(post: &Post) -> Option<String> {
    let (_, c) = of(post)?;
    let first = post.blocks.first()?;
    let Some(Family::Text(t)) = &first.family else { return None };
    if t.heading.as_option().is_some() {
        return None;
    }
    let words = t.markdown.trim();
    (!words.is_empty() && words != c.title.trim()).then(|| words.to_string())
}

/// The button over a chart post's card, at its top right: a click opens the chart's window (`OpenChart`), and doesn't
/// pick the post. Its node is the post's `OFF_CHART`.
pub fn open_button(bx: &Bx, block: &str, key: &SharedString) -> AnyElement {
    let p: &Palette = bx.p;
    let hover = alpha(p.dim, 0.12);
    let (ctx, post, block) = (bx.ctx.clone(), bx.post.to_string(), block.to_string());
    div()
        .id(SharedString::from(format!("{key}-open")))
        .absolute()
        .top(pt(4.))
        .right(pt(4.))
        .p(pt(6.))
        .rounded(pt(Radius::CONTROL))
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
        .child(icon("arrow.up.left.and.arrow.down.right").size(TypeStyle::Caption.size()).color(p.dim))
        .child(track(&bx.ctx.rects, bx.base + OFF_CHART))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            ctx.emit(PostEvent::OpenChart { post: post.clone(), block: block.clone() }, cx);
        })
        .tooltip(next_ui::tip(OPEN_HELP))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(blocks: serde_json::Value) -> Post {
        serde_json::from_value(serde_json::json!({"id": "post_1", "channel": {"id": "ch_1"}, "blocks": blocks})).unwrap()
    }

    fn chart(palette: Option<&str>) -> serde_json::Value {
        let mut c = serde_json::json!({"type": "TYPE_BAR", "title": "Runs", "data": {"columns": ["day", "runs"], "rows": [["Mon", 3]]}});
        if let Some(p) = palette {
            c["palette"] = serde_json::json!(p);
        }
        serde_json::json!({"id": "block_2", "chart": c})
    }

    /// As V1Models.swift tells a chart post: its words, then one chart with a palette; files beside it don't count.
    #[test]
    fn a_chart_post_is_its_words_and_one_chart_that_says_its_palette() {
        let words = serde_json::json!({"id": "block_1", "text": {"markdown": "This week's runs"}});
        let files = serde_json::json!({"id": "block_3", "files": {"files": []}});
        let p = post(serde_json::json!([words, chart(Some("PALETTE_CATEGORICAL")), files]));
        assert_eq!(of(&p).map(|(b, c)| (b.id.as_str(), c.title.as_str())), Some(("block_2", "Runs")));
        assert_eq!(caption(&p).as_deref(), Some("This week's runs"));
        assert!(of(&post(serde_json::json!([words, chart(None)]))).is_none(), "no palette: one of the post's blocks");
        assert!(of(&post(serde_json::json!([words, chart(Some("PALETTE_CATEGORICAL")), chart(Some("PALETTE_CATEGORICAL"))]))).is_none(), "two charts");
        let titled = post(serde_json::json!([{"id": "block_1", "text": {"markdown": "Runs"}}, chart(Some("PALETTE_CATEGORICAL"))]));
        assert_eq!(caption(&titled), None, "only its title: no caption");
    }
}
