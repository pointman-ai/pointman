//! The middle column's list of threads (a channel's, the Inbox's, Needs you's), drawn as the Swift Mac app's
//! ThreadListView (macos/MessageBoardMac/Views/ThreadListView.swift). Quiet at rest: a dot for new, the title, its badge
//! and when it last moved, one line of what was said; its number and counts at that line's end under the pointer or
//! while it's picked, so the row never changes height. Its part of the toolbar over it (the title, the count, New
//! Thread), the channel's topic over the rows; with none, words for why.

use gpui::{AnyElement, Context, FontWeight, IntoElement, Rgba, SharedString, div, prelude::*, px};
use next_theme::tokens::{Fill, Parts, Radius, Shell, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon, palette};
use next_ui::track;

use super::{A_THREAD_ROW, Area, Item, Root};
use crate::sidebar::Place;

/// the title's line: the badge and the time sit centred on it, as Swift's first-text-baseline row has them
const TITLE_LINE: f32 = 18.;
/// ThreadRow's dot for new (ThreadListView.swift:371): 7 pt, a point under the one UnreadDot elsewhere (Parts::DOT)
const ROW_DOT: f32 = 7.;

impl Root {
    /// The list's part of the toolbar (MainWindow.swift's see-through title bar; ThreadListView.swift:92-105): the
    /// place's title, its count ("9 threads", Inbox's "3 new", Needs you's "2 waiting"), and in a channel New Thread.
    /// Today's is its title alone.
    pub(super) fn list_toolbar(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut trailing = vec![];
        if matches!(self.place, Place::Channel(_)) {
            trailing.push(tool_button("list-new-thread", "square.and.pencil", "new.thread", p, cx));
        }
        crate::columns::toolbar(
            "list-toolbar",
            p,
            Some(SharedString::from(self.list_title())),
            self.list_subtitle().map(SharedString::from),
            trailing,
            !self.sidebar_shown,
        )
    }

    /// The toolbar's title (ThreadListView.swift:92 `channel?.title`), as core's channel title has it (server/app.py
    /// `channel_out`): a channel's "#pm-velocity", a direct message's people by name ("James Briggs, Loupe"); the
    /// other places by theirs.
    fn list_title(&self) -> String {
        let title = self.place_title();
        let Place::Channel(id) = &self.place else { return title };
        let b = self.board.borrow();
        match b.channels().iter().find(|c| &c.id == id) {
            Some(c) if next_board::is_dm(c) && !c.members.is_empty() => people(c, &b.members()).join(", "),
            Some(c) if !next_board::is_dm(c) && !title.is_empty() => format!("#{title}"),
            _ => title,
        }
    }

    /// The toolbar's subtitle: a channel's "9 threads" (ThreadListView.swift:141), the Inbox's "3 new" (:572), Needs
    /// you's "2 waiting" (:1028); none with nothing to count.
    fn list_subtitle(&self) -> Option<String> {
        let b = self.board.borrow();
        match &self.place {
            Place::Channel(id) => {
                let n = b.channels().iter().find(|c| &c.id == id).map(|c| c.thread_count as usize).filter(|n| *n > 0).unwrap_or(self.items.len());
                Some(format!("{n} thread{}", if n == 1 { "" } else { "s" }))
            }
            Place::Inbox => Some(b.counts().inbox_unread).filter(|n| *n > 0).map(|n| format!("{n} new")),
            Place::NeedsYou => Some(b.counts().needs_you).filter(|n| *n > 0).map(|n| format!("{n} waiting")),
            _ => None,
        }
    }

    /// The list's own edge while it has the keys (PaneBackdrop.swift's KeysEdge), as the sidebar's: round the column,
    /// in from its sides; an overlay, so nothing moves when the keys come and go.
    pub(super) fn list_keys_edge(&self, p: &Palette) -> Option<AnyElement> {
        (self.area == Area::List && self.place != Place::Today).then(|| {
            div()
                .absolute()
                .inset(pt(Parts::KEYS_EDGE_INSET))
                .rounded(pt(Radius::CARD))
                .border_pt(Parts::KEYS_EDGE)
                .border_color(p.chrome)
                .into_any_element()
        })
    }

    /// What's over a channel's rows (ThreadListView.swift:318, ChannelHeader): its topic, or a direct message's people,
    /// in the callout, dim. None for a channel with neither, and for the other places.
    pub(super) fn list_header(&self, p: &Palette) -> Option<AnyElement> {
        let words = self.header_words()?;
        Some(
            div()
                .px(pt(Shell::ROW_INSET + Space::S))
                .py(pt(Space::XS))
                .typed(TypeStyle::Callout, p)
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
            _ if next_board::is_dm(c) && !c.members.is_empty() => Some(just(&people(c, &b.members()))),
            _ => None,
        }
    }

