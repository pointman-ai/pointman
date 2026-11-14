//! Inbox and Needs you as panels, as the Swift Mac app has them (MainWindow.swift:733-743: the sidebar's rows open
//! `panelRow(.list(…))`; PanelsView.swift:601 draws InboxListView and NeedsYouListView, ThreadListView.swift:460, 917).
//! The Inbox: For you or Pinned on top, then a row per thread with something for you. Needs you: a lit row per thread
//! waiting on you. With no rows, words for why; a list that didn't refresh, the shared stale banner over its rows.
//!
//! The board gives threads (`inbox()`, `needs_you()`), so a row is a thread drawn as Swift's InboxRow and NeedsYouRow
//! draw a post: why it's there as the thread can say it (a direct message, a mention of you, else new), who wrote its
//! last post and what they said. A board with core's items has a row per item in their place (notify.rs, VEL-68): why
//! each is there, Asked of you first, Needs you's records; approvals wait for signing here.
//!
//! The panel kinds (panels.rs) call `inbox_panel` and `needs_you_panel` with their panel's key; what each panel has of
//! its own (For you or Pinned, the picked row) is kept here under that key, and goes with `drop_list_panel`.

use std::collections::HashMap;

use gpui::{AnyElement, Context, Entity, FontWeight, HighlightStyle, IntoElement, SharedString, StyledText, div, prelude::*, px};
use next_board::{Board, ListLoad};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon, palette};
use next_ui::{LoadFailure, stale_banner};

use super::Root;
use super::list::{ago, flatten, loading, now, unavailable};

/// a face in a row (NeedsYouRow's avatarSize on the Mac; the Inbox's rows the same)
const FACE: f32 = 28.;
/// the face's gap to the words (HStack spacing: 10)
const FACE_GAP: f32 = 10.;
/// the list's inset at its sides (.listStyle(.inset), as mac-inbox-light.png has it)
const INSET: f32 = 20.;
/// the separator between rows: the text's colour this faint (NSColor.separatorColor)
const SEPARATOR: f32 = 0.1;

/// Which list a panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Inbox,
    NeedsYou,
}

/// One list panel's own state, kept by its panel's key.
#[derive(Default)]
pub struct ListPanel {
    /// the Inbox on its Pinned list (InboxListView's `pinned`), else For you
    pub pinned: bool,
    /// the picked row's thread
    pub picked: Option<String>,
    /// the Pinned list, made the first time it's shown
    pub(super) pins: Option<Entity<next_pinned::PinnedView>>,
}

/// Every list panel's state, by its panel's key.
pub type ListPanels = HashMap<String, ListPanel>;

/// What a row shows, from a thread.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelRow {
    pub thread: String,
    pub title: String,
    /// why it's there, as InboxWhy has it (Replies.swift:106): "dm", "mention", "needs" or "new"
    pub why: &'static str,
    /// its channel as "#pm-velocity", or "DM" for a direct message
    pub place: String,
    /// when it last moved, in seconds since 1970
    pub at: i64,
    pub unread: bool,
    /// who wrote what's shown (its last post, else whoever started it): their handle, name, and whether an agent's
    pub handle: String,
    pub name: String,
    pub agent: bool,
    /// what they said, as one plain line
    pub words: String,
    /// one of core's items (a post, a record): what a click opens and its first line; None: a thread's row
    pub item: Option<super::notify::RowItem>,
}

impl PanelRow {
    /// `t`'s row in `which` list.
    pub fn of(t: &next_board::Thread, which: Which, b: &dyn Board) -> PanelRow {
        let channel_id = t.channel.as_option().map(|c| c.id.clone()).unwrap_or_default();
        let channels = b.channels();
        let channel = channels.iter().find(|c| c.id == channel_id);
        let dm = channel.is_some_and(next_board::is_dm);
        let place = match channel {
            Some(_) if dm => "DM".to_string(),
            Some(c) => format!("#{}", next_board::title(c)),
            None => String::new(),
        };
        let why = match which {
            Which::NeedsYou => "needs",
            Which::Inbox if dm => "dm",
            Which::Inbox if t.mentions > 0 => "mention",
            Which::Inbox => "new",
        };
        let members = b.members();
        let (handle, name, words) = match b.thread_last_post(&t.id) {
            Some(last) => (last.author.clone(), last.author_name.clone(), flatten(&last.preview)),
            None => {
                let by = t.started_by.as_option();
                let handle = by.map(|m| m.name.clone()).unwrap_or_default();
                let name = members.iter().find(|m| by.is_some_and(|by| m.id == by.id) || m.handle == handle).map(|m| m.name.clone());
                (handle.clone(), name.unwrap_or(handle), flatten(t.preview.as_deref().unwrap_or_default()))
            }
        };
        // an agent or a robot: a rounded square with its handle's letters (ProfilePicture.swift's AvatarFace)
        let agent = members.iter().find(|m| m.handle == handle).is_some_and(|m| matches!(m.kind.to_i32(), 2 | 3));
        let last = t.last_post_at.as_option().map(|at| at.seconds).unwrap_or(0);
        PanelRow {
            thread: t.id.clone(),
            title: t.title.clone(),
            why,
            place,
            at: if last > 0 { last } else { t.created_at.as_option().map(|at| at.seconds).unwrap_or(0) },
            unread: t.unread > 0,
            name: if name.is_empty() { "Someone".into() } else { name },
            handle,
            agent,
            words,
            item: None,
        }
    }

