//! The middle column's list of threads (a channel's, the Inbox's, Needs you's), drawn as the Swift Mac app's
//! ThreadListView (macos/MessageBoardMac/Views/ThreadListView.swift). Quiet at rest: a dot for new, the title, its badge
//! and when it last moved, one line of what was said; its number and counts at that line's end under the pointer or
//! while it's picked, so the row never changes height. Above the rows, the channel's topic; with none, words for why.

use gpui::{AnyElement, Context, FontWeight, IntoElement, Rgba, div, prelude::*, px, relative};
use next_theme::{Palette, palette};
use next_ui::track;

use super::{A_THREAD_ROW, Area, Item, Root};
use crate::sidebar::Place;
use tok::{Fill, Radius, Shell, Space, TypeStyle, alpha, pt};

/// The Swift app's tokens by their Swift names, as next-theme's `tokens` has them on the look's branch: a copy until
/// that's merged, then `use next_theme::tokens::…` in its place (vel63-token).
mod tok {
    use gpui::{FontWeight, Rems, Rgba, rems};

    /// one of Swift's points as a rem, so the app's zoom scales it (vel63-token)
    pub fn pt(points: f32) -> Rems {
        rems(points / 16.)
    }

    /// a colour at an opacity, as Swift's `.opacity(_:)` (vel63-token)
    pub fn alpha(c: Rgba, a: f32) -> Rgba {
        Rgba { a: c.a * a, ..c }
    }

    /// Tokens.swift `Space` (vel63-token)
    pub struct Space;
    impl Space {
        pub const XS: f32 = 4.;
        pub const S: f32 = 8.;
        pub const M: f32 = 12.;
        pub const XL: f32 = 24.;
    }

    /// Tokens.swift `Radius` (vel63-token)
    pub struct Radius;
    impl Radius {
        pub const CHIP: f32 = 6.;
        pub const CONTROL: f32 = 8.;
        pub const CARD: f32 = 12.;
    }

    /// Tokens.swift `Fill` (vel63-token)
    pub struct Fill;
    impl Fill {
        /// a list's picked row
        pub const CHIP: f32 = 0.15;
    }

    /// MainWindow.swift's and PaneBackdrop.swift's sizes (vel63-token)
    pub struct Shell;
    impl Shell {
        /// a list's picked row, in from the list's sides (PickedRowBackground: where AppKit drew its own)
        pub const ROW_INSET: f32 = 10.;
        /// the keys' edge round the column that has them (KeysEdge): its line, and how far in from the column's edge
        pub const KEYS_EDGE: f32 = 1.5;
        pub const KEYS_EDGE_INSET: f32 = 2.;
    }

    /// Type.swift's text styles at the Mac's sizes (vel63-token)
    #[derive(Clone, Copy)]
    pub enum TypeStyle {
        Title2,
        Headline,
        Callout,
        Caption,
        Caption2,
    }

    impl TypeStyle {
        pub fn size(self) -> f32 {
            match self {
                TypeStyle::Title2 => 17.,
                TypeStyle::Headline => 13.5,
                TypeStyle::Callout => 13.,
                TypeStyle::Caption => 11.,
                TypeStyle::Caption2 => 10.5,
            }
        }

        pub fn weight(self) -> FontWeight {
            match self {
                TypeStyle::Title2 | TypeStyle::Headline | TypeStyle::Caption2 => FontWeight::SEMIBOLD,
                TypeStyle::Callout | TypeStyle::Caption => FontWeight::MEDIUM,
            }
        }

        pub fn rems(self) -> Rems {
            pt(self.size())
        }
    }

    /// Font.mono's face: Geist Mono once the look's fonts are in (vel63-token)
    pub const MONO: &str = "Menlo";
}