    /// whether the open channel has threads the board hasn't sent yet: Loading… in place of "No threads yet"
    fn waiting_for_threads(&self) -> bool {
        let Place::Channel(id) = &self.place else { return false };
        self.items.is_empty() && self.board.borrow().channels().iter().find(|c| &c.id == id).is_some_and(|c| c.thread_count > 0)
    }

    /// What the list shows besides its rows, for the column's signature: the header's words, the toolbar's count,
    /// Loading… or not, the sidebar shown or not (the traffic lights' room), and the minute, so "4 min. ago" moves on as
    /// the column is drawn again.
    pub(super) fn list_sig(&self) -> String {
        format!("{:?}|{:?}|{}|{}|{}", self.header_words(), self.list_subtitle(), self.waiting_for_threads(), self.sidebar_shown, now() / 60)
    }

    /// With no rows: why (ThreadListView.swift:107 a channel's "No threads yet", :588 the Inbox's, :1068 Needs you's),
    /// or Loading… while a channel that has threads hasn't sent them yet (:117). None while there are rows.
    pub(super) fn list_empty(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.items.is_empty() {
            return None;
        }
        let p = palette(cx).clone();
        let (symbol, title, words, start) = match &self.place {
            Place::Channel(_) if self.waiting_for_threads() => return Some(loading(&p)),
            Place::Channel(_) => ("text.bubble", "No threads yet", "Start one: give it a title, say what it's about, drop in files.", true),
            Place::Inbox => (
                "tray",
                "Nothing for you yet",
                "What's asked of you, mentions, direct messages, replies to you and side threads you follow show up here.",
                false,
            ),
            Place::NeedsYou => (
                "checkmark.circle",
                "Nothing needs you",
                "Decisions for you, agents' questions you haven't answered, and what's blocked or failed on your machines show up here.",
                false,
            ),
            _ => return None,
        };
        // Start a Thread, an ink button (Tokens.swift:259): the highlight, its words in the sky's colour
        let button = start.then(|| {
            div()
                .id("list-start-thread")
                .mt(pt(Space::XS))
                .px(pt(Space::M))
                .py(pt(3.))
                .rounded(pt(Radius::CHIP))
                .bg(p.highlight)
                .text_color(p.top)
                .typed(TypeStyle::Callout, &p)
                .cursor_pointer()
                .child("Start a Thread")
                .on_click(cx.listener(|r, _, window, cx| {
                    r.run("new.thread", window, cx);
                    cx.notify();
                }))
        });
        Some(unavailable(&p, symbol, title, words).children(button).into_any_element())
    }

    /// A thread's row (ThreadListView.swift:358, ThreadRow): the dot, the title in the headline (semibold while there's
    /// something new), its badge and its time; an auto-synced thread's folder; what was said, one line, with its number
    /// and counts at the end under the pointer or while picked; an archived one dimmed, with its mark. Picked: the
    /// accent's tint while the list has the keys, else the highlight's (PaneBackdrop.swift:85).
    pub(super) fn thread_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = self.items.get(ix) else { return div().into_any_element() };
        let p = palette(cx).clone();
        let on = Some(ix) == self.item_ix;
        // showsDetails: hovering || selected (ThreadListView.swift:418), kept on Root rather than a group_hover style:
        // gpui works a style out again between prepaint and paint, and a row the pointer reaches in that frame would
        // paint details that were never prepainted ("must call prepaint before paint")
        let details_shown = on || self.hovered_item == Some(ix);
        let keys = self.area == Area::List;
        let now = now();
        let pick = alpha(if keys { p.accent } else { p.highlight }, Fill::CHIP);
        let number = t.thread.as_deref().map(|id| id.rsplit('_').next().unwrap_or(id).to_string()).unwrap_or_default();
        let line = flatten(&t.sub);