    /// InboxWhy.label, with where when it says it ("Mentioned you in #pm-velocity"; a direct message is its own place)
    pub fn kind(&self) -> String {
        if let Some(i) = &self.item {
            return i.label.clone();
        }
        let label = match self.why {
            "mention" => "Mentioned you",
            "dm" => "Direct message",
            "reply" => "Replied to you",
            "side" => "Side thread you follow",
            "needs" => "Needs you",
            _ => "New",
        };
        if self.why == "dm" || self.place.is_empty() { label.to_string() } else { format!("{label} in {}", self.place) }
    }

    /// InboxWhy.icon
    pub fn symbol(&self) -> &'static str {
        if let Some(i) = &self.item {
            return i.symbol;
        }
        match self.why {
            "mention" => "at",
            "dm" => "bubble.left.fill",
            "reply" => "arrowshape.turn.up.left.fill",
            "side" => "bubble.left.and.bubble.right.fill",
            "needs" => "hand.raised.fill",
            _ => "tray.fill",
        }
    }

    /// the thread's number as Swift's Text prints an Int: "#28,818"
    pub fn number(&self) -> String {
        let digits = self.thread.rsplit('_').next().unwrap_or(&self.thread);
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        format!("#{out}")
    }
}

impl Root {
    /// The Inbox in a panel (InboxListView, ThreadListView.swift:460): For you or Pinned on top, then For you's rows;
    /// Pinned is the Pinned list. `key`: its panel's.
    pub(super) fn inbox_panel(&mut self, key: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let state = self.list_panels.entry(key.to_string()).or_default();
        let pinned = state.pinned;
        let switch = segmented(key, pinned, &p, cx);
        let body = if pinned {
            let pins = self.list_panels.get_mut(key).map(|s| s.pins.get_or_insert_with(|| next_pinned::view(self.board.clone(), cx)).clone());
            div().flex_1().min_h_0().children(pins).into_any_element()
        } else {
            self.list_panel_body(key, Which::Inbox, &p, cx)
        };
        div().size_full().flex().flex_col().child(switch).child(body).into_any_element()
    }

    /// Needs you in a panel (NeedsYouListView, ThreadListView.swift:917): each thread waiting on you, lit. `key`: its
    /// panel's.
    pub(super) fn needs_you_panel(&mut self, key: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        self.list_panels.entry(key.to_string()).or_default();
        self.list_panel_body(key, Which::NeedsYou, &p, cx)
    }

    /// Forgets a list panel's state: its panel has closed.
    pub(super) fn drop_list_panel(&mut self, key: &str) {
        self.list_panels.remove(key);
    }

    /// The Inbox panels' Pinned lists read the board again (their rows are read as they're drawn).
    pub(super) fn reload_list_panels(&mut self, cx: &mut Context<Self>) {
        for s in self.list_panels.values() {
            if let Some(v) = &s.pins {
                v.update(cx, |v, cx| v.reload(cx));
            }
        }
    }

    /// A list's rows as the board has them now.
    pub(super) fn panel_rows(&self, which: Which) -> Vec<PanelRow> {
        let b = self.board.borrow();
        // VEL-105: Needs you's waiting devices and approvals first, each a card (approval_cards.rs)
        let mut out = if which == Which::NeedsYou { super::approval_cards::rows(&*b) } else { vec![] };
        if let Some(rows) = super::notify::item_rows(&*b, which) {
            out.extend(rows);
            return out;
        }
        let threads = match which {
            Which::Inbox => b.inbox(),
            Which::NeedsYou => b.needs_you(),
        };
        out.extend(threads.iter().map(|t| PanelRow::of(t, which, &*b)));
        out
    }

    /// How far a list has got. The board doesn't say yet for these two (asked of vel29-term2: `inbox_load`,
    /// `needs_you_load`), so they're as loaded as what it has.
    pub(super) fn panel_load(&self, _which: Which) -> ListLoad {
        ListLoad::Loaded
    }