/// The SF Symbols the list shows, by name, as text stand-ins (never emoji) until next-theme's `icon(name)` draws them:
/// then this is the one place that changes (vel63-token).
fn glyph(symbol: &str) -> &'static str {
    match symbol {
        // a thread's replies, its files, auto-synced
        "bubble.left" => "\u{21a9}\u{fe0e}",
        "paperclip" => "\u{29c9}",
        "arrow.triangle.2.circlepath" => "\u{27f3}",
        // a channel with no threads, nothing in the Inbox, nothing needs you
        "text.bubble" => "\u{275d}",
        "tray" => "\u{2709}\u{fe0e}",
        "checkmark.circle" => "\u{2713}",
        _ => "",
    }
}

/// The group a row's hover belongs to: its details show while the pointer is on it.
const ROW: &str = "thread-row";
/// the title's line: the badge and the time sit centred on it, as Swift's first-text-baseline row has them
const TITLE_LINE: f32 = 18.;

impl Root {
    /// The list's own edge while it has the keys (PaneBackdrop.swift's KeysEdge): the accent, round the column, in from
    /// its sides; an overlay, so nothing moves when the keys come and go.
    pub(super) fn list_keys_edge(&self, p: &Palette) -> Option<AnyElement> {
        (self.area == Area::List && self.place != Place::Today).then(|| {
            let inset = pt(Shell::KEYS_EDGE_INSET);
            div()
                .absolute()
                .top(inset)
                .left(inset)
                .right(inset)
                .bottom(inset)
                .rounded(pt(Radius::CARD))
                .border(px(Shell::KEYS_EDGE))
                .border_color(p.accent)
                .into_any_element()
        })
    }

    /// What's over a channel's rows (ThreadListView.swift:318, ChannelHeader): its topic, or a direct message's people,
    /// in the callout's size, dim. None for a channel with neither, and for the other places.
    pub(super) fn list_header(&self, p: &Palette) -> Option<AnyElement> {
        let words = self.header_words()?;
        Some(
            div()
                .px(pt(Shell::ROW_INSET + Space::S))
                .py(pt(Space::XS))
                .text_size(TypeStyle::Callout.rems())
                .font_weight(TypeStyle::Callout.weight())
                .text_color(p.dim)
                .child(words)
                .into_any_element(),
        )
    }

    /// The header's words: a channel's topic as one plain line, or a direct message's "Just James and Loupe.".
    fn header_words(&self) -> Option<String> {
        let Place::Channel(id) = &self.place else { return None };
        let b = self.board.borrow();
        let channels = b.channels();
        let c = channels.iter().find(|c| &c.id == id)?;
        match c.topic.as_deref().map(str::trim) {
            Some(topic) if !topic.is_empty() => Some(flatten(topic)),
            _ if next_board::is_dm(c) && !c.members.is_empty() => {
                let members = b.members();
                let names: Vec<String> = c
                    .members
                    .iter()
                    .map(|m| members.iter().find(|x| x.id == m.id || x.handle == m.name).map(|x| x.name.clone()).unwrap_or_else(|| m.name.clone()))
                    .collect();
                Some(just(&names))
            }
            _ => None,
        }
    }

    /// whether the open channel has threads the board hasn't sent yet: Loading… in place of "No threads yet"
    fn waiting_for_threads(&self) -> bool {
        let Place::Channel(id) = &self.place else { return false };
        self.items.is_empty() && self.board.borrow().channels().iter().find(|c| &c.id == id).is_some_and(|c| c.thread_count > 0)
    }

    /// What the list shows besides its rows, for the column's signature: the header's words, Loading… or not, and the
    /// minute, so "4 min. ago" moves on as the column is drawn again.
    pub(super) fn list_sig(&self) -> String {
        format!("{:?}|{}|{}", self.header_words(), self.waiting_for_threads(), now() / 60)
    }