        let title = div()
            .flex_1()
            .min_w_0()
            .typed(TypeStyle::Headline, &p)
            .line_height(pt(TITLE_LINE))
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
            .child(div().mono(TypeStyle::Caption).text_color(p.dim).whitespace_nowrap().child(ago(t.at, now)));
        // Label("12", systemImage: "bubble.left") in the caption: the symbol at the caption's size, then the count
        let label = |symbol: &'static str, n: i32| {
            div().flex().items_center().gap(pt(3.)).child(icon(symbol).size(TypeStyle::Caption.size()).color(p.dim)).child(n.to_string())
        };
        let details = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .typed(TypeStyle::Caption, &p)
            .text_color(p.dim)
            .whitespace_nowrap()
            // out of the line at rest, so what was said has the whole width (ThreadListView.swift:393 `if showsDetails`)
            .when(!details_shown, |d| d.hidden())
            .child(div().mono(TypeStyle::Caption).child(format!("#{number}")))
            .when(t.replies > 0, |d| d.child(label("bubble.left", t.replies)))
            .when(t.files > 0, |d| d.child(label("paperclip", t.files)));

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
            .child(div().flex_none().mt(pt((TITLE_LINE - ROW_DOT) / 2.)).size(pt(ROW_DOT)).rounded_full().when(t.unread > 0, |d| d.bg(p.accent)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(pt(3.))
                    .child(div().flex().items_start().gap(pt(6.)).child(title).child(end))
                    .when_some(t.sync.as_ref(), |d, path| {
                        // Label("Auto-synced from …", systemImage: "arrow.triangle.2.circlepath"), caption2 medium, the tint
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(pt(3.))
                                .typed(TypeStyle::Caption2, &p)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.accent)
                                .child(icon("arrow.triangle.2.circlepath").size(TypeStyle::Caption2.size()).weight(FontWeight::MEDIUM).color(p.accent))
                                .child(div().min_w_0().truncate().child(format!("Auto-synced from {path}"))),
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
                                    .typed(TypeStyle::Callout, &p)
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
            .relative()
            .w_full()
            .px(pt(Shell::ROW_INSET))
            .py(px(1.))
            .cursor_pointer()
            .child(track(&self.rects, A_THREAD_ROW + ix as u64))
            .child(row)
            .on_hover(cx.listener(move |r, hovering: &bool, _, cx| {
                let was = r.hovered_item;
                if *hovering {
                    r.hovered_item = Some(ix);
                } else if r.hovered_item == Some(ix) {
                    r.hovered_item = None;
                }
                if r.hovered_item != was {
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |r, _, window, cx| {
                r.area = Area::List;
                r.open_item_here(ix, window, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}

/// A toolbar button: its symbol in the text's colour, at least 24 pt, a soft fill under the pointer (Tokens.swift
/// HoverTarget), as the sidebar's part of the toolbar has them.
fn tool_button(id: &'static str, symbol: &'static str, run: &'static str, p: &Palette, cx: &mut Context<Root>) -> AnyElement {
    div()
        .id(id)
        .flex_none()
        .size(pt(Parts::HOVER_TARGET))
        .flex()
        .items_center()
        .justify_center()
        .rounded(pt(Radius::CHIP))
        .cursor_pointer()
        .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
        .child(icon(symbol).color(p.text))
        .on_click(cx.listener(move |r, _, window, cx| {
            r.run(run, window, cx);
            cx.notify();
        }))
        .into_any_element()
}

/// CountBadge (ios/MessageBoard/Support/Tokens.swift:169, ThreadBadge): "@2" in the alert while some of what's new
/// mentions you, else "3 new" in the accent; none with nothing new. Mono caption2, bold, in a capsule.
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
            .px(pt(Parts::BADGE_X))
            .py(pt(Parts::BADGE_Y))
            .rounded_full()
            .bg(bg)
            .text_color(fg)
            .mono(TypeStyle::Caption2)
            .font_weight(FontWeight::BOLD)
            .line_height(gpui::relative(1.))
            .whitespace_nowrap()
            .child(text)
            .into_any_element(),
    )
}

/// ArchivedMark, compact (ios/MessageBoard/Support/ThreadArchive.swift:188): the archive box and "Archived" in caption2
/// semibold, dim, on a capsule of the dim at 12%.
fn archived(p: &Palette) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(pt(3.))
        .px(pt(5.))
        .py(pt(1.))
        .rounded_full()
        .bg(alpha(p.dim, 0.12))
        .text_color(p.dim)
        .typed(TypeStyle::Caption2, p)
        .whitespace_nowrap()
        .child(icon("archivebox").size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(p.dim))
        .child("Archived")
        .into_any_element()
}

/// ContentUnavailableView as LoadFailedView draws it (ios/MessageBoard/Support/LoadStates.swift:173): the symbol at 44
/// pt, the title in Title2 bold, the words in the callout, dim, centred, at most 420 pt across.
fn unavailable(p: &Palette, symbol: &'static str, title: &str, words: &str) -> gpui::Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(pt(Space::M))
        .p(pt(Space::XL))
        .child(icon(symbol).size(44.).color(p.dim))
        .child(div().typed(TypeStyle::Title2, p).font_weight(FontWeight::BOLD).text_color(p.text).text_center().child(title.to_string()))
        .child(div().max_w(pt(420.)).typed(TypeStyle::Callout, p).text_color(p.dim).text_center().child(words.to_string()))
}

/// LoadingView (LoadStates.swift:159): "Loading…" in the callout, dim, in the middle.
fn loading(p: &Palette) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .typed(TypeStyle::Callout, p)
        .text_color(p.dim)
        .child("Loading…")
        .into_any_element()
}

/// "Just James and Loupe." (ThreadListView.swift:335, ChannelHeader.just)
/// A direct message's people by their names ("James Briggs"), as the board's members have them; a handle for one it
/// doesn't know.
fn people(c: &next_board::Channel, members: &[next_board::Member]) -> Vec<String> {
    c.members
        .iter()
        .map(|m| members.iter().find(|x| x.id == m.id || x.handle == m.name).map(|x| x.name.clone()).unwrap_or_else(|| m.name.clone()))
        .collect()
}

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