    /// The rows, or with none why (Nothing for you yet, Loading…, Can't load); the stale banner over rows that didn't
    /// refresh.
    fn list_panel_body(&mut self, key: &str, which: Which, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.panel_rows(which);
        let load = self.panel_load(which);
        // VEL-105: cards above the rows, not rows of it: Needs you's waiting devices, the Inbox's approvals (approval_cards.rs)
        let cards = match which {
            Which::NeedsYou => self.device_cards(key, p, cx),
            Which::Inbox => self.inbox_cards(key, p, cx),
        };
        if rows.is_empty() && cards.is_empty() {
            return match load {
                ListLoad::Loading => loading(p),
                ListLoad::Failed { why, offline } => self.load_failed(p, &LoadFailure::of(&why, offline), cx),
                ListLoad::Loaded => {
                    let (symbol, title, words) = match which {
                        Which::Inbox => (
                            "tray",
                            "Nothing for you yet",
                            "What's asked of you, mentions, direct messages, replies to you and side threads you follow show up here.",
                        ),
                        Which::NeedsYou => (
                            "checkmark.circle",
                            "Nothing needs you",
                            "Decisions for you, agents' questions you haven't answered, and what's blocked or failed on your machines show up here.",
                        ),
                    };
                    unavailable(p, symbol, title, words).into_any_element()
                }
            };
        }
        let stale = match load {
            ListLoad::Failed { why, offline } => Some(stale_banner(
                SharedString::from(format!("{key}-stale-retry")),
                &why,
                offline,
                p,
                cx.listener(|r, _, window, cx| {
                    r.run("view.refresh", window, cx);
                    cx.notify();
                }),
            )
            .into_any_element()),
            _ => None,
        };
        let picked = self.list_panels.get(key).and_then(|s| s.picked.clone());
        let at = picked.as_deref().and_then(|t| rows.iter().position(|r| r.key() == t));
        let n = rows.len();
        let mut list = div().id(SharedString::from(format!("{key}-rows"))).flex_1().min_h_0().overflow_y_scroll().flex().flex_col().pt(pt(Space::S)).children(cards);
        for (i, row) in rows.into_iter().enumerate() {
            let on = at == Some(i);
            // the Inbox's line between rows: none under the last, none beside the picked one, whose tint stands alone;
            // Needs you's posts are cards of their own, its records plain rows with the line (ThreadListView.swift:1003)
            let separator = row.lined_in(which) && i + 1 < n && !on && at != Some(i + 1);
            list = list.child(self.panel_row(key, which, row, on, separator, p, cx));
        }
        div().size_full().flex().flex_col().children(stale).child(list).into_any_element()
    }

