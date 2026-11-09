//! How a screen says what it shows didn't load, as the Swift apps do (ios/MessageBoard/Support/LoadStates.swift):
//! LoadFailure's words, and StaleBanner over what's still shown after a refresh failed. The thread list and Today use
//! the one banner.

use gpui::{App, ClickEvent, Div, ElementId, FontWeight, Window, div, prelude::*};
use next_theme::tokens::{Space, TypeStyle, Typed, pt};
use next_theme::{Palette, icon};

/// Why a list didn't load, as Swift's LoadFailure (LoadStates.swift:15) words it: core's refusal in its own words (never
/// nothing), or, when core couldn't be reached, the connection's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadFailure {
    pub message: String,
    pub offline: bool,
}

impl LoadFailure {
    /// `why`: core's words for the refusal; `offline`: core wasn't reached at all.
    pub fn of(why: &str, offline: bool) -> LoadFailure {
        let message = if offline {
            // LoadFailure.connection: core not reached at all (cannotConnectToHost, timedOut)
            "The board isn't answering.".to_string()
        } else {
            let why = why.trim();
            if why.is_empty() { "Something went wrong.".to_string() } else { why.to_string() }
        };
        LoadFailure { message, offline }
    }

    /// LoadFailedView's title (LoadStates.swift:173)
    pub fn title(&self) -> &'static str {
        if self.offline { "You're offline" } else { "Can't load" }
    }

    /// its symbol: the connection's, else a warning
    pub fn icon(&self) -> &'static str {
        if self.offline { "wifi.slash" } else { "exclamationmark.triangle" }
    }

    /// StaleBanner's words: offline's "Offline: this may be out of date", else "Couldn't refresh: <why>"
    pub fn stale_words(&self) -> String {
        if self.offline { "Offline: this may be out of date".to_string() } else { format!("Couldn't refresh: {}", self.message) }
    }
}

/// StaleBanner (LoadStates.swift:247), over what a screen still shows after its refresh failed: offline's words by a grey
/// symbol (nothing failed), else "Couldn't refresh: <why>" by a red one; Retry, semibold in the accent (Tone.new). The
/// footnote, on the bar, a line under it. `id` is Retry's; `why` and `offline` as the board's ListLoad::Failed has them.
/// A plain div, so a screen can shape it: Today rounds it (Today.swift:189), the list doesn't.
pub fn stale_banner(
    id: impl Into<ElementId>,
    why: &str,
    offline: bool,
    p: &Palette,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let failure = LoadFailure::of(why, offline);
    div()
        .flex_none()
        .w_full()
        .flex()
        .items_center()
        .gap(pt(Space::S))
        .px(pt(Space::M))
        .py(pt(Space::XS))
        .typed(TypeStyle::Footnote, p)
        .bg(p.surface)
        .border_b_1()
        .border_color(p.edge)
        .child(icon(failure.icon()).size(TypeStyle::Footnote.size()).color(if offline { p.dim } else { p.alert }))
        .child(div().flex_1().min_w_0().line_clamp(2).text_color(p.text).child(failure.stale_words()))
        .child(
            div()
                .id(id)
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.accent)
                .cursor_pointer()
                .child("Retry")
                .on_click(on_retry),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LoadFailure's words (LoadStates.swift:15): core's refusal as it said it, never nothing; offline, the connection's.
    #[test]
    fn a_failed_load_is_worded_as_the_swift_apps() {
        let refused = LoadFailure::of("  page.limit: 1 to 100 ", false);
        assert_eq!((refused.message.as_str(), refused.title(), refused.icon()), ("page.limit: 1 to 100", "Can't load", "exclamationmark.triangle"));
        assert_eq!(LoadFailure::of(" ", false).message, "Something went wrong.");
        let off = LoadFailure::of("error sending request: connection refused", true);
        assert_eq!((off.message.as_str(), off.title(), off.icon()), ("The board isn't answering.", "You're offline", "wifi.slash"));
    }

    /// StaleBanner's words (LoadStates.swift:257): offline says only that it may be out of date; a refusal says why.
    #[test]
    fn the_stale_banner_says_why_unless_offline() {
        assert_eq!(LoadFailure::of("error sending request", true).stale_words(), "Offline: this may be out of date");
        assert_eq!(LoadFailure::of("page.limit: 1 to 100", false).stale_words(), "Couldn't refresh: page.limit: 1 to 100");
    }
}
