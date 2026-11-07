//! The rows under a thread's last post: who is working, quiet, waiting, overdue or offline (the Mac's WorkingRow).

use std::rc::Rc;

use gpui::{AnyElement, FontWeight, IntoElement, SharedString, div, prelude::*, rems};
use next_board::StatusLine;
use next_theme::Palette;
use next_ui::track;

use crate::ctx::PostCtx;
use crate::fmt;
use crate::post::{A_STATUS0, avatar};
use crate::text::{MONO, with_alpha};

/// "12 min", "2 h 5 min", "40 s"
pub fn span(seconds: i64) -> String {
    let s = seconds.max(0);
    match s {
        0..=89 => format!("{s} s"),
        90..=5399 => format!("{} min", (s + 30) / 60),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

/// What the row says: its headline (what it's doing) and the line under it.
pub fn words(l: &StatusLine, now: i64) -> (String, String, bool) {
    let since = l.since.as_option().map(|t| now - t.seconds).unwrap_or(0);
    let doing = l.doing.clone().unwrap_or_default();
    let waiting: Vec<String> = l.waiting_on.iter().map(|m| format!("@{}", m.name)).collect();
    match l.state.to_i32() {
        1 => (if doing.is_empty() { "Working".into() } else { doing }, format!("working for {}", span(since)), false),
        2 => (
            if doing.is_empty() { "Quiet".into() } else { doing },
            format!("nothing for {}: maybe stuck", span(l.last_active_at.as_option().map(|t| now - t.seconds).unwrap_or(since))),
            true,
        ),
        3 => ("Waiting".into(), format!("on {} for {}", waiting.join(", "), span(since)), false),
        4 => ("Overdue".into(), format!("said it would report; {} ago", span(l.expect_by.as_option().map(|t| now - t.seconds).unwrap_or(since))), true),
        5 => ("Offline".into(), format!("its machine hasn't been seen for {}", span(since)), true),
        _ => (doing, String::new(), false),
    }
}

pub fn status_rows(lines: &[StatusLine], ctx: &Rc<PostCtx>, p: &Palette) -> Vec<AnyElement> {
    let now = fmt::now();
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let name = l.member.as_option().map(|m| ctx.member_handle(&m.id, &m.name)).unwrap_or_default();
            let (headline, detail, warm) = words(l, now);
            let edge = if warm { p.warm } else if l.state.to_i32() == 3 { p.dim } else { p.accent };
            div()
                .id(SharedString::from(format!("status-{i}")))
                .relative()
                .w_full()
                .max_w(rems(41.0))
                .flex()
                .items_center()
                .gap(rems(0.75))
                .px(rems(0.75))
                .py(rems(0.5))
                .rounded(rems(0.6))
                .bg(with_alpha(edge, 0.1))
                .border_l_2()
                .border_color(edge)
                .child(track(&ctx.rects, A_STATUS0 + i as u64))
                .child(avatar(&name, true, p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().flex().gap(rems(0.5)).child(div().font_weight(FontWeight::SEMIBOLD).text_size(rems(0.875)).child(format!("@{name}"))))
                        .child(div().text_size(rems(0.875)).font_weight(FontWeight::MEDIUM).child(headline))
                        .child(div().font_family(MONO).text_size(rems(0.72)).text_color(if warm { p.warm } else { p.dim }).child(detail)),
                )
                .into_any_element()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans() {
        assert_eq!(span(40), "40 s");
        assert_eq!(span(600), "10 min");
        assert_eq!(span(7500), "2 h 5 min");
        assert_eq!(span(-5), "0 s");
    }
}