    /// A row: InboxRow (ThreadListView.swift:1134) or NeedsYouRow (NeedsYou.swift:76). The face; why it's there with its
    /// symbol, when, and a dot while there's something new; the title (the Inbox's with its number); who and what they
    /// said, two lines. Needs you's posts are lit (NeedsYouLit), its records plain; a picked row the highlight's chip.
    #[allow(clippy::too_many_arguments)]
    fn panel_row(&mut self, key: &str, which: Which, row: PanelRow, on: bool, separator: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        // VEL-105: an approval or a waiting device is a card of its own (approval_cards.rs)
        if let Some(card) = self.needs_card(key, &row, on, p, cx) {
            return card;
        }
        let needs = which == Which::NeedsYou;
        let tint = match &row.item {
            // one of core's items: its own colour (Asked of you's orange, a done record's green: notify.rs)
            Some(_) => row.tint(p),
            None if needs || row.why == "mention" => p.alert,
            None => p.accent,
        };
        let face = super::notify::record_mark(&row, p).unwrap_or_else(|| next_posts::post::face(&row.handle, &row.name, row.agent, FACE, p).into_any_element());
        let record = self.record_lines(key, &row, p, cx);
        // why it's there: the symbol in its tone, the label semibold (Needs you's with "· #channel" after it), then when
        let label = if needs && row.item.is_none() { "Needs you".to_string() } else { row.kind() };
        let what = div()
            .flex()
            .items_center()
            .gap(pt(5.))
            .typed(TypeStyle::Caption, p)
            .text_color(p.dim)
            .child(icon(row.symbol()).size(TypeStyle::Caption2.size()).color(tint))
            .child(div().min_w_0().flex_shrink().truncate().font_weight(FontWeight::SEMIBOLD).child(label))
            .when(needs && !row.place.is_empty() && record.is_none(), |d| d.child(div().min_w_0().flex_shrink().truncate().child(format!("· {}", row.place))))
            .child(div().flex_1().min_w(pt(4.)))
            .child(div().flex_none().mono(TypeStyle::Caption).whitespace_nowrap().child(ago(row.at, now())))
            .when(row.unread && !needs, |d| d.child(div().flex_none().size(pt(next_theme::tokens::Parts::DOT)).rounded_full().bg(p.accent)));
        // the title, semibold, one line; the Inbox's with its number in mono after it
        let title = div()
            .flex()
            .items_baseline()
            .gap(pt(4.))
            .typed(TypeStyle::Body, p)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.text)
            .child(div().min_w_0().flex_shrink().truncate().child(row.title.clone()))
            .when(!needs, |d| d.child(div().flex_none().mono(TypeStyle::Body).text_color(p.dim).child(row.number())));
        // who, medium in the text's colour, then what they said, dim: two lines at most
        let words = if row.words.is_empty() { row.name.clone() } else { format!("{}  {}", row.name, row.words) };
        let name = HighlightStyle { font_weight: Some(FontWeight::MEDIUM), color: Some(p.text.into()), ..Default::default() };
        let said = div()
            .line_clamp(2)
            .typed(if needs { TypeStyle::Subheadline } else { TypeStyle::Callout }, p)
            .text_color(p.dim)
            .child(StyledText::new(words).with_highlights([(0..row.name.len(), name)]));
        let inner = div()
            .flex()
            .items_start()
            .gap(pt(FACE_GAP))
            .px(pt(Space::S))
            .py(pt(Space::XS))
            .child(face)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(pt(if needs { Space::XS } else { 3. }))
                    .child(what)
                    .child(title)
                    // a record says what it says, its bar and where it is in place of who said what
                    .children(record.is_none().then_some(said))
                    .children(record),
            );
        // lit: Needs you's posts, in red; a record isn't (its themedRow has no `lit:`), its state's mark says what it is
        let lit = row.lit_in(which) && !on;
        let thread = row.thread.clone();
        let (picks, item) = (row.key().to_string(), row.item.clone());
        let panel = key.to_string();
        // dd-tasks (VEL-104): its menu where it's right-clicked (thread_writes.rs)
        let (menu_key, menu_thread, menu_unread) = (row.key().to_string(), row.thread.clone(), row.unread);
        div()
            .id(SharedString::from(format!("{key}-row-{}", row.key())))
            .relative()
            .mx(pt(INSET - Space::S))
            .my(px(2.))
            .rounded(pt(Radius::CONTROL))
            .cursor_pointer()
            .when(on, |d| d.bg(alpha(p.highlight, Fill::CHIP)))
            .when(lit, |d| d.bg(alpha(p.alert, Fill::NEEDS_CARD.of(p))).border_1().border_color(alpha(p.alert, Fill::NEEDS_EDGE.of(p))))
            .child(inner)
            .when(separator, |d| {
                d.child(div().absolute().bottom(px(-2.)).left(pt(Space::S + FACE + FACE_GAP)).right(pt(Space::S)).h(px(1.)).bg(alpha(p.text, SEPARATOR)))
            })
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |r, e: &gpui::MouseDownEvent, _, cx| {
                r.open_panel_row_menu(which, &menu_key, &menu_thread, menu_unread, e.position, cx)
            }))
            .on_click(cx.listener(move |r, _, _, cx| {
                if let Some(s) = r.list_panels.get_mut(&panel) {
                    s.picked = Some(picks.clone());
                }
                match &item {
                    Some(item) => r.open_row_item(item, cx),
                    None => {
                        r.show_thread(&thread, cx);
                    }
                }
                cx.notify();
            }))
            .into_any_element()
    }
}

/// For you or Pinned (InboxListView's picker, ThreadListView.swift:596): a segmented control, centred, the picked
/// segment in the theme's chrome with the sky's colour on it, the other on the track's quaternary, as the projects'
/// board has it.
fn segmented(key: &str, pinned: bool, p: &Palette, cx: &mut Context<Root>) -> AnyElement {
    let mut track = div().flex().items_center().p(pt(1.)).rounded(pt(Radius::CHIP)).bg(p.quaternary);
    for (i, (words, pins)) in [("For you", false), ("Pinned", true)].into_iter().enumerate() {
        let on = pinned == pins;
        let panel = key.to_string();
        track = track.child(
            div()
                .id(SharedString::from(format!("{key}-show-{i}")))
                .px(pt(10.))
                .py(pt(2.))
                .rounded(pt(Radius::CHIP - 1.))
                .typed(TypeStyle::Body, p)
                .text_color(if on { p.top } else { p.text })
                .when(on, |d| d.bg(p.chrome))
                .cursor_pointer()
                .child(words)
                .on_click(cx.listener(move |r, _, _, cx| {
                    if let Some(s) = r.list_panels.get_mut(&panel) {
                        if s.pinned != pins {
                            s.pinned = pins;
                            s.picked = None;
                        }
                    }
                    cx.notify();
                })),
        );
    }
    div().flex_none().flex().justify_center().px(pt(12.)).py(pt(6.)).child(track).into_any_element()
}