    /// With no rows: why (ThreadListView.swift:107 a channel's "No threads yet", :588 the Inbox's, :1068 Needs you's),
    /// or Loading… while a channel that has threads hasn't sent them yet (:117). None while there are rows.
    pub(super) fn list_empty(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.items.is_empty() {
            return None;
        }
        let p = palette(cx).clone();
        let (icon, title, words, start) = match &self.place {
            Place::Channel(_) if self.waiting_for_threads() => return Some(loading(&p)),
            Place::Channel(_) => (glyph("text.bubble"), "No threads yet", "Start one: give it a title, say what it's about, drop in files.", true),
            Place::Inbox => (
                glyph("tray"),
                "Nothing for you yet",
                "What's asked of you, mentions, direct messages, replies to you and side threads you follow show up here.",
                false,
            ),
            Place::NeedsYou => (
                glyph("checkmark.circle"),
                "Nothing needs you",
                "Decisions for you, agents' questions you haven't answered, and what's blocked or failed on your machines show up here.",
                false,
            ),
            _ => return None,
        };
        let button = start.then(|| {
            div()
                .id("list-start-thread")
                .mt(pt(Space::XS))
                .px(pt(Space::M))
                .py(pt(3.))
                .rounded(pt(Radius::CHIP))
                .bg(p.highlight)
                .text_color(p.top)
                .font_weight(TypeStyle::Callout.weight())
                .cursor_pointer()
                .child("Start a Thread")
                .on_click(cx.listener(|r, _, window, cx| {
                    r.run("new.thread", window, cx);
                    cx.notify();
                }))
        });
        Some(
            unavailable(&p, icon, title, words)
                .children(button)
                .into_any_element(),
        )
    }

    /// A thread's row (ThreadListView.swift:358, ThreadRow): the dot, the title in the headline (semibold while there's
    /// something new), its badge and its time; an auto-synced thread's folder; what was said, one line, with its number
    /// and counts at the end under the pointer or while picked; an archived one dimmed, with its mark. Picked: the
    /// accent's tint while the list has the keys, else the highlight's (PaneBackdrop.swift:85).
    pub(super) fn thread_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = self.items.get(ix) else { return div().into_any_element() };
        let p = palette(cx).clone();
        let on = Some(ix) == self.item_ix;
        let keys = self.area == Area::List;
        let now = now();
        let pick = alpha(if keys { p.accent } else { p.highlight }, Fill::CHIP);
        let number = t.thread.as_deref().map(|id| id.rsplit('_').next().unwrap_or(id).to_string()).unwrap_or_default();
        let line = flatten(&t.sub);

        let title = div()
            .flex_1()
            .min_w_0()
            .line_height(pt(TITLE_LINE))
            .text_size(TypeStyle::Headline.rems())
            .font_weight(if t.unread > 0 { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
            .line_clamp(2)
            .child(t.title.clone());
        let end = div()
            .flex_none()
            .h(pt(TITLE_LINE))
            .flex()
            .items_center()
            .gap(pt(6.))
            .children(badge(&p, t.unread, t.mentions))
            .child(
                div()
                    .font_family(tok::MONO)
                    .text_size(TypeStyle::Caption.rems())
                    .font_weight(TypeStyle::Caption.weight())
                    .text_color(p.dim)
                    .whitespace_nowrap()
                    .child(ago(t.at, now)),
            );
        let details = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .text_size(TypeStyle::Caption.rems())
            .font_weight(TypeStyle::Caption.weight())
            .text_color(p.dim)
            .whitespace_nowrap()
            .when(!on, |d| d.invisible().group_hover(ROW, |s| s.visible()))
            .child(div().font_family(tok::MONO).child(format!("#{number}")))
            .when(t.replies > 0, |d| d.child(format!("{} {}", glyph("bubble.left"), t.replies)))
            .when(t.files > 0, |d| d.child(format!("{} {}", glyph("paperclip"), t.files)));

        let row = div()
            .relative()
            .flex()
            .items_start()
            .gap(pt(Space::S))
            .px(pt(Space::S - 2.))
            .py(pt(Space::XS + 3.))
            .rounded(pt(Radius::CONTROL))
            .when(on, |d| d.bg(pick))
            .when(t.archived, |d| d.opacity(0.6))
            // the one dot for new: there or not, it keeps its room, so every title starts in one place
            .child(div().flex_none().mt(pt((TITLE_LINE - 7.) / 2.)).size(pt(7.)).rounded_full().when(t.unread > 0, |d| d.bg(p.accent)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(pt(3.))
                    .child(div().flex().items_start().gap(pt(6.)).child(title).child(end))
                    .when_some(t.sync.as_ref(), |d, path| {
                        d.child(
                            div()
                                .text_size(TypeStyle::Caption2.rems())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.accent)
                                .truncate()
                                .child(format!("{} Auto-synced from {path}", glyph("arrow.triangle.2.circlepath"))),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(pt(10.))
                            // always there, so a row's height never changes
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(TypeStyle::Callout.rems())
                                    .font_weight(TypeStyle::Callout.weight())
                                    .text_color(p.dim)
                                    .truncate()
                                    .child(if line.is_empty() { " ".to_string() } else { line }),
                            )
                            .child(details)
                            .when(t.archived, |d| d.child(archived(&p))),
                    ),
            );
        // the column's whole width, its inset too, is the row's to click (RowClick, ThreadListView.swift:813); the
        // picked tint sits inside the inset (PickedRowBackground's padding)
        div()
            .id(("item-row", ix))
            .group(ROW)
            .relative()
            .w_full()
            .px(pt(Shell::ROW_INSET))
            .py(px(1.))
            .cursor_pointer()
            .child(track(&self.rects, A_THREAD_ROW + ix as u64))
            .child(row)
            .on_click(cx.listener(move |r, _, window, cx| {
                r.area = Area::List;
                r.open_item_here(ix, window, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}

/// CountBadge (ios/MessageBoard/Support/Tokens.swift:169, ThreadBadge): "@2" in the alert while some of what's new
/// mentions you, else "3 new" in the accent; none with nothing new.
fn badge(p: &Palette, unread: i32, mentions: i32) -> Option<AnyElement> {
    let (text, bg, fg): (String, Rgba, Rgba) = if mentions > 0 {
        (format!("@{mentions}"), p.alert, p.alert_ink)
    } else if unread > 0 {
        (format!("{unread} new"), p.accent, p.ink)
    } else {
        return None;
    };
    Some(
        div()
            .flex_none()
            .px(pt(6.))
            .py(pt(2.))
            .rounded_full()
            .bg(bg)
            .text_color(fg)
            .font_family(tok::MONO)
            .text_size(TypeStyle::Caption2.rems())
            .font_weight(FontWeight::BOLD)
            .line_height(relative(1.))
            .whitespace_nowrap()
            .child(text)
            .into_any_element(),
    )
}

/// ArchivedMark, compact (ios/MessageBoard/Support/ThreadArchive.swift:188): "Archived" in a dim capsule.
fn archived(p: &Palette) -> AnyElement {
    div()
        .flex_none()
        .px(pt(5.))
        .py(pt(1.))
        .rounded_full()
        .bg(alpha(p.dim, 0.12))
        .text_color(p.dim)
        .text_size(TypeStyle::Caption2.rems())
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child("Archived")
        .into_any_element()
}

/// ContentUnavailableView as LoadFailedView draws it (ios/MessageBoard/Support/LoadStates.swift:173): a large symbol,
/// the title in Title2 bold, the words in the callout, dim, centred, at most 420 pt across.
fn unavailable(p: &Palette, icon: &str, title: &str, words: &str) -> gpui::Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(pt(Space::M))
        .p(pt(Space::XL))
        .child(div().text_size(pt(44.)).text_color(p.dim).child(icon.to_string()))
        .child(div().text_size(TypeStyle::Title2.rems()).font_weight(FontWeight::BOLD).text_color(p.text).child(title.to_string()))
        .child(
            div()
                .max_w(pt(420.))
                .text_size(TypeStyle::Callout.rems())
                .font_weight(TypeStyle::Callout.weight())
                .text_color(p.dim)
                .text_center()
                .child(words.to_string()),
        )
}

/// LoadingView (LoadStates.swift:159): "Loading…" in the callout, dim, in the middle.
fn loading(p: &Palette) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(pt(Space::M))
        .text_size(TypeStyle::Callout.rems())
        .font_weight(TypeStyle::Callout.weight())
        .text_color(p.dim)
        .child("Loading…")
        .into_any_element()
}

/// "Just James and Loupe." (ThreadListView.swift:335, ChannelHeader.just)
fn just(names: &[String]) -> String {
    format!("Just {}.", names.join(" and "))
}

/// Swift's Fmt.ago (ios/MessageBoard/Support/Format.swift:56): "4 min. ago", its words held together by no-break
/// spaces, so a narrow list never breaks it over two lines.
fn ago(at: i64, now: i64) -> String {
    next_pinned::ago(at, now).replace(' ', "\u{a0}")
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// A post's words as one plain line (BoardSearch.flatten, ios/MessageBoard/Support/Search.swift:199): code fences and a
/// table's --- rows gone, [words](link) as its words, headings', quotes' and lists' marks off the line's start, **, __,
/// ~~ and ` dropped, | as a space, and every run of spaces and line breaks one space.
pub(super) fn flatten(body: &str) -> String {
    let mut lines: Vec<String> = vec![];
    for line in body.lines() {
        let t = line.trim();
        if t.starts_with("```") && t[3..].chars().all(|c| c.is_alphanumeric() || "+#.-".contains(c)) {
            continue;
        }
        if t.contains("--") && t.chars().all(|c| "|:- ".contains(c)) {
            continue;
        }
        lines.push(unmark(line).to_string());
    }
    let joined = links(&lines.join("\n"));
    let mut out = String::with_capacity(joined.len());
    let mut chars = joined.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '`' => {}
            '*' | '_' | '~' if chars.peek() == Some(&c) => {
                chars.next();
            }
            '|' => out.push(' '),
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A line without its heading's #s, a quote's >, a list's mark or number (at most 3 spaces in, then a space after).
fn unmark(line: &str) -> &str {
    let lead = line.len() - line.trim_start_matches(' ').len();
    if lead > 3 {
        return line;
    }
    let rest = &line[lead..];
    let mark = if rest.starts_with('#') {
        let n = rest.chars().take_while(|c| *c == '#').count();
        if n <= 6 { n } else { 0 }
    } else if rest.starts_with(['>', '-', '*', '+']) {
        1
    } else {
        let n = rest.chars().take_while(char::is_ascii_digit).count();
        if n > 0 && rest[n..].starts_with('.') { n + 1 } else { 0 }
    };
    match rest.get(mark..) {
        Some(after) if mark > 0 && after.starts_with(char::is_whitespace) => after.trim_start(),
        _ => line,
    }
}

/// [words](link) as its words: a link's text with no line break in it, its address with no space.
fn links(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let found = after.find(']').filter(|close| !after[..*close].contains('\n')).and_then(|close| {
            let tail = after[close + 1..].strip_prefix('(')?;
            let end = tail.find(')').filter(|e| !tail[..*e].chars().any(char::is_whitespace))?;
            Some((close, tail, end))
        });
        match found {
            Some((close, tail, end)) => {
                out.push_str(&after[..close]);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

impl Item {
    /// a thread's row, from the board's thread
    pub(super) fn of(t: &next_board::Thread) -> Item {
        let last = t.last_post_at.as_option().map(|at| at.seconds).unwrap_or(0);
        Item {
            thread: Some(t.id.clone()),
            title: t.title.clone(),
            sub: t.preview.clone().unwrap_or_default(),
            unread: t.unread,
            mentions: t.mentions,
            // when it last moved: its last post, else when it started
            at: if last > 0 { last } else { t.created_at.as_option().map(|at| at.seconds).unwrap_or(0) },
            replies: t.replies,
            files: t.file_count,
            sync: t.sync.as_option().map(|s| s.path.clone()).filter(|p| !p.is_empty()),
            archived: t.archived_at.as_option().is_some(),
        }
    }
}
