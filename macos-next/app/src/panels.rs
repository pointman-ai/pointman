//! The main window's panels (the Mac app's Panels.swift and PanelsView.swift): the column right of the thread list is a
//! tree of panels, tmux's way, kept by next-panes' tile tree. With one panel it's the window as it always was: the open
//! thread. ⌘D or ⌃W v opens a panel, which asks "What goes here?" (a picker: type to find, ↑↓ and ↩, or a row's
//! number; Esc closes it); ⌃W h l (⌥⌘← →) move the keys across the panels and on to the thread list and the sidebar.
//!
//! A thread panel's posts and reply box: the focused thread panel's are the window's own (`Root::posts_view`,
//! `Root::reply`, the list's selection), so every key and the list work on the panel with the focus. The others keep
//! theirs in their `Slot` until they're focused again. A panel drags by its bar onto another, landing on the side the
//! pointer is nearest (Esc cancels). The gap between two panels is a divider: drag it to share the room differently (its
//! share in a pill while it moves), double-click it to even every panel out; keys resize too.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::collections::HashMap;

use gpui::{AnyElement, Context, Entity, Focusable, IntoElement, SharedString, Window, div, prelude::*, relative, rems};
use next_actions::Stroke;
use next_board::PaneBar;
use next_panes::tiles::{Axis, Content, Dir, Node as TreeNode, Tile, TileId, Tiles, Zone};
use next_reply::ReplyBox;
use next_theme::palette;
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use serde_json::{Map, Value};

use super::{Area, Root};
use crate::kept::{self, SAxis, SNode, SPanel, Saved, SavedLayout, Store, What};
use crate::terminals::{self, PanelEvent, TerminalPanel};

/// side threads, inside their thread's panel or in panels of their own (a child of this module)
#[path = "sides.rs"]
pub mod sides;
/// what an agent arranges on this Mac's screen, followed in the panels (VEL-85; a child of this module: it reaches
/// the panels' own makers)
#[path = "arranged.rs"]
pub mod arranged;
/// dd-tasks: task and file panels (a child of this module)
#[path = "task_panels.rs"]
pub mod task_panels;
/// dd-files: a page that's a file, live in a panel and following its newest version (a child of this module)
#[path = "artifact.rs"]
pub mod artifact;
/// VEL-103: a web link clicked in a post, in a page panel beside its thread (a child of this module)
#[path = "page_links.rs"]
pub mod page_links;
pub use sides::{Side, SidePlace};

/// the panels' node ids: 40_000 to 49_999. A panel's: 40_100 + 40 a place (its tile id mod 200) + one of these
pub const A_PANELS: u64 = 40_000;
pub const A_PANEL0: u64 = 40_100;
pub const P_PANEL: u64 = 0;
pub const P_CLOSE: u64 = 1;
pub const P_FIELD: u64 = 2;
/// a workflow's instructions on top of the panel (FLOW-4): the card, its text, Done, Hide, and the tab that shows them again
pub const P_INSTR: u64 = 3;
pub const P_INSTR_TEXT: u64 = 4;
pub const P_INSTR_DONE: u64 = 5;
pub const P_INSTR_HIDE: u64 = 6;
pub const P_INSTR_SHOW: u64 = 7;
/// the strip's Split Right and Split Down (PanelsView.swift's strip)
pub const P_SPLIT_RIGHT: u64 = 8;
pub const P_SPLIT_DOWN: u64 = 9;
/// a picker's rows: P_ROW0 + its number (up to 20)
pub const P_ROW0: u64 = 10;
pub const P_ROWS: u64 = 20;
/// the strip's ⋯ menu, and its Zoom (or Unzoom) and Even Out
pub const P_MENU: u64 = 30;
pub const P_MENU_ZOOM: u64 = 31;
pub const P_MENU_EVEN: u64 = 32;
/// an agent's session's Take Over or Give Back, on its terminal panel's strip
pub const P_KEYS: u64 = 33;
/// dd-panes-term (VEL-103): a terminal panel's ⋯ menu rows for an agent in its shell: Take Back from @x, or Let an Agent
/// Read… and Let an Agent Type… (terminals::panel_hand_over), in order
pub const P_MENU_HAND0: u64 = 37;
pub const P_MENU_HAND1: u64 = 38;
/// a terminal's link this app can't show (Swift's AppModel.showTerminal notice)
pub const TERMINAL_NOT_HERE: &str = "This app can't show that terminal: only the app that opened it holds its key.";
/// the panel's bar (VEL-75's panel headers, a: one bar)
pub const P_BAR: u64 = 34;
/// VEL-213: the bar's gear, on a panel with settings
pub const P_GEAR: u64 = 39;
/// with the bar shown on hover (`app.panes.bar`), the band at the panel's top where the pointer shows it
pub const P_TOP: u64 = 35;
/// the band's height: the bar's and a little more (PanelFrame.band)
pub const TOP_BAND: f32 = 42.;
/// with the bar shown on hover, how far down a workflow's instructions sit: under where the bar shows (PanelsView.swift)
pub const HOVER_INSTRUCTIONS: f32 = 30.;
/// with a hover bar over a thread panel, what covers the thread's own header under it
pub const P_COVER: u64 = 36;
/// VEL-234: a file panel's name, over its file where no bar says it (a panel has 40 parts: this shares the thread's cover's)
pub const P_FILE_NAME: u64 = P_COVER;
/// with no bar (`app.panes.bar` Hidden): the height of the invisible strip at the panel's top that drags it (VEL-219)
pub const GRIP: f32 = 6.;
/// the dividers between panels: A_DIVIDER0 + the split's place in the tree (its order, depth first), up to 89
pub const A_DIVIDER0: u64 = 40_010;
/// the saved layouts' line under several panels: each layout's button (A_LAYOUT0 + its index), Save Layout's +, its name
/// field and buttons
pub const A_LAYOUT0: u64 = 49_900;
pub const A_LAYOUT_ADD: u64 = 49_910;
pub const A_LAYOUT_NAME: u64 = 49_911;
pub const A_LAYOUT_SAVE: u64 = 49_912;
pub const A_LAYOUT_UPDATE: u64 = 49_913;
pub const A_LAYOUT_CANCEL: u64 = 49_914;
/// a layout's menu (a right-click on its button, Swift's contextMenu): Save the Window Here, Delete
pub const A_LAYOUT_MENU_SAVE: u64 = 49_915;
pub const A_LAYOUT_MENU_DELETE: u64 = 49_916;
pub const A_PANELS_END: u64 = 50_000;

pub fn panel_node(tile: TileId, part: u64) -> u64 {
    A_PANEL0 + (tile % 200) * 40 + part
}

use next_theme::icon;
use next_theme::tokens::{Fill, Parts, Radius, Shell, Space, TypeStyle, Typed, alpha, over, pt, sky_at};

/// KeyPicker.swift's fills: its field and rows (the text colour at 0.05), and the row Return picks (the accent at 0.22,
/// its edge at 0.6). // vel63-token
struct PickFill;
impl PickFill {
    const FIELD: f32 = 0.05;
    const PICKED: f32 = 0.22;
    const PICKED_EDGE: f32 = 0.6;
}

/// What a panel shows, as its SF Symbol (PanelTree.swift's PanelKind.symbol and PanelList.symbol).
fn panel_symbol(panel: Option<&Panel>) -> &'static str {
    match panel {
        None => "plus.square.dashed",
        Some(Panel::Thread(_)) => crate::sidebar::CHANNEL_ICON,
        Some(Panel::Side(_)) => "bubble.left",
        Some(Panel::Project(_)) => "rectangle.split.3x1",
        Some(Panel::Workflows(_)) => "arrow.triangle.branch",
        Some(Panel::Today(_)) => "sun.horizon",
        Some(Panel::Todos(_)) => "checklist",
        // the trace extension's panes, as an extension's pane is
        Some(Panel::Traces(_) | Panel::Trace(..)) => "square.on.square",
        Some(Panel::Extensions(_)) => "puzzlepiece.extension",
        // one extension's pane (PanelKind.pane)
        Some(Panel::Pane(..)) => "square.on.square",
        Some(Panel::Settings(_)) => "gearshape",
        Some(Panel::Terminal(..)) => "apple.terminal",
        Some(Panel::Pinned(_)) => "pin",
        Some(Panel::Machines(_)) => "desktopcomputer",
        Some(Panel::Telemetry(_)) => "chart.bar.xaxis",
        Some(Panel::Inbox) => "tray",
        Some(Panel::NeedsYou) => "hand.point.up.left",
        Some(Panel::Page(_)) => "globe",
        Some(Panel::Kept(c)) => kind_symbol(c.get("kind").and_then(|k| k.as_str()).unwrap_or_default()),
        Some(Panel::Card(c)) => c.symbol(),
    }
}

/// A panel kind's SF Symbol, by its name in a layout (PanelKind.symbol).
fn kind_symbol(kind: &str) -> &'static str {
    match kind {
        "thread" => crate::sidebar::CHANNEL_ICON,
        "accounts" => "gauge.with.dots.needle.50percent",
        "terminal" => "apple.terminal",
        "file" => "doc",
        "artifact" => "doc.richtext",
        "page" => "globe",
        "inbox" => "tray",
        "project" => "rectangle.split.3x1",
        "extensions" => "puzzlepiece.extension",
        "profile" => "person.crop.circle",
        "item" => "checkmark.square",
        "attachments" => "paperclip",
        _ => "square.on.square",
    }
}

/// A picker row's SF Symbol (PanelChooser's rows: each kind's, Inbox's lists' own).
fn row_symbol(kind: Kind) -> &'static str {
    match kind {
        Kind::Thread => crate::sidebar::CHANNEL_ICON,
        Kind::Project => "rectangle.split.3x1",
        Kind::Rota => "gauge.with.dots.needle.50percent",
        Kind::Terminal => "apple.terminal",
        Kind::File => "doc",
        Kind::Artifact => "doc.richtext",
        Kind::Inbox => "tray",
        Kind::NeedsYou => "hand.point.up.left",
        Kind::Machines => "desktopcomputer",
        Kind::Usage => "chart.bar.xaxis",
        Kind::Pinned => "pin",
        Kind::Workflows => "arrow.triangle.branch",
        Kind::Today => "sun.horizon",
        Kind::Todos => "checklist",
        Kind::Extensions => "puzzlepiece.extension",
        Kind::Traces | Kind::Pane(_) => "square.on.square",
        Kind::PaneOn(..) => "desktopcomputer",
    }
}

/// A layout's picture, 18 by 12 (LayoutPicture): a box per panel, the thread ones a little stronger, in the accent while
/// it's the one in use.
fn layout_picture(tree: &SNode, on: bool, p: &next_theme::Palette) -> gpui::Div {
    fn node(n: &SNode, color: gpui::Rgba) -> gpui::Div {
        match n {
            SNode::Leaf { panel } => {
                let thread = panel.content.as_ref().and_then(|c| c.get("kind")).and_then(|k| k.as_str()) == Some("thread");
                div().size_full().rounded(gpui::px(1.)).bg(alpha(color, if thread { 0.75 } else { 0.4 }))
            }
            SNode::Split { axis, ratio, first, second } => {
                let share = relative(*ratio as f32);
                let a = div().flex_none().flex().child(node(first, color));
                let a = match axis {
                    SAxis::H => a.w(share).h_full(),
                    SAxis::V => a.h(share).w_full(),
                };
                let b = div().flex_1().min_w_0().min_h_0().flex().child(node(second, color));
                let whole = div().size_full().flex().gap(gpui::px(1.));
                match axis {
                    SAxis::H => whole.flex_row(),
                    SAxis::V => whole.flex_col(),
                }
                .child(a)
                .child(b)
            }
        }
    }
    div().flex_none().flex().w(pt(18.)).h(pt(12.)).child(node(tree, if on { p.accent } else { p.dim }))
}

/// What a panel says when it has nothing to show (SwiftUI's ContentUnavailableView): the list's one empty state
/// ([`super::list::unavailable`]), in the middle of the space the panel gives it
fn unavailable(p: &next_theme::Palette, symbol: &'static str, title: &str, note: &str) -> gpui::Div {
    div().flex_1().min_h_0().min_w_0().flex().child(super::list::unavailable(p, symbol, title, note))
}

/// A panel's edge (PanelEdge), over what it shows: the theme's edge, or the keys' mark (the chrome, 1.5) while it has
/// them, on its own edge. A stroke only: it takes no clicks.
/// a panel's edge line (points): the keys' while it has them
fn edge_width(marked: bool) -> f32 {
    if marked { Parts::KEYS_EDGE } else { 1. }
}

fn edge(p: &next_theme::Palette, marked: bool) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .rounded(pt(Radius::CARD))
        .border(gpui::px(edge_width(marked)))
        .border_color(if marked { p.chrome } else { p.edge })
}

/// A panel's bar as last painted: its top, the height its words take and its width (points), its words' width and
/// the rem (the window's px), and its terminal's keys button's width (points), NaN before its first paint (VEL-75)
#[derive(Clone, Copy, Debug)]
pub struct Bar {
    pub top: f32,
    pub words: f32,
    pub width: f32,
    pub words_px: f32,
    pub rem: f32,
    pub keys: f32,
}

impl Default for Bar {
    fn default() -> Bar {
        Bar { top: f32::NAN, words: f32::NAN, width: f32::NAN, words_px: f32::NAN, rem: f32::NAN, keys: f32::NAN }
    }
}

/// Each panel's bar as last painted, by tile
pub type Bars = std::rc::Rc<std::cell::RefCell<HashMap<TileId, Bar>>>;

/// A bar narrower than this (points) puts Split Right and Split Down in its ⋯ menu, so its title keeps room for a few
/// words beside the ⋯ and Close (VEL-75: a narrow panel shows its whole name, at the largest text too)
pub const NARROW_BAR: f32 = 288.;

/// Fewer letters than this of a title, or of a where-line's first piece, don't show: they'd be a sliver ("…", "#…")
const FEWEST_LETTERS: usize = 3;

/// What a bar has room for besides its words (VEL-75). Its words go first (they take what's left), then the kind's
/// icon, then its spaces close up (`tight`), then its number (⌘-number, VoiceOver and its help tag still name the
/// panel); ⋯ and Close always stay.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    icon: bool,
    tight: bool,
    number: bool,
}

/// A bar `width` points wide: what it has room for, with the kind's icon or not (a thread's bar has none), a terminal's
/// keys button `keys` points wide (0: none) and Split Right and Split Down beside ⋯ and Close or not. Before its first
/// paint (NaN), everything.
fn bar_fit(width: f32, icon: bool, keys: f32, splits: bool) -> Fit {
    let need = |icon: bool, tight: bool, number: bool| {
        let (space, between) = if tight { (Space::XXS, 0.) } else { (Space::S, Space::S) };
        let gap = space;
        let buttons = if splits { 4. } else { 2. };
        let controls = buttons * Parts::HOVER_TARGET + (buttons - 1.) * between + if keys > 0. { keys + between } else { 0. };
        // its edges, then the number, the icon and the words (none left), each with its gap, then the buttons
        2. * space + if number { Parts::PANEL_BADGE + gap } else { 0. } + if icon { Parts::BAR_ICON + gap } else { 0. } + gap + controls
    };
    let fits = |icon, tight, number| width.is_nan() || need(icon, tight, number) <= width;
    if fits(icon, false, true) {
        Fit { icon, tight: false, number: true }
    } else if fits(false, false, true) {
        Fit { icon: false, tight: false, number: true }
    } else {
        Fit { icon: false, tight: true, number: fits(false, true, true) }
    }
}

/// How a bar shows its title at its words' width (VEL-75): on two lines at most, one in a narrow bar (VEL-89)
#[derive(Clone, Debug, PartialEq)]
enum Title {
    /// gpui's clamp draws it whole
    Whole,
    /// gpui's clamp cuts its last line with "…" (VEL-65)
    Clamped,
    /// a first word too long for its line, cut on that line
    Cut(String),
    /// too narrow for a few letters: none of it shows (its help tag and VoiceOver have it)
    Gone,
}

impl Title {
    /// what a bar shows of `title` at the width its `lines` lay it out in, on `most` lines
    fn of(title: &str, lines: &mut impl Lines, most: usize) -> Title {
        if !shows_some(title, lines) {
            Title::Gone
        } else if let Some(cut) = long_word_cut(title, lines) {
            Title::Cut(cut)
        } else if lines.count(title.trim(), most + 1) > most {
            Title::Clamped
        } else {
            Title::Whole
        }
    }
}

/// What a thread panel's bar says under its title, its thread's own header gone (VEL-75's panel headers, a: one bar):
/// the where-line's pieces, the loading word and Archived.
#[derive(Clone, Debug, PartialEq)]
struct About {
    pieces: Vec<String>,
    loading: Option<&'static str>,
    archived: bool,
}

impl About {
    fn of(v: &next_posts::ThreadView) -> About {
        About { pieces: v.where_pieces(), loading: v.loading_word(), archived: v.archived() }
    }

    /// what VoiceOver reads after the panel's name: all of it, as the bar shows it with room for everything
    fn said(&self) -> String {
        let mut said = vec![self.pieces.join(" · ")];
        said.extend(self.loading.map(str::to_string));
        if self.archived {
            said.push("Archived".into());
        }
        said.retain(|s| !s.is_empty());
        said.join(", ")
    }
}

/// The where-line's pieces as the bar lays them out: the first as it is, each after it with its "·" in front, so a piece
/// that doesn't fit goes with its dot and the line never ends on a bare "·"
fn where_items(pieces: &[String]) -> Vec<String> {
    pieces.iter().enumerate().map(|(i, s)| if i == 0 { s.clone() } else { format!("· {s}") }).collect()
}

/// A thread panel's where-line in its bar (VEL-75): its pieces on one line, those that don't fit going whole from the end,
/// each with its "·" (they wrap onto a second line the row hides), so a narrow panel says "pm-velocity · Thread 30001",
/// never "…Thread 30001 ·" or "6 fi"; the first alone, too long, ends in "…". Then the loading word and Archived
/// (ThreadArchive.swift:188's ArchivedMark), which always stay.
fn where_row(about: &About, p: &next_theme::Palette) -> AnyElement {
    let line = TypeStyle::Footnote.size() * TypeStyle::Footnote.leading(p);
    let pieces = where_items(&about.pieces).into_iter().enumerate().map(|(i, s)| {
        if i == 0 {
            div().min_w_0().line_clamp(1).text_ellipsis().child(s)
        } else {
            div().flex_none().ml(pt(3.)).whitespace_nowrap().child(s)
        }
    });
    div()
        .flex()
        .items_center()
        .gap(pt(Space::XS))
        .min_w_0()
        .typed(TypeStyle::Footnote, p)
        .text_color(p.dim)
        .child(div().flex().flex_wrap().min_w_0().h(pt(line)).overflow_hidden().children(pieces))
        .children(about.loading.map(|w| div().flex_none().whitespace_nowrap().child(format!("· {w}"))))
        .when(about.archived, |d| d.child(next_posts::archived_mark(p)))
        .into_any_element()
}

/// How a bar lays out its title (VEL-75): where a line of it ends, and a line cut to end in "…"
trait Lines {
    /// where the first line of `s` ends, if it doesn't all fit on one
    fn first_break(&mut self, s: &str) -> Option<usize>;
    /// `s` cut to one line ending in "…"
    fn cut(&mut self, s: &str) -> String;
    /// how many lines `s` takes, counting up to `most`
    fn count(&mut self, s: &str, most: usize) -> usize {
        let (mut n, mut rest) = (1, s);
        while n < most {
            match self.first_break(rest).filter(|at| *at > 0 && *at < rest.len()) {
                Some(at) => {
                    rest = rest[at..].trim_start();
                    n += 1;
                }
                None => break,
            }
        }
        n
    }
}

/// Whether at least the first few letters of `text`, and their "…", fit on one line (VEL-75): fewer are a sliver, and
/// the bar drops it whole
fn shows_some(text: &str, lines: &mut impl Lines) -> bool {
    let text = text.trim();
    let head: String = text.chars().take(FEWEST_LETTERS).collect();
    let probe = if head.len() == text.len() { head } else { format!("{}…", head.trim_end()) };
    lines.first_break(&probe).is_none()
}

/// gpui's own line wrapper at the title's font, size and width: the lines it draws
struct Wrapper(gpui::LineWrapperHandle, gpui::Pixels);

impl Lines for Wrapper {
    fn first_break(&mut self, s: &str) -> Option<usize> {
        let width = self.1;
        self.0.wrap_line(&[gpui::LineFragment::text(s)], width).next().map(|b| b.ix)
    }

    fn cut(&mut self, s: &str) -> String {
        self.0.truncate_line(s.to_string().into(), self.1 - gpui::px(1.), "…", &mut vec![]).to_string()
    }
}

/// A word's letters as gpui's wrapper keeps them together (LineWrapper::is_word_char, ASCII and Latin, and "…" with
/// the word before it)
fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '\u{00C0}'..='\u{024F}' | '\u{0400}'..='\u{04FF}') || "-_.'$%@#^~,=:…".contains(c)
}

/// A title whose first word is too long for its line, cut to that one line ending in "…": gpui would break the word
/// across two ("Termin / al"). None when gpui's own clamp draws it right, its last line ending in "…" (VEL-65).
fn long_word_cut(text: &str, lines: &mut impl Lines) -> Option<String> {
    let text = text.trim();
    let at = lines.first_break(text).filter(|at| *at > 0 && *at < text.len())?;
    let (head, tail) = text.split_at(at);
    let mid_word = head.chars().last().is_some_and(word_char) && tail.chars().next().is_some_and(word_char);
    mid_word.then(|| lines.cut(text))
}

/// What part of a bar a [`bar_measure`] records
#[derive(Clone, Copy, PartialEq)]
enum Measure {
    /// the bar's top and width
    Bar,
    /// its words' height and width, and the rem
    Words,
    /// its terminal's keys button's width
    Keys,
}

/// Records a panel's bar as it's painted: the bar's top and width, its words' height and width, or its keys button's
/// width, in points (the window's px over the rem, as the status line's keys do), and the rem. A change draws the window
/// again once this frame is done (a window refreshed while it draws isn't drawn again), so the bars side by side take
/// one height a frame later; the words' height doesn't hang on the bar's, so the second frame changes nothing.
fn bar_measure(bars: &Bars, id: TileId, what: Measure) -> impl IntoElement + use<> {
    let bars = bars.clone();
    gpui::canvas(
        |_, _, _| (),
        move |b, _, window, cx| {
            let points = |px: gpui::Pixels| f32::from(px) * 16. / f32::from(window.rem_size());
            let mut bars = bars.borrow_mut();
            let e = bars.entry(id).or_default();
            let mut moved = false;
            let mut set = |was: &mut f32, now: f32| {
                if was.is_nan() || (*was - now).abs() > 0.5 {
                    *was = now;
                    moved = true;
                }
            };
            match what {
                Measure::Bar => {
                    set(&mut e.top, points(b.top()));
                    set(&mut e.width, points(b.size.width));
                }
                Measure::Words => {
                    set(&mut e.words, points(b.size.height));
                    set(&mut e.words_px, f32::from(b.size.width));
                    set(&mut e.rem, f32::from(window.rem_size()));
                }
                Measure::Keys => set(&mut e.keys, points(b.size.width)),
            }
            if moved {
                cx.defer(|cx| cx.refresh_windows());
            }
        },
    )
    .absolute()
    .top(gpui::px(0.))
    .left(gpui::px(0.))
    .right(gpui::px(0.))
    .bottom(gpui::px(0.))
}

/// What a picker row puts in its panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Thread,
    Project,
    Rota,
    Terminal,
    File,
    Artifact,
    Inbox,
    NeedsYou,
    Machines,
    Usage,
    Pinned,
    Workflows,
    Extensions,
    Traces,
    /// VEL-208: Today (next-today), the window's one
    Today,
    /// MB-1252: your todos alone, as Today has them
    Todos,
    /// one of the panes the running extensions declare to be picked by hand, by its place in that list
    /// (`next_board::extensions::menu_panes`), in a panel of its own (VEL-89, VEL-203; PanelChooser's menu panes, after its
    /// kinds)
    Pane(u16),
    /// EXT-213: that pane on one of the machines its machine list offers (`next_board::extensions::pane_machines`), by
    /// their places in those lists
    PaneOn(u16, u8),
}

/// A row of What goes here?: its number, what it puts in the panel, its title, why it can't go here yet if it can't,
/// and a dim word after the title (a pane's extension, as PanelChooser's menu rows have).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub n: usize,
    pub kind: Kind,
    pub title: SharedString,
    pub why: Option<&'static str>,
    pub detail: Option<SharedString>,
}

/// VEL-103: rota's Claude accounts as an extension pane's spec (Swift's `PaneRequest.accounts`): on the machine a
/// `rota/accounts@mac-m4` source names, else wherever a node runs it.
pub fn rota_spec(source: Option<&str>) -> Map<String, Value> {
    let mut s = Map::new();
    s.insert("extension".into(), Value::from("rota"));
    s.insert("open".into(), Value::from("accounts"));
    s.insert("target".into(), Value::Object(Map::new()));
    if let Some(m) = source.and_then(|s| s.split_once('@')).map(|(_, m)| m).filter(|m| !m.is_empty()) {
        s.insert("machine".into(), Value::from(m));
    }
    s
}

/// Whether a pane's spec is rota's accounts.
fn is_rota(spec: &Map<String, Value>) -> bool {
    spec.get("extension").and_then(Value::as_str) == Some("rota") && spec.get("open").and_then(Value::as_str) == Some("accounts")
}

/// A rota accounts pane's source, as Swift keeps it: `rota/accounts@<its machine>`, None with no machine named.
fn rota_source(spec: &Map<String, Value>) -> Option<String> {
    spec.get("machine").and_then(Value::as_str).filter(|m| !m.is_empty()).map(|m| format!("rota/accounts@{m}"))
}

/// VEL-212: the one Traces pane's views, in its switch's order: the traces running now (what Traces opens on), the
/// channel shown's trace, and every trace. All three are core's (MB-1007): Next's navigator, live only or not, and its
/// trace view.
pub const TRACE_VIEWS: [&str; 3] = ["Live", "Channel", "All"];

/// VEL-103: how long the panels stay as they are before they're saved to core (Swift's LayoutSync: 0.7 s, so a divider
/// dragged is one save, not fifty)
pub const CORE_SETTLE: std::time::Duration = std::time::Duration::from_millis(700);

/// What goes here?'s rows (VEL-212, James's order): the nine he picks most, numbered 1–9, then the kinds you find by
/// typing; the extensions' panes follow the kinds. Needs you isn't one: it's inside Today. Extensions is the extensions
/// manager, as the Mac app's (VEL-189).
pub const ROWS: [(Kind, &str, Option<&str>); 15] = [
    (Kind::Thread, "Channel", None),
    (Kind::Today, "Today", None),
    (Kind::Extensions, "Extensions", None),
    (Kind::Traces, "Traces", None),
    (Kind::Project, "Project", None),
    (Kind::Pinned, "Pinned", None),
    (Kind::Workflows, "Workflows", None),
    (Kind::Usage, "Telemetry", None),
    (Kind::Machines, "Machines", None),
    (Kind::Terminal, "Terminal", None),
    (Kind::Todos, "Todos", None),
    (Kind::Inbox, "Inbox", None),
    (Kind::Rota, "Rota", None),
    (Kind::File, "File", Some("from a post's file")),
    (Kind::Artifact, "Artifact", Some("from a post's file")),
];

/// VEL-213: what a panel's gear opens (`Root::gear`).
pub enum Gear {
    Project(Entity<next_projects::ProjectsView>),
    /// its extension's Settings page, by its place in `menu_panes`
    Extension(u16),
}

/// A thread panel's own views while another thread panel has the window's.
pub struct Slot {
    pub thread: Option<String>,
    pub posts_view: Option<Entity<next_posts::ThreadView>>,
    pub posts_thread: Option<String>,
    pub reply: Entity<ReplyBox>,
    pub reply_thread: Option<String>,
    pub post_ix: Option<usize>,
}

pub enum Panel {
    /// a thread: `None` while it's the active one (its views are the window's)
    Thread(Option<Slot>),
    Project(Entity<next_projects::ProjectsView>),
    Workflows(Entity<next_workflows::WorkflowsView>),
    /// VEL-208: the window's one Today (`Root::today`), in a panel: one panel at most shows it
    Today(Entity<next_today::TodayView>),
    /// MB-1252: your todos alone, a view of its own on the same todos
    Todos(Entity<next_today::TodayView>),
    Traces(Entity<next_trace::NavigatorView>),
    /// one thread's trace, popped out of a navigator (⌥↩), and its thread
    Trace(Entity<next_trace::TraceView>, String),
    /// the extensions manager (VEL-189, ExtensionsManager.swift)
    Extensions(Entity<next_extensions::ManagerView>),
    /// one extension's pane in a panel of its own (VEL-89, Swift's `.pane` panel): its view keeps its spec; and the
    /// thread it was opened beside, if one
    Pane(Entity<next_panes::PanesView>, Option<i64>),
    /// EXT-182: an extension's page in Settings in a panel of its own, Settings' own view on that one page (it keeps its
    /// extension's id)
    Settings(Entity<next_settings::SettingsView>),
    /// a terminal (TerminalPanel.swift): one of the board's, or Open a terminal; and what a layout said it held, kept as
    /// it came until it opens another
    Terminal(Entity<TerminalPanel>, Option<Map<String, Value>>),
    /// your pinned posts and side threads (PinnedListView.swift), read-only
    Pinned(Entity<next_pinned::PinnedView>),
    /// your machines: what's wrong first, each with its nodes (ThreadListView.swift's MachinesListView), read-only
    Machines(Entity<next_machines::MachinesView>),
    /// VEL-103: the telemetry board (next-trace's TelemetryView, Swift's TelemetryView in a panel: an Inbox panel on its
    /// Telemetry list)
    Telemetry(Entity<next_trace::TelemetryView>),
    /// the Inbox (an Inbox panel on its own list): list.rs draws it and keeps its state under the panel's key
    Inbox,
    /// Needs you (an Inbox panel on its Needs you list), as the Inbox
    NeedsYou,
    /// a side thread in a panel of its own (moved out of its thread's, ⇧⌘O)
    Side(Side),
    /// a web page (page.rs, VEL-85): one an agent opened, or the Mac app's page panel
    Page(Entity<crate::page::PagePanel>),
    /// a panel the Mac app left that Next can't show yet (a terminal, a file, a page…): kept as it came, so saving the
    /// window doesn't lose it
    Kept(Map<String, Value>),
    /// dd-tasks: a task's card, or a file (task_panels.rs)
    Card(task_panels::Card),
}

/// An empty panel's picker: what's typed in its field, and the row it's on. EXT-213: or, for a menu pane on two or more
/// machines (by its place in `menu_panes`), which machine it opens on, with the panel it's switching (its key), if any,
/// to go back to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picker {
    pub query: String,
    pub at: usize,
    pub machines: Option<u16>,
    pub back: Option<String>,
}

pub struct Panels {
    pub tiles: Tiles,
    /// what each hosted tile holds, by its key (`Content::Host`): kept after it's closed, for Reopen
    pub held: HashMap<String, Panel>,
    /// the thread panel whose views are the window's
    pub active: Option<String>,
    /// each empty tile's picker, by tile id
    pub pickers: HashMap<TileId, Picker>,
    /// each picker's scroll, so the row the keys are on is kept in sight (VEL-89: a row per pane makes it long)
    pub picker_scrolls: std::cell::RefCell<HashMap<TileId, gpui::ScrollHandle>>,
    /// the reply box had the keys when the terminal beside the panels took them: Focus Left gives them back to it
    pub typing_before_terminal: bool,
    /// while a panel is dragged by its bar: the panel under the pointer and the side of it the pointer is nearest
    pub drop_at: Option<(TileId, Zone)>,
    /// while a divider is dragged: its split's path from the root and the first side's share, shown in a pill
    pub dragging: Option<(Vec<bool>, f32)>,
    /// each panel's id as the Mac app keeps it (a UUID), by its tile: given when it's first kept, and kept with it
    pub ids: HashMap<TileId, String>,
    /// the saved layouts (⌃1–9) and the one in use, as Panels.swift keeps them
    pub layouts: Vec<SavedLayout>,
    pub current: Option<usize>,
    /// side threads open inside panels, as the Mac app left them (Next opens none there yet)
    pub sides: Option<Value>,
    /// a thread or Project panel's `pane` spec as its layout gave it (who opened it, its state, a workflow's
    /// instructions), by its panel's key, with what the panel was on: kept in the layout while it's still on that
    pub specs: HashMap<String, (What, Map<String, Value>)>,
    /// instructions put away (Hide, Esc), by panel id: the text that was, so others coming show again. This Mac's alone,
    /// never the layout's (PaneInstructionsHidden)
    pub hidden: HashMap<String, String>,
    /// each thread panel's side thread open inside it, by the panel's key (InPanelSides.open)
    pub inside: HashMap<String, Side>,
    /// the panels whose side thread has the keys: inside one, its half; the rest, their main stream (InPanelSides.keyed)
    pub keyed: std::collections::HashSet<String>,
    /// a Project panel's project from a kept layout, by its panel's key, until its board has loaded and opens it
    pub wants: HashMap<String, String>,
    /// where the panels are kept, and what was written there last
    pub store: Store,
    pub kept: Vec<u8>,
    /// VEL-103: the layout last saved to core (`keep_panels`), and one waiting to settle with when it was first seen
    pub core_sent: Option<Value>,
    pub core_due: Option<(Value, std::time::Instant)>,
    /// VEL-142: the thread a kept panel was on that hasn't opened in it yet (its channel's threads still coming, or they
    /// didn't come in time), with the panel's key: the panel keeps it in what's saved, here and to core, until it shows
    /// a thread, so a launch that couldn't reopen it doesn't save it away
    pub reopen: Option<(String, String)>,
    /// VEL-199: the place the window was on as that kept panel began waiting, while it stays there: a channel's first
    /// thread doesn't open in the waiting panel then (`sync_board`). Let go once you go somewhere else (`set_place`)
    pub reopen_in: Option<super::sidebar::Place>,
    /// Save Layout's name field, while it's open (⇧⌘S)
    pub naming: Option<Entity<next_ui::text_input::TextInput>>,
    /// the layout whose menu is open (a right-click on its button)
    pub layout_menu: Option<usize>,
    /// the panel whose strip's ⋯ menu is open
    pub panel_menu: Option<TileId>,
    /// the status line's panel keys: whether they're shown, the room its spacer had and what the keys took (points), as
    /// last painted
    pub hints_fit: std::rc::Rc<std::cell::Cell<(bool, f32, f32)>>,
    /// each panel's bar as last painted: its top, the height its words take and its width (points), so the bars of
    /// panels side by side (one top) all take the tallest one's height, and a narrow one moves its splits to its ⋯ menu
    /// (VEL-75)
    pub bars: Bars,
    /// the panel held by its strip while it's dragged (drawn faded where it was), and its name for where it'd land
    pub lifted: Option<(TileId, String, &'static str)>,
    /// with the bar shown on hover (`app.panes.bar`), the panel the pointer's near the top of (PanelFrame's `nearTop`)
    pub near_top: Option<TileId>,
    /// each panel's bounds as last laid out, kept before the window's rects are forgotten for the next draw
    pub laid: HashMap<TileId, gpui::Bounds<gpui::Pixels>>,
    /// the panels' whole place as last laid out (`A_PANELS`), kept the same way: what opens while the window draws (a
    /// form a Continue asked for) reads it after the rects are forgotten
    pub whole: Option<gpui::Bounds<gpui::Pixels>>,
    /// dd-files: the page panels that are artifacts, and what each follows (artifact.rs)
    pub artifacts: artifact::Artifacts,
    /// VEL-147: the focused file panel's keys for its Mac view (Space, Return, Esc), as the window last drew, for the
    /// status line
    pub view_hints: Vec<(&'static str, &'static str)>,
    next: u64,
}

impl Panels {
    /// one panel: the window's thread
    pub fn new() -> Panels {
        let mut tiles = Tiles::new();
        tiles.set_content(tiles.focused, Content::Host("panel:1".into()));
        let mut held = HashMap::new();
        held.insert("panel:1".to_string(), Panel::Thread(None));
        Panels {
            tiles,
            held,
            active: Some("panel:1".into()),
            pickers: HashMap::new(),
            typing_before_terminal: false,
            drop_at: None,
            dragging: None,
            ids: HashMap::new(),
            layouts: vec![kept::chat()],
            current: Some(0),
            sides: None,
            specs: HashMap::new(),
            hidden: HashMap::new(),
            inside: HashMap::new(),
            keyed: Default::default(),
            wants: HashMap::new(),
            store: Store::None,
            kept: vec![],
            core_sent: None,
            core_due: None,
            reopen: None,
            reopen_in: None,
            naming: None,
            layout_menu: None,
            panel_menu: None,
            hints_fit: std::rc::Rc::new(std::cell::Cell::new((false, 0., 270.))),
            bars: Default::default(),
            picker_scrolls: Default::default(),
            lifted: None,
            near_top: None,
            laid: HashMap::new(),
            whole: None,
            artifacts: Default::default(),
            view_hints: vec![],
            next: 2,
        }
    }

    pub fn count(&self) -> usize {
        self.tiles.count()
    }

    pub fn key_of(&self, tile: TileId) -> Option<String> {
        self.tiles.tile(tile).and_then(|t| t.content.key())
    }

    pub fn focused_key(&self) -> Option<String> {
        self.key_of(self.tiles.focused)
    }

    pub fn focused_panel(&self) -> Option<&Panel> {
        self.focused_key().and_then(|k| self.held.get(&k))
    }

    /// whether the focused panel is waiting for what goes in it
    pub fn picking(&self) -> bool {
        matches!(self.tiles.tile(self.tiles.focused).map(|t| &t.content), Some(Content::Empty))
    }

    /// the tile showing the active thread
    pub fn active_tile(&self) -> Option<TileId> {
        let key = self.active.as_deref()?;
        self.tiles.showing(key)
    }

    /// The focused panel shows a screen with its own keys (a project's board, the workflows, the traces).
    pub fn focused_view(&self, cx: &gpui::App) -> Option<gpui::FocusHandle> {
        match self.focused_panel()? {
            Panel::Project(v) => Some(v.focus_handle(cx)),
            Panel::Workflows(v) => Some(v.focus_handle(cx)),
            Panel::Today(v) | Panel::Todos(v) => Some(v.focus_handle(cx)),
            Panel::Traces(v) => Some(v.focus_handle(cx)),
            Panel::Trace(v, _) => Some(v.focus_handle(cx)),
            Panel::Extensions(v) => Some(v.focus_handle(cx)),
            Panel::Pane(v, _) => Some(v.focus_handle(cx)),
            Panel::Settings(v) => Some(v.focus_handle(cx)),
            Panel::Terminal(v, _) => Some(v.focus_handle(cx)),
            Panel::Pinned(v) => Some(v.focus_handle(cx)),
            Panel::Machines(v) => Some(v.focus_handle(cx)),
            Panel::Telemetry(v) => Some(v.focus_handle(cx)),
            Panel::Page(v) => Some(v.focus_handle(cx)),
            Panel::Card(c) => Some(c.focus_handle(cx)),
            // a side thread's keys are its own (sides::side_key), the window's go on; the Inbox's and Needs you's
            // come with their rows' keys (list.rs)
            Panel::Thread(_) | Panel::Kept(_) | Panel::Side(_) | Panel::Inbox | Panel::NeedsYou => None,
        }
    }

    fn fresh_key(&mut self) -> String {
        self.next += 1;
        format!("panel:{}", self.next)
    }

    /// The rows the picker shows for what's typed: (its number, kind, title, why not).
    pub fn rows(query: &str) -> Vec<(usize, Kind, &'static str, Option<&'static str>)> {
        let q = query.trim().to_lowercase();
        let mut found: Vec<_> = ROWS.iter().enumerate().filter_map(|(i, (k, t, why))| match_score(t, &q).map(|s| (s, i + 1, *k, *t, *why))).collect();
        // best first, the list's own order among equals (KeyPicker.filtered)
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        found.into_iter().map(|(_, n, k, t, why)| (n, k, t, why)).collect()
    }
}

impl Default for Panels {
    fn default() -> Self {
        Panels::new()
    }
}

/// How well a row's title matches what's typed (KeyPicker.score): its start 3, a word's start 2, anywhere in it 1;
/// none when not at all. Nothing typed matches every row alike.
fn match_score(title: &str, q: &str) -> Option<u8> {
    if q.is_empty() {
        return Some(0);
    }
    let t = title.to_lowercase();
    if t.starts_with(q) {
        Some(3)
    } else if t.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)) {
        Some(2)
    } else {
        t.contains(q).then_some(1)
    }
}

/// The side with room: right of a wide panel, below a tall one (keys.toml's New Panel).
pub fn roomy_axis(w: f32, h: f32) -> Axis {
    if w >= h { Axis::H } else { Axis::V }
}

impl Root {
    // ---- the panels' actions

    /// keys.toml's panels.* (and the focus moves that go on past the panels to the list and the sidebar). Whether it
    /// did something.
    pub(super) fn run_panels(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // the terminal beside the panels has the keys: Focus Left gives them to the panel they came from, its reply box
        // if that had them (the terminal is right of every panel, so Focus Right has nowhere to go)
        if id == "panels.focus_left" && super::Terminals::focused(window, cx) {
            let typed = self.panels.typing_before_terminal;
            self.enter_panel(typed, window, cx);
            return true;
        }
        let typing = self.reply.focus_handle(cx).is_focused(window);
        let in_panels = self.area == Area::Thread;
        let done = match id {
            "panels.new" => {
                let axis = self.room_for_new();
                self.split_panel(axis);
                true
            }
            "panels.split_right" => {
                self.split_panel(Axis::H);
                true
            }
            "panels.split_down" => {
                self.split_panel(Axis::V);
                true
            }
            "panels.close" => return self.close_panel(None, window, cx),
            "panels.reopen" => self.panels.tiles.reopen().is_some(),
            "panels.zoom" => {
                self.panels.tiles.toggle_zoom();
                true
            }
            "panels.even" => {
                self.panels.tiles.even();
                true
            }
            "panels.focus_next" | "panels.focus_previous" => {
                self.panels.tiles.step(if id == "panels.focus_next" { 1 } else { -1 });
                true
            }
            "panels.focus_left" => {
                if !in_panels {
                    // the list, then the sidebar
                    return match self.area {
                        Area::List => {
                            self.sidebar_shown = true;
                            self.area = Area::Sidebar;
                            window.focus(&self.focus);
                            true
                        }
                        _ => false,
                    };
                }
                if !self.panels.tiles.move_focus(Dir::Left) {
                    if self.list_shown() {
                        self.area = Area::List;
                    } else {
                        // a channel has no list: the sidebar
                        self.sidebar_shown = true;
                        self.area = Area::Sidebar;
                    }
                    window.focus(&self.focus);
                    return true;
                }
                true
            }
            "panels.focus_right" => {
                if !in_panels {
                    return match self.area {
                        Area::Sidebar => {
                            self.area = self.beside_sidebar();
                            true
                        }
                        _ => {
                            self.enter_panel(false, window, cx);
                            true
                        }
                    };
                }
                self.panels.tiles.move_focus(Dir::Right)
            }
            "panels.focus_up" => self.panels.tiles.move_focus(Dir::Up),
            "panels.focus_down" => self.panels.tiles.move_focus(Dir::Down),
            "panels.resize_left" => self.resize(Dir::Left),
            "panels.resize_right" => self.resize(Dir::Right),
            "panels.resize_up" => self.resize(Dir::Up),
            "panels.resize_down" => self.resize(Dir::Down),
            "panels.swap_left" => self.swap(Dir::Left),
            "panels.swap_right" => self.swap(Dir::Right),
            "panels.swap_up" => self.swap(Dir::Up),
            "panels.swap_down" => self.swap(Dir::Down),
            "panels.save_layout" => return self.start_naming(window, cx),
            l if l.starts_with("panels.layout_") => match l["panels.layout_".len()..].parse::<usize>() {
                Ok(n @ 1..=9) => self.use_layout(n - 1, window, cx),
                _ => false,
            },
            _ => return false,
        };
        if done {
            self.enter_panel(typing, window, cx);
        }
        done
    }

    /// The focused panel trades places with its neighbour; its picker (what's typed) goes with it, as the keys do.
    fn swap(&mut self, d: Dir) -> bool {
        let from = self.panels.tiles.focused;
        if !self.panels.tiles.swap(d) {
            return false;
        }
        let to = self.panels.tiles.focused;
        let (a, b) = (self.panels.pickers.remove(&from), self.panels.pickers.remove(&to));
        if let Some(a) = a {
            self.panels.pickers.insert(to, a);
        }
        if let Some(b) = b {
            self.panels.pickers.insert(from, b);
        }
        true
    }

    fn resize(&mut self, d: Dir) -> bool {
        self.panels.tiles.resize(d);
        true
    }

    /// The panels' whole place as drawn: the window's rect, else the one kept for this draw (`Panels::whole`).
    pub(super) fn panels_whole(&self) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.rects.borrow().get(&A_PANELS).copied().or(self.panels.whole)
    }

    /// New Panel's side: the focused panel's longer one, as drawn.
    fn room_for_new(&self) -> Axis {
        let whole = self.panels_whole();
        let unit = self.panels.tiles.rects().into_iter().find(|(i, _)| *i == self.panels.tiles.focused).map(|(_, r)| r);
        match (whole, unit) {
            (Some(b), Some(r)) => roomy_axis(f32::from(b.size.width) * r.w, f32::from(b.size.height) * r.h),
            _ => Axis::H,
        }
    }

    /// An empty panel beside the focused one, focused: it asks what goes here.
    pub fn split_panel(&mut self, axis: Axis) -> TileId {
        let id = self.panels.tiles.split(axis);
        self.panels.pickers.insert(id, Picker::default());
        self.area = Area::Thread;
        id
    }

    /// Closes a panel (the focused one by default). The last one isn't the panels' to close (⌘W closes the window).
    pub fn close_panel(&mut self, tile: Option<TileId>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.panels.count() == 1 {
            return false;
        }
        let tile = tile.unwrap_or(self.panels.tiles.focused);
        // EXT-197: Sign in yourself's pane closed any way: that's Cancel, the form comes back (`cancel_sign_in` takes
        // `signing` first, then closes it here)
        if self.signing.as_ref().is_some_and(|g| g.tile == Some(tile)) {
            self.cancel_sign_in(window, cx);
            return true;
        }
        let key = self.panels.key_of(tile);
        // an Inbox or Needs you panel's own state (its list, its rows) goes with it: Reopen starts it afresh
        if let Some(k) = key.as_deref().filter(|k| matches!(self.panels.held.get(*k), Some(Panel::Inbox | Panel::NeedsYou))) {
            self.drop_list_panel(k);
        }
        let typing = self.reply.focus_handle(cx).is_focused(window);
        // the active thread panel goes: another thread panel takes the window's views, if there is one
        if key.is_some() && key == self.panels.active {
            let other = self
                .panels
                .tiles
                .leaves()
                .iter()
                .filter(|t| t.id != tile)
                .filter_map(|t| t.content.key())
                .find(|k| matches!(self.panels.held.get(k), Some(Panel::Thread(_))));
            match other {
                Some(k) => self.activate(&k, cx),
                None => {
                    // parked: no panel shows the window's thread until one is made a thread panel again
                    self.panels.active = None;
                }
            }
        }
        self.panels.pickers.remove(&tile);
        self.panels.tiles.close(Some(tile));
        self.enter_panel(typing, window, cx);
        true
    }

    /// The keys go to the focused panel: a thread panel's reply box when they came from a reply box, else its posts; a
    /// screen's own keys to it; a picker's to the window's monitor (`picker_key`).
    pub fn enter_panel(&mut self, from_reply: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.area = Area::Thread;
        let Some(key) = self.panels.focused_key() else {
            window.focus(&self.focus);
            return;
        };
        // Pinned, Machines and Extensions: the keys on their selected row, else the first (PinnedListView's `asked`)
        match self.panels.held.get(&key) {
            Some(Panel::Pinned(v)) => return v.update(cx, |v, cx| v.take_keys(window, cx)),
            Some(Panel::Machines(v)) => return v.update(cx, |v, cx| v.take_keys(window, cx)),
            Some(Panel::Extensions(v)) => return v.update(cx, |v, cx| v.take_keys(window, cx)),
            // EXT-182: an extension's Settings page, on its row (else its first)
            Some(Panel::Settings(v)) => return v.update(cx, |v, cx| v.take_keys(window, cx)),
            // VEL-208: Today's keys on its todos (its first, else its add field)
            Some(Panel::Today(v) | Panel::Todos(v)) => return v.update(cx, |v, cx| v.take_keys(window, cx)),
            _ => {}
        }
        if let Some(handle) = self.panels.focused_view(cx) {
            window.focus(&handle);
            return;
        }
        if matches!(self.panels.held.get(&key), Some(Panel::Thread(_))) {
            if matches!(self.panels.held.get(&key), Some(Panel::Thread(None))) && self.panels.active.is_none() {
                // the window's parked views were this panel's: it has them again
                self.panels.active = Some(key.clone());
            }
            self.activate(&key, cx);
            if from_reply {
                self.reply.update(cx, |r, cx| r.focus(cx));
                return;
            }
        }
        window.focus(&self.focus);
    }

    /// A post pressed from the accessibility tree in `view`'s posts (VoiceOver's press): that thread panel takes the
    /// keys, as a click on it does (`leaf`'s mouse down), and the post pressed is the keys' pick.
    pub(super) fn press_in_posts(&mut self, view: gpui::EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let is = |v: &Option<Entity<next_posts::ThreadView>>| v.as_ref().is_some_and(|v| v.entity_id() == view);
        let key = if is(&self.posts_view) {
            self.panels.active.clone()
        } else {
            self.panels.held.iter().find(|(_, p)| matches!(p, Panel::Thread(Some(s)) if is(&s.posts_view))).map(|(k, _)| k.clone())
        };
        let tile = key.and_then(|k| self.panels.tiles.leaves().iter().find(|t| t.content.key().as_deref() == Some(k.as_str())).map(|t| t.id));
        if let Some(tile) = tile {
            self.panels.tiles.focus(tile);
        }
        self.enter_panel(false, window, cx);
        if let Some(v) = self.posts_view.clone().filter(|v| v.entity_id() == view) {
            self.post_ix = v.read(cx).selected();
        }
        cx.notify();
    }

    /// Makes a thread panel the active one: the window's posts and reply box go into the panel that had them, and this
    /// panel's become the window's; the list's selection follows its thread.
    pub(super) fn activate(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.panels.active.as_deref() == Some(key) {
            return;
        }
        let Some(Panel::Thread(Some(slot))) = self.panels.held.remove(key) else {
            return;
        };
        // the posts it leaves let their ring (h/l) go
        self.ring_off(cx);
        let mine = Slot {
            thread: self.current_thread(),
            posts_view: self.posts_view.take(),
            posts_thread: self.posts_thread.take(),
            reply: self.reply.clone(),
            reply_thread: self.reply_thread.take(),
            post_ix: self.post_ix,
        };
        if let Some(old) = self.panels.active.take() {
            self.panels.held.insert(old, Panel::Thread(Some(mine)));
        }
        self.panels.held.insert(key.to_string(), Panel::Thread(None));
        self.panels.active = Some(key.to_string());
        self.posts_view = slot.posts_view;
        self.posts_thread = slot.posts_thread;
        self.reply = slot.reply;
        self.reply_thread = slot.reply_thread;
        match slot.thread {
            Some(t) => {
                match self.items.iter().position(|i| i.thread.as_deref() == Some(t.as_str())) {
                    Some(ix) => self.open_item(ix),
                    None => self.open_thread_by_id(&t),
                }
                self.open_unasked(); // a panel focused isn't an open: no mark unless something's new (PanelsView.swift:151)
                self.post_ix = slot.post_ix.filter(|i| *i < self.posts.len());
            }
            None => {
                self.item_ix = None;
                self.posts.clear();
                self.post_ix = None;
                self.post_list.reset(0);
            }
        }
        cx.notify();
    }

    /// A new panel of a picker row's kind, with its own views: none for a kind Next can't show yet.
    pub(super) fn make_panel(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> Option<Panel> {
        let board = self.board.clone();
        let wid = self.window_id;
        let panel = match kind {
            Kind::Thread => {
                let reply = next_reply::view(board, cx);
                Root::watch_reply(&reply, wid, window, cx);
                let vim = self.settings.vim;
                reply.update(cx, |r, cx| r.set_vim(vim, cx));
                Panel::Thread(Some(Slot { thread: None, posts_view: None, posts_thread: None, reply, reply_thread: None, post_ix: None }))
            }
            Kind::Project => {
                // "Which project?" until one's picked (ProjectChooser); Esc with nothing typed goes back to What goes here?,
                // as Open a terminal's does
                let v = next_projects::chooser(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                // dd-tasks: what a task's comments ask (task_panels.rs)
                Root::watch_comments(&v, cx);
                cx.subscribe_in(&v, window, |r: &mut Root, v, e: &next_projects::ProjectsEvent, window, cx| match e {
                    next_projects::ProjectsEvent::Back => {
                        let tile = r
                            .panels
                            .tiles
                            .leaves()
                            .iter()
                            .find(|t| matches!(t.content.key().and_then(|k| r.panels.held.get(&k)), Some(Panel::Project(o)) if o == v))
                            .map(|t| t.id);
                        if let Some(tile) = tile {
                            if let Some(key) = r.panels.key_of(tile) {
                                r.panels.held.remove(&key);
                            }
                            r.panels.tiles.set_content(tile, Content::Empty);
                            r.panels.pickers.insert(tile, Picker::default());
                            r.enter_panel(false, window, cx);
                        }
                        cx.notify();
                    }
                })
                .detach();
                Panel::Project(v)
            }
            Kind::Workflows => {
                let v = next_workflows::view(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                Root::watch_workflows(&v, cx);
                Panel::Workflows(v)
            }
            // VEL-208: the window's Today, which keeps its page and keys wherever it's shown
            Kind::Today => Panel::Today(self.today.clone()),
            Kind::Todos => {
                let v = next_today::todos_view(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                cx.subscribe_in(&v, window, |r: &mut Root, _, e: &next_today::TodayEvent, window, cx| r.today_event(e, window, cx)).detach();
                Panel::Todos(v)
            }
            // VEL-212: the one Traces pane opens on Live
            Kind::Traces => self.navigator_panel(true, window, cx),
            Kind::Extensions => {
                // read again as it's shown (a release out since)
                board.borrow_mut().reload_extensions();
                let v = next_extensions::view(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                Root::watch_extensions(&v, window, cx);
                Panel::Extensions(v)
            }
            Kind::Terminal => return self.terminal_panel(None, window, cx),
            Kind::Pinned => {
                let v = next_pinned::view(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                Root::watch_pinned(&v, window, cx);
                Panel::Pinned(v)
            }
            Kind::Machines => {
                let v = next_machines::view(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                Root::watch_machines(&v, window, cx);
                Panel::Machines(v)
            }
            // VEL-103: the telemetry board, as the sidebar's Telemetry draws it
            Kind::Usage => {
                let v = next_trace::telemetry_view(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                Panel::Telemetry(v)
            }
            Kind::Inbox => Panel::Inbox,
            Kind::NeedsYou => Panel::NeedsYou,
            // VEL-103: rota's Claude accounts, on the first machine that runs rota (Swift's PaneRequest.accounts)
            Kind::Rota => self.pane_panel(rota_spec(None), None, window, cx),
            // a pane an extension declares, as Swift's spec: core opens it where a node runs the extension; EXT-182: or its
            // page in Settings, which Next draws itself
            Kind::Pane(i) => {
                let pane = self.menu_pane(i)?;
                if pane.settings { self.settings_panel(&pane.extension, cx) } else { self.pane_panel(pane.spec(), None, window, cx) }
            }
            // EXT-213: on the machine picked from its list
            Kind::PaneOn(i, j) => {
                let spec = self.pane_on_spec(i, j)?;
                self.pane_panel(spec, None, window, cx)
            }
            _ => return None,
        };
        Some(panel)
    }

    /// Fills the focused empty panel with a picker row's kind. False, with the status saying why, for one Next can't
    /// show yet.
    pub fn pick(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let tile = self.panels.tiles.focused;
        if !self.panels.picking() {
            return false;
        }
        if let Some((_, title, Some(why))) = ROWS.iter().find(|(k, _, _)| *k == kind) {
            self.status = format!("{title}: {why}");
            return false;
        }
        // EXT-213: a menu pane on two or more machines asks which first, the one picked last for it on; a machine picked
        // is kept for next time, and a panel switching machine shows that one in its place
        match kind {
            Kind::Pane(i) => {
                let last = self.menu_pane(i).and_then(|p| self.panels.store.pane_machine(&p.extension));
                if let Some((_, _, at)) = self.pane_machines(i, last.as_deref()) {
                    self.panels.pickers.insert(tile, Picker { at, machines: Some(i), ..Default::default() });
                    self.status.clear();
                    cx.notify();
                    return true;
                }
            }
            Kind::PaneOn(i, j) => {
                let Some((pane, list, _)) = self.pane_machines(i, None) else { return false };
                let Some(m) = list.get(j as usize) else { return false };
                if let Some(why) = m.why {
                    self.status = format!("{}: {why}", m.machine);
                    return false;
                }
                self.panels.store.set_pane_machine(&pane.extension, &m.machine);
                let back = self.panels.pickers.get(&tile).and_then(|p| p.back.clone()).and_then(|k| match self.panels.held.get(&k) {
                    Some(Panel::Pane(_, thread)) => Some((k, *thread)),
                    _ => None,
                });
                if let Some((key, thread)) = back {
                    let panel = self.pane_panel(pane.spec_on(&m.machine), thread, window, cx);
                    self.panels.held.insert(key.clone(), panel);
                    self.panels.tiles.set_content(tile, Content::Host(key));
                    self.panels.pickers.remove(&tile);
                    self.status.clear();
                    self.enter_panel(false, window, cx);
                    return true;
                }
            }
            _ => {}
        }
        // VEL-203: a declared pane a panel shows already: that panel takes the focus, and this empty one goes (VEL-208:
        // Today's too: there's one)
        let open = match kind {
            Kind::Pane(i) => self.menu_pane(i).and_then(|p| if p.settings { self.settings_tile(&p.extension, cx) } else { self.pane_tile(&p.spec(), cx) }),
            Kind::PaneOn(i, j) => self.pane_on_spec(i, j).and_then(|s| self.pane_tile(&s, cx)),
            Kind::Today => self.today_tile(),
            _ => None,
        };
        if let Some(open) = open {
            self.close_panel(Some(tile), window, cx);
            self.panels.tiles.zoomed = None;
            self.panels.tiles.focus(open);
            self.status.clear();
            self.enter_panel(false, window, cx);
            return true;
        }
        let Some(panel) = self.make_panel(kind, window, cx) else { return false };
        let key = self.panels.fresh_key();
        self.panels.held.insert(key.clone(), panel);
        self.panels.tiles.set_content(tile, Content::Host(key.clone()));
        self.panels.pickers.remove(&tile);
        if kind == Kind::Thread && self.panels.active.is_none() {
            // the window's views were parked: this panel has them now, empty
            if let Some(Panel::Thread(Some(slot))) = self.panels.held.remove(&key) {
                self.panels.held.insert(key.clone(), Panel::Thread(None));
                self.panels.active = Some(key.clone());
                self.reply = slot.reply;
                self.reply_thread = None;
                self.posts_thread = None;
                self.item_ix = None;
                self.posts.clear();
            }
        }
        self.status.clear();
        self.enter_panel(false, window, cx);
        true
    }

    /// EXT-213: the `i`th menu pane's spec on the `j`th machine of its list.
    fn pane_on_spec(&self, i: u16, j: u8) -> Option<Map<String, Value>> {
        let (pane, list, _) = self.pane_machines(i, None)?;
        list.get(j as usize).map(|m| pane.spec_on(&m.machine))
    }

    /// The `i`th pane the running extensions declare to be picked by hand (`Kind::Pane`).
    fn menu_pane(&self, i: u16) -> Option<next_board::extensions::MenuPane> {
        self.menu_panes().into_iter().nth(i as usize)
    }

    /// The panes the running extensions declare to be picked by hand, but the trace extension's: VEL-212, Traces' views.
    fn menu_panes(&self) -> Vec<next_board::extensions::MenuPane> {
        next_board::extensions::menu_panes(&self.board.borrow().extensions()).into_iter().filter(|p| p.extension != "trace" || p.settings).collect()
    }

    /// Next's own trace navigator in a panel: Traces' Live (`live`: only the traces running now) or All.
    fn navigator_panel(&mut self, live: bool, window: &mut Window, cx: &mut Context<Self>) -> Panel {
        let v = next_trace::view(self.board.clone(), cx);
        v.update(cx, |v, cx| v.set_live_only(live, cx));
        next_ui::a11y::add_screen_for(cx, self.window_id, &v);
        Root::watch_navigator(&v, window, cx);
        Panel::Traces(v)
    }

    /// VEL-212: which of Traces' views (`TRACE_VIEWS`) this panel shows: the navigator live only or not, or a channel's
    /// trace. None: it's another panel.
    fn trace_view(&self, key: &str, cx: &gpui::App) -> Option<usize> {
        match self.panels.held.get(key)? {
            Panel::Traces(v) if v.read(cx).live_only() => Some(0),
            Panel::Trace(..) => Some(1),
            Panel::Traces(_) => Some(2),
            _ => None,
        }
    }

    /// VEL-212: Traces' view `to` in place of the one its panel shows (Channel: on the channel shown), with the keys
    /// where the panel had them.
    fn show_trace_view(&mut self, key: &str, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let panel = match to {
            0 => self.navigator_panel(true, window, cx),
            // no channel shown: All, which lists every channel's
            1 => match self.shown_thread().as_deref().and_then(kept::thread_number) {
                Some(n) => self.trace_panel(format!("ch_{n}"), window, cx),
                None => self.navigator_panel(false, window, cx),
            },
            _ => self.navigator_panel(false, window, cx),
        };
        self.panels.held.insert(key.to_string(), panel);
        if self.panels.focused_key().as_deref() == Some(key) {
            self.enter_panel(false, window, cx);
        }
        cx.notify();
    }

    /// VEL-212, keys.toml's `view.next_trace_view`: the focused Traces panel on its next view (All back to Live). False: the
    /// focused panel isn't one.
    pub(super) fn next_trace_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.panels.focused_key() else { return false };
        let Some(at) = self.trace_view(&key, cx) else { return false };
        self.show_trace_view(&key, (at + 1) % TRACE_VIEWS.len(), window, cx);
        true
    }

    /// VEL-212: Traces' switch over its view (as the Inbox panel's For you / Pinned): a click shows that view.
    fn trace_switch(&self, key: &str, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let mut track = div().flex().items_center().p(pt(1.)).rounded(pt(Radius::CHIP)).bg(p.quaternary);
        for (i, words) in TRACE_VIEWS.into_iter().enumerate() {
            let panel = key.to_string();
            track = track.child(
                div()
                    .id(SharedString::from(format!("{key}-trace-{i}")))
                    .px(pt(10.))
                    .py(pt(2.))
                    .rounded(pt(Radius::CHIP - 1.))
                    .typed(TypeStyle::Body, &p)
                    .text_color(if i == at { p.top } else { p.text })
                    .when(i == at, |d| d.bg(p.chrome))
                    .cursor_pointer()
                    .child(words)
                    .on_click(cx.listener(move |r, _, window, cx| {
                        if r.trace_view(&panel, cx).is_some_and(|now| now != i) {
                            r.show_trace_view(&panel, i, window, cx);
                        }
                    })),
            );
        }
        div().flex_none().flex().justify_center().px(pt(12.)).py(pt(6.)).child(track).into_any_element()
    }

    /// What goes here?'s rows for what's typed: its kinds (`Panels::rows`), then each pane the running extensions declare
    /// to be picked by hand (VEL-203: not the panes open now), numbered on after them, its extension beside it; the best
    /// match first, the list's order among equals.
    pub fn picker_rows(&self, query: &str) -> Vec<Row> {
        let q = query.trim().to_lowercase();
        let mut found: Vec<(u8, Row)> = ROWS
            .iter()
            .enumerate()
            .filter_map(|(i, (k, t, why))| match_score(t, &q).map(|s| (s, Row { n: i + 1, kind: *k, title: (*t).into(), why: *why, detail: None })))
            .collect();
        // numbered on after the kinds, as the extensions list them
        for (j, pane) in self.menu_panes().into_iter().enumerate() {
            let (title, ext) = (pane.title, pane.extension);
            let Some(score) = match_score(&title, &q).max(match_score(&ext, &q)) else { continue };
            let detail = (!title.to_lowercase().starts_with(&ext.to_lowercase())).then(|| ext.into());
            found.push((score, Row { n: ROWS.len() + 1 + j, kind: Kind::Pane(j as u16), title: title.into(), why: None, detail }));
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.n.cmp(&b.1.n)));
        found.into_iter().map(|(_, r)| r).collect()
    }

    /// An empty panel's rows: What goes here?'s for what's typed, or (EXT-213) its menu pane's machines.
    pub fn tile_rows(&self, tile: TileId) -> Vec<Row> {
        let picker = self.panels.pickers.get(&tile).cloned().unwrap_or_default();
        let Some(i) = picker.machines else { return self.picker_rows(&picker.query) };
        let q = picker.query.trim().to_lowercase();
        let Some((_, list, _)) = self.pane_machines(i, None) else { return vec![] };
        let rows = list.into_iter().enumerate().map(|(j, m)| Row { n: j + 1, kind: Kind::PaneOn(i, j as u8), title: m.machine.into(), why: m.why, detail: None });
        rows.filter(|r| match_score(r.title.as_ref(), &q).is_some()).collect()
    }

    /// EXT-213: the `i`th menu pane, its machines as its list has them, and the row to start on (`last`'s, while it can
    /// open there). None: it's on one machine or none, so it has no list.
    fn pane_machines(&self, i: u16, last: Option<&str>) -> Option<(next_board::extensions::MenuPane, Vec<next_board::extensions::PaneMachine>, usize)> {
        use next_board::extensions as ext;
        let pane = self.menu_pane(i).filter(|p| !p.settings)?;
        let (e, online) = {
            let b = self.board.borrow();
            (b.extensions().into_iter().find(|e| e.id == pane.extension)?, ext::online(&b.nodes()))
        };
        let (list, at) = ext::pane_machines(&e, &online, last)?;
        Some((pane, list, at))
    }

    /// EXT-213: the machine a pane panel shows, said in its bar, when its pane is a menu pane on two or more machines (so
    /// a click there switches it): the one its spec names, else the one its pane is on; and what's up with it.
    pub fn pane_switch(&self, tile: TileId, cx: &gpui::App) -> Option<String> {
        let Some(Panel::Pane(v, _)) = self.panels.key_of(tile).and_then(|k| self.panels.held.get(&k)) else { return None };
        let v = v.read(cx);
        let spec = v.spec()?;
        let word = |k: &str| spec.get(k).and_then(Value::as_str).filter(|w| !w.is_empty());
        let i = self.menu_panes().iter().position(|p| !p.settings && Some(p.extension.as_str()) == word("extension") && Some(p.pane.as_str()) == word("open"))?;
        self.pane_machines(i as u16, None)?;
        let shown = v.shown_pane().and_then(|p| p.machine.as_option()).map(|m| m.name.clone()).filter(|m| !m.is_empty());
        let machine = word("machine").map(str::to_string).or(shown)?;
        Some(match v.note() {
            Some(note) => format!("{machine} \u{b7} {note}"),
            None => machine,
        })
    }

    /// EXT-213: an open pane panel shows its machine list again, to switch it in place (its bar's machine, clicked).
    /// False: it isn't a menu pane on two or more machines.
    pub fn switch_pane_machine(&mut self, tile: TileId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.panels.key_of(tile) else { return false };
        let Some(Panel::Pane(v, _)) = self.panels.held.get(&key) else { return false };
        let Some(spec) = v.read(cx).spec() else { return false };
        let word = |k: &str| spec.get(k).and_then(Value::as_str).map(str::to_string);
        let (ext, open, now) = (word("extension"), word("open"), word("machine"));
        let Some(i) = self.menu_panes().iter().position(|p| !p.settings && Some(&p.extension) == ext.as_ref() && Some(&p.pane) == open.as_ref()) else { return false };
        let Some((_, _, at)) = self.pane_machines(i as u16, now.as_deref()) else { return false };
        self.panels.tiles.set_content(tile, Content::Empty);
        self.panels.pickers.insert(tile, Picker { at, machines: Some(i as u16), back: Some(key), ..Default::default() });
        self.panels.tiles.focus(tile);
        self.enter_panel(false, window, cx);
        cx.notify();
        true
    }

    /// EXT-213: Esc on a machine list: the panel it was switching, as it was; else What goes here?.
    fn machines_back(&mut self, tile: TileId, back: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        match back.filter(|k| self.panels.held.contains_key(k)) {
            Some(key) => {
                self.panels.tiles.set_content(tile, Content::Host(key));
                self.panels.pickers.remove(&tile);
            }
            None => {
                self.panels.pickers.insert(tile, Picker::default());
            }
        }
        self.enter_panel(false, window, cx);
    }

    /// A key while an empty panel's picker has the keys: its number picks a row while nothing's typed, ↑ ↓ (⌃P ⌃N) move,
    /// ↩ picks, typing finds, ⌫ takes a letter back, Esc clears what's typed and then closes the panel. None: not the
    /// picker's (a ⌘ key, a sequence of the window's).
    pub(super) fn picker_key(&mut self, stroke: &Stroke, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let tile = self.panels.tiles.focused;
        let picker = self.panels.pickers.entry(tile).or_default().clone();
        let rows = self.tile_rows(tile);
        let plain = ks.modifiers.number_of_modifiers() == 0 || (ks.modifiers.shift && ks.modifiers.number_of_modifiers() == 1);
        let ctrl_only = ks.modifiers.control && ks.modifiers.number_of_modifiers() == 1;
        let set = |r: &mut Root, p: Picker| {
            r.panels.pickers.insert(tile, p);
        };
        let n = rows.len().max(1);
        match ks.key.as_str() {
            "down" if plain => set(self, Picker { at: (picker.at + 1) % n, ..picker }),
            "n" if ctrl_only => set(self, Picker { at: (picker.at + 1) % n, ..picker }),
            "up" if plain => set(self, Picker { at: (picker.at + n - 1) % n, ..picker }),
            "p" if ctrl_only => set(self, Picker { at: (picker.at + n - 1) % n, ..picker }),
            "enter" if plain => {
                if let Some(row) = rows.get(picker.at) {
                    self.pick(row.kind, window, cx);
                }
            }
            "escape" if plain => {
                if !picker.query.is_empty() {
                    set(self, Picker { query: String::new(), at: 0, ..picker });
                } else if picker.machines.is_some() {
                    // EXT-213: a machine list goes back to the panel it was switching, else to What goes here?
                    self.machines_back(tile, picker.back, window, cx);
                } else {
                    self.close_panel(Some(tile), window, cx);
                }
            }
            "backspace" if plain => {
                let mut q = picker.query.clone();
                q.pop();
                set(self, Picker { query: q, at: 0, ..picker });
            }
            _ if plain => {
                let typed = ks.key_char.clone().unwrap_or_else(|| match ks.key.chars().count() {
                    1 if ks.modifiers.shift => ks.key.to_uppercase(),
                    1 => ks.key.clone(),
                    _ => String::new(),
                });
                // a number picks its row while nothing's typed; after that it's part of what's typed, as the badges are
                // gone by then (KeyPicker.pickNumber)
                if let Some(d) = typed.parse::<usize>().ok().filter(|d| picker.query.is_empty() && (1..=9).contains(d)) {
                    if let Some(row) = rows.get(d - 1) {
                        self.pick(row.kind, window, cx);
                    }
                } else if !typed.is_empty() && !typed.chars().any(char::is_control) {
                    set(self, Picker { query: format!("{}{typed}", picker.query), at: 0, ..picker.clone() });
                } else {
                    return None;
                }
            }
            _ => {
                let _ = stroke;
                return None;
            }
        }
        self.reveal_picker_row(tile);
        cx.notify();
        Some(true)
    }

    /// Scrolls a picker so the row the keys are on is in sight, as KeyPicker's list does (VEL-89: James moves by keys
    /// alone, and a row per pane makes the picker longer than a split panel). It reads where that row was drawn last
    /// (its own rect, for the first P_ROWS rows; past them, the last of those and the spacing before it), so call it as
    /// the keys move, before the next frame.
    fn reveal_picker_row(&self, tile: TileId) {
        let at = self.panels.pickers.get(&tile).map_or(0, |p| p.at);
        let Some(scroll) = self.panels.picker_scrolls.borrow().get(&tile).cloned() else { return };
        let rects = self.rects.borrow();
        let row = |i: usize| rects.get(&panel_node(tile, P_ROW0 + i as u64)).copied();
        // only the first P_ROWS rows are tracked, each by its own id: past them, a row is put by the spacing before
        let known = at.min(P_ROWS as usize - 1);
        let Some(base) = row(known) else { return };
        let (top, height) = if known == at {
            (base.top(), base.size.height)
        } else {
            let Some(before) = row(known - 1) else { return };
            (base.top() + (base.top() - before.top()) * (at - known) as f32, base.size.height)
        };
        let view = scroll.bounds();
        if view.size.height <= gpui::px(0.) {
            return;
        }
        let bottom = top + height;
        let margin = gpui::px(8.);
        let dy = if bottom > view.bottom() - margin {
            view.bottom() - margin - bottom
        } else if top < view.top() + margin {
            view.top() + margin - top
        } else {
            return;
        };
        let o = scroll.offset();
        // never above the first row (the title and the field are above the rows, not in their scroll)
        scroll.set_offset(gpui::point(o.x, (o.y + dy).min(gpui::px(0.))));
    }

    /// A thread picked in the list goes into the empty panel with the focus, as What goes here? says: that panel becomes
    /// a thread panel first, and opens it. The keys stay in the list.
    pub(super) fn open_item_here(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.fill_picking(window, cx);
        self.open_item(ix);
    }

    /// The empty panel with the focus, beside another, becomes a thread panel for what's opened next; the keys stay where
    /// they are.
    pub(super) fn fill_picking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panels.count() > 1 && self.panels.picking() {
            let area = self.area;
            self.pick(Kind::Thread, window, cx);
            self.area = area;
            window.focus(&self.focus);
        }
    }

    /// VEL-144: a thread opened (`open_item`, `open_place`, a link to the window's own thread) while no panel shows the
    /// window's thread, as after its last thread panel is closed beside a terminal or a layout with none comes back, gets
    /// a thread panel: the focused one when it's empty, else a new one beside it, on New Panel's side. The window's posts
    /// and reply box are its; the keys stay where they are. False: a panel shows it already, or no thread is open.
    pub(super) fn show_parked(&mut self) -> bool {
        if self.panels.active_tile().is_some() || self.current_thread().is_none() {
            return false;
        }
        // an active thread panel that no tile shows any more: its place goes to the new one
        if let Some(old) = self.panels.active.take()
            && matches!(self.panels.held.get(&old), Some(Panel::Thread(None)))
        {
            self.panels.held.remove(&old);
        }
        let tile = if self.panels.picking() {
            self.panels.tiles.focused
        } else {
            let axis = self.room_for_new();
            self.panels.tiles.split(axis)
        };
        let key = self.panels.fresh_key();
        self.panels.held.insert(key.clone(), Panel::Thread(None));
        self.panels.tiles.set_content(tile, Content::Host(key.clone()));
        self.panels.pickers.remove(&tile);
        self.panels.active = Some(key);
        true
    }

    // ---- drawing

    /// Where the panels' keys act while the window's handle holds them (the tree's focused node): the open thread's
    /// posts, in its panel's scope, or with several panels another focused panel's own node (an empty one's, a screen's).
    pub(super) fn panels_focus(&self) -> NodeId {
        let focused = self.panels.tiles.focused;
        let active = self.panels.active_tile();
        if self.panels.count() > 1 && active != Some(focused) {
            return NodeId(panel_node(focused, P_PANEL));
        }
        next_ui::a11y::scoped(active.map_or(0, |t| self.scope_of(t)), NodeId(next_posts::post::A_ROOT))
    }

    /// The panel with the one mark: the focused one, while the panels have the keys. None while the ⌘K bar has them, as
    /// the columns' `keys_edge`, so the keys show in one place only (the bar's focus ring); Esc in the bar gives the mark
    /// back with the keys.
    pub fn marked_panel(&self) -> Option<TileId> {
        (!self.bar_has_keys && self.area == Area::Thread && !self.shows_view()).then_some(self.panels.tiles.focused)
    }

    /// The column right of the list: the thread as always with one panel, else the tree. `thread` is the active thread
    /// panel's column (title, posts, reply box).
    pub(super) fn panels_element(&mut self, thread: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        if self.panels.dragging.is_some() && !cx.has_active_drag() {
            self.panels.dragging = None;
        }
        if self.panels.lifted.is_some() && !cx.has_active_drag() {
            self.panels.lifted = None;
        }
        let alone = self.panels.count() == 1 && self.panels.active_tile().is_some();
        if alone {
            // a workflow's instructions over the one panel too, with its place for their nodes
            let tile = self.panels.tiles.focused;
            let card = self.instructions_element(tile, 0., cx);
            let thread = if self.posts_thread.is_none() { self.no_thread(cx) } else { thread };
            // no bar: the thread's own header names it (VEL-75)
            // its header's top corners the panel's: its right one is the divider's while a side thread is beside it
            let beside = self.panels.key_of(tile).is_some_and(|k| self.panels.inside.contains_key(&k)) && self.side_axis(tile) == Axis::H;
            if let Some(v) = self.posts_view.clone() {
                v.update(cx, |v, _| {
                    v.set_header_in_draw(true);
                    v.set_header_corners(true, !beside);
                });
            }
            // a side thread open inside it: the two halves
            let thread = match self.panels.key_of(tile).and_then(|k| self.panels.inside.get(&k)) {
                Some(side) => self.split_element(thread, side, tile, cx),
                None => thread,
            };
            // no bar of its own, but a panel's shape (VEL-202, James [80595]): its own sky, rounded, `app.panes.opacity`
            // of it, the keys' mark on that edge while it has them, all a little in from the column's edge (PanelEdge,
            // lone); before, the thread filled the column square, its header past the mark and its posts on no sky
            let marked = self.marked_panel() == Some(tile);
            // in from the window as the sidebar's card is, on its sides and its foot (James [80874]: equal spacing, its
            // foot level with the sidebar's); a little under the band at its top. The keys' mark is on its own edge.
            let side = pt(Shell::SIDEBAR_INSET);
            return div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .child(track(&self.rects, A_PANELS))
                .when(card.is_some(), |d| d.child(track(&self.rects, panel_node(tile, P_PANEL))))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .mt(pt(Parts::KEYS_EDGE_INSET))
                        .ml(side)
                        .mr(side)
                        .mb(side)
                        .rounded(pt(Radius::CARD))
                        .overflow_hidden()
                        .bg(sky_at(&p, self.look.opacity as f32))
                        .child(thread)
                        .children(marked.then(|| edge(&p, true))),
                )
                .children(card)
                .into_any_element();
        }
        let mut thread = Some(thread);
        let leaves: Vec<TileId> = self.panels.tiles.leaves().iter().map(|l| l.id).collect();
        self.panels.bars.borrow_mut().retain(|id, _| leaves.contains(id));
        let tree = match self.panels.tiles.zoomed.and_then(|z| self.panels.tiles.tile(z).cloned()) {
            Some(t) => self.leaf(&t, &mut thread, cx),
            None => {
                let root = self.panels.tiles.root.clone();
                self.node(&root, &mut vec![], &mut 0, &mut thread, cx)
            }
        };
        let line = self.layouts_line(cx);
        // the panels on the column's sky (the window's, behind them), the gap round and between them; the status line
        // under them
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            // the layouts' line's foot level with the sidebar card's (James [80882])
            .pb(pt(Shell::SIDEBAR_INSET))
            .child(div().relative().flex_1().min_h_0().flex().p(pt(Parts::PANEL_GAP)).child(track(&self.rects, A_PANELS)).child(tree))
            .child(line)
            .into_any_element()
    }

    /// The key that does `id` now, as its symbols (⇧⌘S), if one does.
    fn key_symbol(&self, id: &str) -> Option<String> {
        self.keys.keys(id).first().map(|t| t.symbol())
    }

    /// Under several panels (Swift's PanelStatusLine): the saved layouts, each with its number and name (⌃1–9; an amber
    /// dot on the one in use when the window has drifted from it), + to save this one, and what saves the changes. While
    /// Save Layout's name field is open, it's that instead: a name, then Save as ⌃N (or Update, over the one in use).
    fn layouts_line(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let edited = self.layout_edited(cx);
        let button = |id: &'static str, n: usize, node: u64, label: String, rects: &next_ui::Rects| {
            div()
                .id((id, n))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(pt(5.))
                .px(pt(Space::S))
                .h(pt(22.))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .whitespace_nowrap()
                .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                .child(track(rects, node))
                .child(label)
        };
        // PanelStatusLine: 30 pt, 12 pt in from the sides, in the caption's size
        let line = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(pt(Space::S))
            .h(pt(Parts::PANEL_STRIP))
            .px(pt(Space::M))
            .typed(TypeStyle::Caption, &p)
            .text_color(p.dim);
        if let Some(field) = self.panels.naming.clone() {
            let full = self.panels.layouts.len() >= kept::MOST_LAYOUTS;
            let n = self.panels.layouts.len() + 1;
            let save = if full {
                "Nine saved already".to_string()
            } else {
                self.key_symbol(&format!("panels.layout_{n}")).map_or("Save".into(), |k| format!("Save as {k}"))
            };
            let update = self.panels.current.and_then(|c| self.panels.layouts.get(c)).map(|l| (format!("Update {}", l.name), self.panels.current));
            return line
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(p.text).child("Save layout"))
                .child(div().relative().w(rems(14.)).child(track(&self.rects, A_LAYOUT_NAME)).child(field.clone()))
                .when_some(update, |d, (label, at)| {
                    d.child(button("layout-update", 0, A_LAYOUT_UPDATE, label, &self.rects).on_click(cx.listener(move |r, _, window, cx| {
                        let name = at.and_then(|c| r.panels.layouts.get(c)).map(|l| l.name.clone()).unwrap_or_default();
                        r.finish_naming(Some(name), at, window, cx);
                    })))
                })
                .child(div().flex_1())
                .child(button("layout-cancel", 0, A_LAYOUT_CANCEL, "Cancel".into(), &self.rects).on_click(cx.listener(|r, _, window, cx| r.finish_naming(None, None, window, cx))))
                .child(button("layout-save", 0, A_LAYOUT_SAVE, save, &self.rects).text_color(if full { p.dim } else { p.accent }).on_click(cx.listener(
                    move |r, _, window, cx| {
                        let name = r.panels.naming.as_ref().map(|f| f.read(cx).value().to_string()).unwrap_or_default();
                        r.finish_naming(Some(name), None, window, cx);
                    },
                )))
                .into_any_element();
        }
        let mut line = line;
        // the one in use pictures the window as it is now
        let live = self.kept_node(&self.panels.tiles.root, cx);
        for (i, l) in self.panels.layouts.iter().enumerate() {
            let on = self.panels.current == Some(i);
            // its picture, its number, its name, and the warm dot on the one in use once the window has drifted from it
            let chip = div()
                .id(("layout", i))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(pt(5.))
                .px(pt(Space::S))
                .h(pt(22.))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .whitespace_nowrap()
                .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)).font_weight(gpui::FontWeight::SEMIBOLD))
                .child(track(&self.rects, A_LAYOUT0 + i as u64))
                .child(layout_picture(if on { &live } else { &l.tree }, on, &p))
                .child(div().text_color(p.dim).child(format!("{}", i + 1)))
                .child(div().text_color(p.text).child(l.name.clone()))
                .when(on && edited, |d| d.child(div().size(pt(6.)).rounded_full().bg(p.warm)))
                .on_click(cx.listener(move |r, _, window, cx| {
                    r.use_layout(i, window, cx);
                    cx.notify();
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |r, _, _, cx| {
                        r.show_layout_menu(i, cx);
                    }),
                )
                .when(self.panels.layout_menu == Some(i), |d| d.child(self.layout_menu(i, cx)));
            line = line.child(chip);
        }
        // + saves this layout: a 22 pt icon button
        let add = div()
            .id("layout-add")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(pt(22.))
            .rounded(pt(Radius::CHIP))
            .cursor_pointer()
            .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
            .child(track(&self.rects, A_LAYOUT_ADD))
            .child(icon("plus").color(p.dim))
            .on_click(cx.listener(|r, _, window, cx| {
                r.start_naming(window, cx);
                cx.notify();
            }));
        // the hints (PanelStatusLine's): the focused panel's instructions' keys, the layout's changes and the key that keeps
        // them, then, where there's room, the panels' own keys
        let key = |keys: Option<String>, what: &'static str| {
            keys.map(|k| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(pt(Space::XS))
                    .child(
                        div()
                            .px(pt(4.))
                            .py(pt(1.))
                            .rounded(pt(4.))
                            .bg(alpha(p.text, Fill::HOVER_TARGET))
                            .text_color(p.text)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(k),
                    )
                    .child(what)
            })
        };
        let mut hints = div().flex().flex_none().items_center().gap(pt(Space::S)).whitespace_nowrap();
        // the hints bar says these while it shows (MB-1254)
        if !self.look.hints && self.shown_instructions(self.panels.tiles.focused, cx).is_some() {
            hints = hints
                .children(key(self.key_symbol("instructions.done"), "done"))
                .children(key(self.key_symbol("instructions.hide"), "hide instructions"));
        }
        // VEL-147: a file panel's keys for its Mac view (a video's Space and Return, and Esc once the player has them)
        for (k, what) in self.panels.view_hints.clone().into_iter().filter(|_| !self.look.hints) {
            hints = hints.children(key(Some(k.to_string()), what));
        }
        if edited && let Some(l) = self.panels.current.and_then(|c| self.panels.layouts.get(c)) {
            hints = hints.child(format!("{} has changes", l.name)).children(key(self.key_symbol("panels.save_layout"), "save them"));
        }
        // the panels' own keys only where they fit whole (ViewThatFits): measured as they're painted, the room left
        // beside the line's other parts (its spacer) and what the keys take; a change draws the line again, once this
        // frame is done (a window refreshed while it draws isn't drawn again)
        let fit = self.panels.hints_fit.clone();
        let (all, _, _) = fit.get();
        let measure = |which: u8| {
            let fit = fit.clone();
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    let points = f32::from(bounds.size.width) * 16. / f32::from(window.rem_size());
                    let (all, spare, keys) = fit.get();
                    let (spare, keys) = if which == 0 { (points, keys) } else { (spare, points) };
                    // shown with no room to spare: they go; gone, with room for them, their gap and a little more (so
                    // the two never take turns): they come back
                    let now = if all { spare > Space::S + 0.5 } else { spare >= keys + 2. * Space::S + Space::XS };
                    fit.set((now, spare, keys));
                    if now != all {
                        cx.defer(|cx| cx.refresh_windows());
                    }
                },
            )
            .absolute()
            .size_full()
        };
        let mut keys = div().relative().flex().flex_none().items_center().gap(pt(Space::S));
        if all {
            let arrows = self.key_symbol("panels.focus_left").and_then(|k| k.strip_suffix('←').map(str::to_string)).filter(|m| !m.is_empty());
            keys = keys
                .child(measure(1))
                .children(key(self.key_symbol("panels.new"), "new panel"))
                .children(key(arrows, "arrows move"))
                .children(key(self.key_symbol("panels.close"), "close"));
        }
        let spacer = div().relative().flex_1().min_w(pt(Space::S)).h_full().child(measure(0));
        line.child(add).child(spacer).child(hints).when(all, |d| d.child(keys)).into_any_element()
    }

    /// A layout's menu (Swift's contextMenu on its button): Save the Window Here, and Delete while there's another.
    pub(super) fn show_layout_menu(&mut self, i: usize, cx: &mut Context<Self>) -> bool {
        if i >= self.panels.layouts.len() {
            return false;
        }
        self.panels.layout_menu = Some(i);
        cx.notify();
        true
    }

    /// Save the Window Here: the layout is the window as it is now, under its own name and number.
    pub(super) fn save_window_here(&mut self, i: usize, cx: &mut Context<Self>) -> bool {
        self.panels.layout_menu = None;
        let Some(name) = self.panels.layouts.get(i).map(|l| l.name.clone()) else { return false };
        let done = self.save_layout(&name, Some(i), cx);
        self.keep_panels(cx);
        cx.notify();
        done
    }

    /// Delete: the layout goes (not the last one), and the ones after it move up a number.
    pub(super) fn delete_layout_here(&mut self, i: usize, cx: &mut Context<Self>) -> bool {
        self.panels.layout_menu = None;
        let done = self.delete_layout(i);
        self.keep_panels(cx);
        cx.notify();
        done
    }

    /// The menu over layout `i`'s button: drawn over everything (a terminal under it too), closed by a click elsewhere.
    fn layout_menu(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let item = |id: &'static str, node: u64, label: &'static str, rects: &next_ui::Rects| {
            div()
                .id(id)
                .relative()
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .whitespace_nowrap()
                .hover(|d| d.bg(p.surface))
                .child(track(rects, node))
                .child(label)
        };
        let menu = div()
            .id("layout-menu")
            .absolute()
            .bottom(rems(1.6))
            .left_0()
            .flex()
            .flex_col()
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(p.edge)
            .bg(p.top)
            .shadow_md()
            .text_sm()
            .text_color(p.text)
            .occlude()
            .children(crate::terminals::Terminals::cover())
            .child(item("layout-menu-save", A_LAYOUT_MENU_SAVE, "Save the Window Here", &self.rects).on_click(cx.listener(move |r, _, _, cx| {
                r.save_window_here(i, cx);
            })))
            .when(self.panels.layouts.len() > 1, |d| {
                d.child(item("layout-menu-delete", A_LAYOUT_MENU_DELETE, "Delete", &self.rects).text_color(p.alert).on_click(cx.listener(
                    move |r, _, _, cx| {
                        r.delete_layout_here(i, cx);
                    },
                )))
            })
            .on_mouse_down_out(cx.listener(|r, _, _, cx| {
                if r.panels.layout_menu.take().is_some() {
                    cx.notify();
                }
            }));
        gpui::deferred(menu).with_priority(1).into_any_element()
    }

    /// ⇧⌘S (or +): Save Layout's name field, with the keys. Only with several panels, as the line it's in.
    pub(super) fn start_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.panels.count() < 2 {
            return false;
        }
        let field = match self.panels.naming.clone() {
            Some(f) => f,
            None => {
                let f = cx.new(|cx| next_ui::text_input::TextInput::new(cx, "Name"));
                cx.subscribe_in(&f, window, |r: &mut Root, f, e: &next_ui::text_input::Submitted, window, cx| {
                    let _ = f;
                    r.finish_naming(Some(e.0.clone()), None, window, cx);
                })
                .detach();
                cx.subscribe_in(&f, window, |r: &mut Root, _, _: &next_ui::text_input::Escaped, window, cx| r.finish_naming(None, None, window, cx))
                    .detach();
                self.panels.naming = Some(f.clone());
                f
            }
        };
        window.focus(&field.focus_handle(cx));
        cx.notify();
        true
    }

    /// Save Layout's name given (`replacing`: over that layout) or the field closed (None): it's kept at once. A name
    /// with nothing in it, or a tenth layout, keeps the field open.
    pub(super) fn finish_naming(&mut self, name: Option<String>, replacing: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(n) = name
            && !self.save_layout(&n, replacing, cx)
        {
            return;
        }
        self.panels.naming = None;
        self.keep_panels(cx);
        self.enter_panel(false, window, cx);
        cx.notify();
    }

    /// A split's two sides and the divider between them (Swift's PanelDivider): drag it to share the room differently, the
    /// share in a pill while it moves; a double-click evens every panel out. `path` is the split's place from the root
    /// (false: a first side), `ix` counts the splits drawn, for the dividers' nodes.
    fn node(&mut self, n: &TreeNode, path: &mut Vec<bool>, ix: &mut u64, thread: &mut Option<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        match n {
            TreeNode::Leaf(t) => self.leaf(t, thread, cx),
            TreeNode::Split { axis, ratio, a, b } => {
                let (axis, ratio, me, here) = (*axis, *ratio, *ix, path.clone());
                *ix += 1;
                path.push(false);
                let a = self.node(a, path, ix, thread, cx);
                path.pop();
                path.push(true);
                let b = self.node(b, path, ix, thread, cx);
                path.pop();
                let p = palette(cx).clone();
                let dragged = self.panels.dragging.as_ref().filter(|(at, _)| *at == here).map(|(_, r)| *r);
                let first = div().flex_none().flex().child(a);
                let first = match axis {
                    Axis::H => first.w(relative(ratio)).h_full(),
                    Axis::V => first.h(relative(ratio)).w_full(),
                };
                let second = div().flex_1().flex().min_w_0().min_h_0().child(b);
                // the gap shows nothing until the pointer's on it or it's dragged: then a 2 pt line, the accent at half
                let group = gpui::SharedString::from(format!("panel-divider-{me}"));
                let lit = alpha(p.accent, 0.5);
                let line = div().absolute().when(dragged.is_some(), |d| d.bg(lit)).group_hover(group.clone(), |s| s.bg(lit));
                let line = match axis {
                    Axis::H => line.top_0().bottom_0().left(relative(0.5)).ml(gpui::px(-1.)).w(gpui::px(2.)),
                    Axis::V => line.left_0().right_0().top(relative(0.5)).mt(gpui::px(-1.)).h(gpui::px(2.)),
                };
                let divider =
                    div().id(("panel-divider", me as usize)).group(group).relative().flex_none().child(track(&self.rects, A_DIVIDER0 + me)).child(line);
                let divider = match axis {
                    Axis::H => divider.w(rems(DIVIDER_REMS)).h_full().cursor_col_resize(),
                    Axis::V => divider.h(rems(DIVIDER_REMS)).w_full().cursor_row_resize(),
                }
                .on_drag(PanelDivider(here.clone()), |_, _, _, cx| cx.new(|_| super::NoPreview))
                .on_click(cx.listener(|r, e: &gpui::ClickEvent, _, cx| {
                    if e.click_count() == 2 {
                        r.panels.tiles.even();
                        cx.notify();
                    }
                }));
                let whole = match axis {
                    Axis::H => div().size_full().flex().flex_row(),
                    Axis::V => div().size_full().flex().flex_col(),
                };
                whole
                    .relative()
                    .child(first)
                    .child(divider)
                    .child(second)
                    .on_drag_move(cx.listener(move |r, e: &gpui::DragMoveEvent<PanelDivider>, _, cx| {
                        if e.dragged_item().downcast_ref::<PanelDivider>().is_none_or(|d| d.0 != here) {
                            return;
                        }
                        let (b, at) = (e.bounds, e.event.position);
                        let share = match axis {
                            Axis::H => f32::from(at.x - b.origin.x) / f32::from(b.size.width).max(1.),
                            Axis::V => f32::from(at.y - b.origin.y) / f32::from(b.size.height).max(1.),
                        };
                        r.drag_divider(&here, share, cx);
                    }))
                    .when_some(dragged, |d, share| {
                        // the share while it moves (PanelDivider's pill): which way it goes, then the two sides
                        let a = (share * 100.).round() as i32;
                        let arrows = icon(if axis == Axis::H { "arrow.left.and.right" } else { "arrow.up.and.down" })
                            .size(TypeStyle::Caption.size())
                            .weight(gpui::FontWeight::SEMIBOLD);
                        let pill = div()
                            .absolute()
                            .flex()
                            .items_center()
                            .gap(pt(Space::XS))
                            .px(pt(Space::S))
                            .py(pt(Space::XS))
                            .rounded_full()
                            .bg(p.surface)
                            .shadow_sm()
                            .typed(TypeStyle::Caption, &p)
                            .font_family(next_theme::tokens::MONO)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .child(arrows)
                            .child(format!("{a} : {}", 100 - a));
                        d.child(match axis {
                            Axis::H => pill.left(relative(share)).ml(rems(-1.8)).top(relative(0.5)),
                            Axis::V => pill.top(relative(share)).mt(rems(-0.7)).left(relative(0.5)).ml(rems(-1.8)),
                        })
                    })
                    .into_any_element()
            }
        }
    }

    /// A divider dragged to `share` of its split (kept to the tiles' minimum): the panels follow at once, and the layout is
    /// kept once the drag is over (`keep_panels`).
    pub(super) fn drag_divider(&mut self, path: &[bool], share: f32, cx: &mut Context<Self>) {
        self.panels.tiles.set_ratio(path, share);
        let now = self.panels.tiles.ratio(path).unwrap_or(share);
        if self.panels.dragging.as_ref().is_none_or(|(p, r)| p != path || *r != now) {
            self.panels.dragging = Some((path.to_vec(), now));
            cx.notify();
        }
    }

    fn leaf(&mut self, t: &Tile, thread: &mut Option<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let id = t.id;
        let marked = self.marked_panel() == Some(id);
        let key = t.content.key();
        let (title, body): (String, AnyElement) = match key.as_ref().and_then(|k| self.panels.held.get(k)) {
            // a panel waiting for what goes in it: "New panel" on its strip (PanelTitles.title of nothing)
            None => ("New panel".into(), self.picker_element(id, cx)),
            Some(Panel::Thread(None)) => (
                self.shown_thread().and_then(|t| self.thread_title(&t)).unwrap_or_else(|| "Thread".into()),
                match thread.take() {
                    Some(t) if self.posts_thread.is_some() => t,
                    _ => self.no_thread(cx),
                },
            ),
            Some(Panel::Thread(Some(slot))) => {
                // never the keys': the thread panel with them is the window's (`activate`), so this one's pick shows no
                // mark and isn't Selected (ThreadView.swift:168), and stays for when they come back
                if let Some(v) = &slot.posts_view {
                    v.update(cx, |v, _| v.set_keys_here_in_draw(false));
                }
                let title = slot
                    .thread
                    .as_ref()
                    .and_then(|t| self.thread_title(t))
                    .unwrap_or_else(|| "Pick a channel".into());
                // the thread as its own view draws it, its header with its title (ThreadView): the strip names it too
                let col = div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    // none yet: what opens here (PanelsView.swift:595, ContentUnavailableView)
                    .when(slot.thread.is_none(), |d| {
                        d.child(unavailable(&p, crate::sidebar::CHANNEL_ICON, "Pick a channel", "A channel picked in the sidebar opens here."))
                    })
                    .child(div().relative().flex_1().w_full().min_h_0().children(slot.posts_view.clone()))
                    // no line over the reply box: under the posts, the at-work bar, then the composer (ThreadView.swift); an
                    // archived thread's bar in its place (thread_writes.rs)
                    .child(match self.archived_bar(slot.thread.as_deref(), false, cx) {
                        Some(bar) => bar,
                        None => div().relative().child(slot.reply.clone()).into_any_element(),
                    });
                (title, col.into_any_element())
            }
            Some(Panel::Project(v)) => (self.project_title(v, cx), v.clone().into_any_element()),
            Some(Panel::Workflows(v)) => ("Workflows".into(), v.clone().into_any_element()),
            Some(Panel::Today(v)) => ("Today".into(), v.clone().into_any_element()),
            Some(Panel::Todos(v)) => ("Todos".into(), v.clone().into_any_element()),
            Some(Panel::Traces(v)) => ("Traces".into(), v.clone().into_any_element()),
            Some(Panel::Trace(v, thread)) => (self.trace_title(thread), v.clone().into_any_element()),
            Some(Panel::Extensions(v)) => ("Extensions".into(), v.clone().into_any_element()),
            // EXT-197: Sign in yourself's pane, its bar over it (secret_form.rs)
            Some(Panel::Pane(v, _)) => {
                let (title, pane) = (v.read(cx).title(), v.clone().into_any_element());
                // what it shows sits inside the panel's edge, its top too with no bar over it (none above its body)
                let bar = self.sign_in_bar(id, cx);
                let top = bar.is_none() && self.look.bar != PaneBar::Always;
                v.update(cx, |v, _| v.set_frame(edge_width(marked), top));
                match bar {
                    Some(bar) => (title, div().flex().flex_col().size_full().child(bar).child(div().flex_1().min_h_0().child(pane)).into_any_element()),
                    None => (title, pane),
                }
            }
            Some(Panel::Settings(v)) => (v.read(cx).pane_title(), v.clone().into_any_element()),
            Some(Panel::Terminal(v, _)) => (terminals::panel_title(v, cx), v.clone().into_any_element()),
            Some(Panel::Pinned(v)) => ("Pinned".into(), v.clone().into_any_element()),
            Some(Panel::Machines(v)) => ("Machines".into(), v.clone().into_any_element()),
            Some(Panel::Telemetry(v)) => ("Telemetry".into(), v.clone().into_any_element()),
            Some(Panel::Page(v)) => {
                // its web view covers whatever GPUI draws where it is, the edge too: the page sits inside the edge
                v.update(cx, |v, _| v.set_edge(edge_width(marked)));
                (v.read(cx).title(), v.clone().into_any_element())
            }
            Some(Panel::Inbox) => ("Inbox".into(), self.inbox_panel(key.as_deref().unwrap_or_default(), cx)),
            Some(Panel::NeedsYou) => ("Needs you".into(), self.needs_you_panel(key.as_deref().unwrap_or_default(), cx)),
            Some(Panel::Side(s)) => ("Thread".into(), self.side_element(s, id, false, cx)),
            // VEL-234: a file's name over it where no bar says it (on hover, the bar covers it)
            Some(Panel::Card(c @ task_panels::Card::File(..))) if self.look.bar != PaneBar::Always => {
                let title = c.title(cx);
                let name = div().relative().child(track(&self.rects, panel_node(id, P_FILE_NAME))).child(task_panels::file_name(id, &title, &p));
                (title, div().size_full().flex().flex_col().child(name).child(div().flex_1().min_h_0().child(c.element())).into_any_element())
            }
            Some(Panel::Card(c)) => (c.title(cx), c.element()),
            Some(Panel::Kept(c)) => {
                let title = kept::title(c);
                // as the Mac app's empty panels say why (ContentUnavailableView): a title, and a dimmer line under it
                let body = div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(pt(Space::S))
                    .p(pt(Space::XL))
                    .text_center()
                    .child(
                        div()
                            .typed(TypeStyle::Headline, &p)
                            .text_color(p.text)
                            .child(format!("{title}: not in Pointman yet")),
                    )
                    .child(div().typed(TypeStyle::Callout, &p).text_color(p.dim).child("Kept as the Mac app left it."));
                (title, body.into_any_element())
            }
        };
        // VEL-212: Traces' switch over whichever of its views it shows
        let body = match key.as_deref().and_then(|k| Some((k, self.trace_view(k, cx)?))) {
            Some((k, at)) => {
                let switch = self.trace_switch(k, at, cx);
                div().size_full().flex().flex_col().child(switch).child(div().flex_1().min_h_0().child(body)).into_any_element()
            }
            None => body,
        };
        // a side thread open inside a thread panel: the two halves
        let body = match key.as_ref().and_then(|k| self.panels.inside.get(k)) {
            Some(side) => self.split_element(body, side, id, cx),
            None => body,
        };
        // your `app.panes.bar` (PanelFrame): on top; over the panel's top while the pointer's near it (a panel waiting for
        // what goes in it has it always, so the mouse can move it); or none, the keys split, move and close
        let mode = self.look.bar;
        let empty = key.as_ref().and_then(|k| self.panels.held.get(k)).is_none();
        let stripped = mode == PaneBar::Always || (empty && mode == PaneBar::Hover);
        let lifted = self.panels.lifted.as_ref().is_some_and(|(t, _, _)| *t == id);
        // kept while it's held, as the pointer leaves the panel mid-drag
        let hovering = mode == PaneBar::Hover && !empty && (self.panels.near_top == Some(id) || lifted);
        // VEL-75 (a: one bar): a thread panel's bar says what its thread's header did, and the thread draws none while
        // the bar is always there; under a hover bar, or none, it draws its own (ThreadView.swift's `bar`)
        // its header, when it draws one, is the panel's top: its top corners rounded as the panel's, but the right one
        // the divider's while a side thread is beside it (VEL-202, sheepgpt: set each time, as the split comes and goes)
        let beside = key.as_ref().is_some_and(|k| self.panels.inside.contains_key(k)) && self.side_axis(id) == Axis::H;
        // a terminal with no strip over it: its top corners are the panel's (VEL-206)
        if let Some(Panel::Terminal(v, _)) = key.as_ref().and_then(|k| self.panels.held.get(k)) {
            v.update(cx, |v, cx| v.set_top_round(!stripped, cx));
        }
        let about = self.panel_thread_view(key.as_deref()).map(|v| {
            v.update(cx, |v, _| {
                v.set_header_in_draw(!stripped);
                v.set_header_corners(true, !beside);
                About::of(v)
            })
        });
        let terminal_keys = match key.as_ref().and_then(|k| self.panels.held.get(k)) {
            Some(Panel::Terminal(v, _)) if mode == PaneBar::Hidden => terminals::panel_keys(v, cx).map(|k| (v.clone(), k)),
            _ => None,
        };
        // no bar: an invisible strip at its top still drags it (VEL-219)
        let grip = (mode == PaneBar::Hidden).then(|| self.grip(id, title.clone(), key.as_ref().and_then(|k| self.panels.held.get(k)), cx));
        let bar = (stripped || hovering).then(|| self.strip(t, title, about, cx));
        let (on_top, hover_bar) = if stripped { (bar, None) } else { (None, bar) };
        // over a thread's own header, the hover bar covers all of it, to its divider, so none of its lines shows cut
        // under the bar: from the panel's top to where its posts start, as last painted
        let cover = hover_bar.as_ref().and_then(|_| {
            let top = self.panels.laid.get(&id)?.top();
            let posts = self.panel_thread_view(key.as_deref())?.read(cx).ctx().rects.borrow().get(&next_posts::post::A_ROOT).copied()?;
            Some(f32::from(posts.top() - top)).filter(|h| *h > 0.)
        });
        // the hover bar over the panel's top, not above it: what's under keeps its size
        let band = (mode == PaneBar::Hover && !empty).then(|| self.top_band(id, hover_bar, cover, cx));
        let instructions = self.instructions_element(id, if mode == PaneBar::Hover { HOVER_INSTRUCTIONS } else { 0. }, cx);
        // a session's Take Over or Give Back, over the terminal's corner when there's no bar (TerminalPane.swift)
        let corner = terminal_keys.map(|(v, (action, label))| self.corner_keys(id, v, action, label, cx));
        div()
            .id(("panel", id as usize))
            .relative()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            // its own sky, rounded (PaneSky in the panel's shape), `app.panes.opacity` of it, and its edge over it: the
            // theme's, or the keys' mark
            .rounded(pt(Radius::CARD))
            .bg(sky_at(&p, self.look.opacity as f32))
            // held by its strip: it waits, faded, for where it's let go
            .when(lifted, |d| d.opacity(0.4))
            .child(track(&self.rects, panel_node(id, P_PANEL)))
            .children(on_top)
            .child(div().relative().flex_1().min_h_0().flex().child(body).children(instructions))
            .children(corner)
            .children(band)
            .children(grip)
            .child(edge(&p, marked))
            .children(self.drop_highlight(id, cx))
            // a panel dragged by its bar lands beside this one, on the side the pointer is nearest
            .on_drag_move(cx.listener(move |r, e: &gpui::DragMoveEvent<PanelDrag>, _, cx| {
                let (b, at) = (e.bounds, e.event.position);
                if !b.contains(&at) {
                    if r.panels.drop_at.is_some_and(|(t, _)| t == id) {
                        r.panels.drop_at = None;
                    }
                    return;
                }
                let x = f32::from(at.x - b.origin.x) / f32::from(b.size.width).max(1.);
                let y = f32::from(at.y - b.origin.y) / f32::from(b.size.height).max(1.);
                let zone = [(x, Zone::Left), (1. - x, Zone::Right), (y, Zone::Top), (1. - y, Zone::Bottom)]
                    .into_iter()
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, z)| z)
                    .unwrap_or(Zone::Right);
                if r.panels.drop_at != Some((id, zone)) {
                    r.panels.drop_at = Some((id, zone));
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(move |r, d: &PanelDrag, window, cx| {
                let at = r.panels.drop_at.take();
                r.panels.lifted = None;
                if let Some((target, zone)) = at.filter(|(t, _)| *t == id)
                    && r.panels.tiles.move_onto(d.0, target, zone)
                {
                    r.enter_panel(false, window, cx);
                }
                cx.notify();
            }))
            // VEL-151: a click takes the keys to this panel before what's clicked in it acts, so a text field clicked
            // keeps them: one click puts the caret there, as in Slack, Mail and the Swift app (on the way down, not up)
            .capture_any_mouse_down(cx.listener(move |r, e: &gpui::MouseDownEvent, window, cx| {
                if e.button == gpui::MouseButton::Left && (r.panels.tiles.focused != id || r.area != Area::Thread) {
                    r.panels.tiles.focus(id);
                    r.enter_panel(false, window, cx);
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// A thread panel's posts view while it shows a thread: its bar says what the view's header did (VEL-75)
    fn panel_thread_view(&self, key: Option<&str>) -> Option<Entity<next_posts::ThreadView>> {
        match key.and_then(|k| self.panels.held.get(k)) {
            Some(Panel::Thread(None)) if self.posts_thread.is_some() => self.posts_view.clone(),
            Some(Panel::Thread(Some(s))) if s.thread.is_some() => s.posts_view.clone(),
            _ => None,
        }
    }

    /// The height of a panel's bar (VEL-75): the tallest any bar needs among the panels whose tops are its top, as last
    /// painted, so posts side by side start on one line (zoomed, its own). None before its first paint: its own.
    fn bar_height(&self, id: TileId) -> Option<f32> {
        let bars = self.panels.bars.borrow();
        let top = bars.get(&id)?.top;
        let zoomed = self.panels.tiles.zoomed.is_some();
        let need = |words: f32| (words.max(Parts::HOVER_TARGET) + 2. * Space::S).max(Parts::PANEL_STRIP);
        let tallest = self
            .panels
            .tiles
            .leaves()
            .iter()
            .filter(|l| l.id == id || !zoomed)
            .filter_map(|l| bars.get(&l.id))
            .filter(|b| (b.top - top).abs() < 1. && !b.words.is_nan())
            .map(|b| need(b.words))
            .fold(f32::NAN, f32::max);
        (!tallest.is_nan()).then_some(tallest)
    }

    /// gpui's line wrapper for a bar's words in `style`, at its words' width as last painted; None before its first paint
    fn bar_lines(&self, id: TileId, style: TypeStyle, p: &next_theme::Palette, cx: &gpui::App) -> Option<Wrapper> {
        let b = *self.panels.bars.borrow().get(&id)?;
        if !(b.words_px >= 0. && b.rem > 0.) {
            return None;
        }
        let mut font = gpui::font(style.family(p));
        font.weight = style.weight();
        let size = gpui::px(style.size() * b.rem / 16.);
        // a pixel in hand: the wrapper adds up each letter, the line drawn is shaped as one (and no room is a pixel's)
        Some(Wrapper(cx.text_system().line_wrapper(font, size), gpui::px((b.words_px - 1.).max(1.))))
    }

    /// How a bar shows its title (VEL-75), at its words' width as last painted: whole before its first paint
    fn bar_title(&self, id: TileId, title: &str, p: &next_theme::Palette, cx: &gpui::App) -> Title {
        let most = self.bar_title_lines(id);
        self.bar_lines(id, TypeStyle::Title3, p, cx).map_or(Title::Whole, |mut w| Title::of(title, &mut w, most))
    }

    /// How many lines a bar's title may take: two, one in a narrow bar, cut with "…" (VEL-89: a narrow pane panel's
    /// "Release 18" took two lines over its controls)
    fn bar_title_lines(&self, id: TileId) -> usize {
        if self.bar_narrow(id) { 1 } else { 2 }
    }

    /// Whether a bar's where-line (or subtitle) shows: a few letters of its first piece fit (VEL-75)
    fn bar_where_shows(&self, id: TileId, first: &str, p: &next_theme::Palette, cx: &gpui::App) -> bool {
        self.bar_lines(id, TypeStyle::Footnote, p, cx).is_none_or(|mut w| shows_some(first, &mut w))
    }

    /// What a panel's bar has room for besides its words (VEL-75), as last painted
    fn bar_fits(&self, id: TileId, icon: bool, keys: bool, gear: bool) -> Fit {
        let b = self.panels.bars.borrow().get(&id).copied().unwrap_or_default();
        let keys = if keys && !b.keys.is_nan() { b.keys } else { 0. };
        // VEL-213: the gear takes a button's room beside them
        let keys = keys + if gear { Parts::HOVER_TARGET + if keys > 0. { Space::S } else { 0. } } else { 0. };
        bar_fit(b.width, icon, keys, b.width.is_nan() || b.width >= NARROW_BAR)
    }

    /// Whether a panel's bar, as last painted, is narrow: its Split Right and Split Down go in its ⋯ menu (VEL-75)
    fn bar_narrow(&self, id: TileId) -> bool {
        self.panels.bars.borrow().get(&id).is_some_and(|b| b.width < NARROW_BAR)
    }

    /// With the bar shown on hover (`app.panes.bar`): the band at a panel's top, the bar's height and a little more, where
    /// the pointer shows the bar over what's under it, which keeps its size (PanelFrame's `nearTop`); `bar` while it
    /// shows. Empty, it takes no clicks from what's under it; with the bar, what's under it is behind the bar. `cover`:
    /// the height (px) of a thread's own header under it, hidden whole in its colour, its divider kept, while the bar shows.
    fn top_band(&self, id: TileId, bar: Option<AnyElement>, cover: Option<f32>, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let shown = bar.is_some();
        div()
            .id(("panel-top", id as usize))
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .min_h(pt(TOP_BAND))
            .when(shown, |d| d.occlude())
            .child(track(&self.rects, panel_node(id, P_TOP)))
            .when_some(cover.filter(|_| shown), |d, h| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(gpui::px(h))
                        .rounded_t(pt(Radius::CARD))
                        .bg(p.top)
                        .border_b_1()
                        .border_color(p.edge)
                        .child(track(&self.rects, panel_node(id, P_COVER))),
                )
            })
            .children(bar)
            .on_hover(cx.listener(move |r, near: &bool, _, cx| {
                let now = if *near {
                    Some(id)
                } else if r.panels.near_top == Some(id) {
                    None
                } else {
                    r.panels.near_top
                };
                if now != r.panels.near_top {
                    r.panels.near_top = now;
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// A terminal panel's Take Over or Give Back over its bottom-right corner when there's no bar to have it
    /// (TerminalPane.swift's TerminalKeysButton, bordered, a medium space in).
    fn corner_keys(&self, id: TileId, v: Entity<TerminalPanel>, action: &'static str, label: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        div()
            .id(("panel-keys", id as usize))
            .absolute()
            .bottom(pt(Space::M))
            .right(pt(Space::M))
            .px(pt(Space::S))
            .h(pt(Parts::HOVER_TARGET))
            .flex()
            .items_center()
            .rounded(pt(Radius::CHIP))
            .border_1()
            .border_color(p.edge)
            .bg(p.surface)
            .cursor_pointer()
            .typed(TypeStyle::Callout, &p)
            .text_color(p.chrome)
            .hover(|d| d.bg(over(p.surface, p.text, Fill::HOVER_TARGET)))
            .child(track(&self.rects, panel_node(id, P_KEYS)))
            .child(label)
            .on_click(cx.listener(move |_, _, window, cx| {
                terminals::panel_run(&v, action, window, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// A panel's bar (VEL-75's panel headers, a: one bar, where PanelsView.swift had a strip over the thread's header):
    /// its number (on the accent while it has the focus), what it shows, two lines at most, and under that a thread's
    /// where-line, loading word and Archived (else a terminal's path); then an agent's session's Take Over, Split Right,
    /// Split Down, the ⋯ menu and Close. Bars side by side share the tallest one's height. It picks the panel up to move it.
    /// A panel's symbol in its bar and as it's dragged: a DM isn't a channel, it keeps the bubble.
    fn bar_symbol(&self, held: Option<&Panel>) -> &'static str {
        let shown = match held {
            Some(Panel::Thread(None)) => self.shown_thread(),
            Some(Panel::Thread(Some(s))) => s.thread.clone(),
            _ => None,
        };
        let dm = shown.and_then(|t| self.board.borrow().channel(&t)).is_some_and(|c| next_board::is_dm(&c));
        if dm { "bubble.left" } else { panel_symbol(held) }
    }

    /// What a drag by a panel's bar (or its grip, with no bar) starts: the panel lifted, and its name following the pointer.
    fn lift(
        &self,
        id: TileId,
        title: String,
        symbol: &'static str,
        cx: &mut Context<Self>,
    ) -> impl Fn(&PanelDrag, gpui::Point<gpui::Pixels>, &mut Window, &mut gpui::App) -> Entity<PanelDragView> + 'static {
        let me = cx.entity().downgrade();
        move |_, _, _, cx| {
            let lifted = title.clone();
            let _ = me.update(cx, |r, cx| {
                r.panels.lifted = Some((id, lifted, symbol));
                cx.notify();
            });
            cx.new(|_| PanelDragView(title.clone(), symbol))
        }
    }

    /// With no bar (`app.panes.bar` Hidden, VEL-219): an invisible strip along the panel's top, pressed and dragged to
    /// move the panel as its bar would; nothing drawn, the open hand over it, what's under it keeping its size.
    fn grip(&self, id: TileId, title: String, held: Option<&Panel>, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(("panel-grip", id as usize))
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(pt(GRIP))
            .occlude()
            .cursor_grab()
            .on_drag(PanelDrag(id), self.lift(id, title, self.bar_symbol(held), cx))
            .into_any_element()
    }

    fn strip(&self, t: &Tile, title: String, about: Option<About>, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let id = t.id;
        let focused = self.panels.tiles.focused == id;
        let number = self.panels.tiles.leaves().iter().position(|l| l.id == id).map_or(0, |i| i + 1);
        let held = t.content.key().and_then(|k| self.panels.held.get(&k));
        let symbol = self.bar_symbol(held);
        let switched = self.pane_switch(id, cx);
        // what it names besides itself (PanelTitles.subtitle), when there's no where-line: a thread's channel, a
        // terminal's path and keys
        let subtitle = match held {
            _ if about.is_some() => None,
            Some(Panel::Thread(None)) => self.shown_thread().and_then(|t| self.thread_channel(&t)),
            Some(Panel::Thread(Some(s))) => s.thread.as_ref().and_then(|t| self.thread_channel(t)),
            Some(Panel::Terminal(v, _)) => terminals::panel_subtitle(v, cx),
            // EXT-213: a menu pane on two or more machines names its machine, which switches it
            Some(Panel::Pane(..)) if switched.is_some() => switched.clone(),
            Some(Panel::Pane(v, _)) => v.read(cx).subtitle(),
            _ => None,
        };
        let switch = about.is_none() && switched.is_some();
        let keys = match held {
            Some(Panel::Terminal(v, _)) => terminals::panel_keys(v, cx).map(|k| (v.clone(), k)),
            _ => None,
        };
        let button = |name: &'static str, part: u64, symbol: &'static str| {
            div()
                .id((name, id as usize))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .min_w(pt(Parts::HOVER_TARGET))
                .h(pt(Parts::HOVER_TARGET))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                .child(track(&self.rects, panel_node(id, part)))
                .child(icon(symbol).color(p.dim))
        };
        let badge = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .min_w(pt(Parts::PANEL_BADGE))
            .h(pt(Parts::PANEL_BADGE))
            .rounded(pt(4.))
            .bg(if focused { p.accent } else { alpha(p.text, Fill::HOVER_TARGET) })
            .typed(TypeStyle::Caption2, &p)
            .text_color(if focused { p.ink } else { p.dim })
            .child(number.to_string());
        let menu_open = self.panels.panel_menu == Some(id);
        // the words go first, then the kind's icon, then the spaces close up, then the number; ⋯ and Close stay (VEL-75)
        let has_icon = about.is_none();
        let gear = self.gear(id, cx).is_some();
        let fit = self.bar_fits(id, has_icon, keys.is_some(), gear);
        let space = if fit.tight { Space::XXS } else { Space::S };
        let look = self.bar_title(id, &title, &p, cx);
        let first = match (&about, &subtitle) {
            (Some(a), _) => a.pieces.first().cloned(),
            (None, s) => s.clone(),
        };
        let where_shows = first.as_deref().is_none_or(|f| self.bar_where_shows(id, f, &p, cx));
        // a help tag with its whole name once the bar cuts or drops any of it, as AppKit gives a cut title
        let tip = (look != Title::Whole || !fit.number || !where_shows).then(|| SharedString::from(format!("Panel {number}: {title}")));
        let controls = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(pt(if fit.tight { 0. } else { Space::S }))
            .when_some(keys, |d, (v, (action, label))| {
                d.child(
                    div()
                        .id(("panel-keys", id as usize))
                        .relative()
                        .child(bar_measure(&self.panels.bars, id, Measure::Keys))
                        .flex_none()
                        .px(pt(Space::XS))
                        .h(pt(Parts::HOVER_TARGET))
                        .flex()
                        .items_center()
                        .rounded(pt(Radius::CHIP))
                        .cursor_pointer()
                        .text_color(p.chrome)
                        .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                        .child(track(&self.rects, panel_node(id, P_KEYS)))
                        .child(label)
                        .on_click(cx.listener(move |_, _, window, cx| {
                            terminals::panel_run(&v, action, window, cx);
                            cx.notify();
                        })),
                )
            })
            // a narrow bar has them in its ⋯ menu (VEL-75)
            .when(!self.bar_narrow(id), |d| {
                d.child(button("panel-split-right", P_SPLIT_RIGHT, "rectangle.split.2x1").on_click(cx.listener(move |r, _, window, cx| {
                    r.panels.tiles.focus(id);
                    r.run_panels("panels.split_right", window, cx);
                    cx.notify();
                })))
                .child(button("panel-split-down", P_SPLIT_DOWN, "rectangle.split.1x2").on_click(cx.listener(move |r, _, window, cx| {
                    r.panels.tiles.focus(id);
                    r.run_panels("panels.split_down", window, cx);
                    cx.notify();
                })))
            })
            // VEL-213: its settings, with ⌘I's key in its help tag; on the hover band too, as the bar is
            .when(gear, |d| {
                let tip = crate::menus::key(&self.keys, "project.settings").map_or("Settings".to_string(), |k| format!("Settings  {k}"));
                d.child(button("panel-gear", P_GEAR, "gearshape").tooltip(next_ui::tip(tip)).on_click(cx.listener(move |r, _, window, cx| {
                    r.open_gear(id, window, cx);
                    cx.notify();
                })))
            })
            .child(
                button("panel-menu", P_MENU, "ellipsis")
                    .on_click(cx.listener(move |r, _, _, cx| {
                        r.panels.panel_menu = if r.panels.panel_menu == Some(id) { None } else { Some(id) };
                        cx.notify();
                    }))
                    .when(menu_open, |d| d.child(self.panel_menu(id, cx))),
            )
            .child(button("panel-close", P_CLOSE, "xmark").on_click(cx.listener(move |r, _, window, cx| {
                r.close_panel(Some(id), window, cx);
                cx.notify();
            })));
        div()
            .id(("panel-bar", id as usize))
            .on_drag(PanelDrag(id), self.lift(id, title.clone(), symbol, cx))
            .when_some(tip, |d, tip| d.tooltip(next_ui::tip(tip)))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(pt(space))
            .px(pt(space))
            .py(pt(Space::S))
            .min_h(pt(Parts::PANEL_STRIP))
            .when_some(self.bar_height(id), |d, h| d.h(pt(h)))
            // the sky's own colour at its top, under the panel's top corners; its divider drawn over its foot, so the
            // height it's given is all of it
            .rounded_t(pt(Radius::CARD))
            .bg(p.top)
            .typed(TypeStyle::Callout, &p)
            .child(track(&self.rects, panel_node(id, P_BAR)))
            .child(bar_measure(&self.panels.bars, id, Measure::Bar))
            .when(fit.number, |d| d.child(badge))
            // a thread's bar is its title (as the sketch James picked); the others keep what kind of panel they are
            .when(has_icon && fit.icon, |d| d.child(icon(symbol).color(p.dim)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    // what doesn't fit never reaches the buttons
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(pt(2.))
                    .child(bar_measure(&self.panels.bars, id, Measure::Words))
                    // two lines at most, the last ending in "…" (VEL-65), so a narrow panel shows the whole name; a first
                    // word too long for its line is cut on that line rather than broken in two; too narrow for a few
                    // letters, none of it
                    .children(
                        match look {
                            Title::Gone => None,
                            Title::Cut(line) => Some(div().min_w_0().overflow_hidden().whitespace_nowrap().child(line)),
                            Title::Whole | Title::Clamped => Some(div().line_clamp(self.bar_title_lines(id)).text_ellipsis().child(title)),
                        }
                        .map(|d| d.typed(TypeStyle::Title3, &p).text_color(p.text)),
                    )
                    .children(match (&about, subtitle) {
                        _ if !where_shows => None,
                        (Some(a), _) => Some(where_row(a, &p)),
                        // one line, wrapped and clamped with its "…" (a cut nowrap line in a column shows only "…")
                        (None, Some(s)) if switch => Some(
                            div()
                                .id(("panel-machine", id as usize))
                                .flex()
                                .items_center()
                                .gap(pt(Space::XXS))
                                .min_w_0()
                                .typed(TypeStyle::Footnote, &p)
                                .text_color(p.dim)
                                .hover(|d| d.text_color(p.text))
                                .cursor_pointer()
                                .child(div().min_w_0().whitespace_nowrap().text_ellipsis().overflow_hidden().child(s))
                                .child(icon("chevron.down").size(TypeStyle::Caption2.size()).weight(gpui::FontWeight::SEMIBOLD).color(p.dim))
                                .on_click(cx.listener(move |r, _, window, cx| {
                                    r.switch_pane_machine(id, window, cx);
                                }))
                                .into_any_element(),
                        ),
                        (None, Some(s)) => Some(
                            div().typed(TypeStyle::Footnote, &p).text_color(p.dim).line_clamp(1).text_ellipsis().child(s).into_any_element(),
                        ),
                        (None, None) => None,
                    }),
            )
            .child(controls)
            .child(div().absolute().left_0().right_0().bottom_0().h(gpui::px(1.)).bg(p.edge))
            .into_any_element()
    }

    /// What a strip says beside a panel's title. Nothing is above a channel, so nothing: its own name is the title
    /// (the function goes with VEL-186).
    fn thread_channel(&self, _thread: &str) -> Option<String> {
        None
    }

    /// The strip's ⋯ menu (Swift's strip Menu): Zoom or Unzoom, and Even Out. Drawn over everything (a terminal under it
    /// too), closed by a click elsewhere.
    /// dd-panes-term (VEL-103): a terminal panel's ⋯ menu rows for an agent in its shell (at most two)
    fn hand_over_rows(&self, tile: TileId, cx: &gpui::App) -> Vec<(terminals::HandOver, String)> {
        match self.panels.key_of(tile).and_then(|k| self.panels.held.get(&k)) {
            Some(Panel::Terminal(v, _)) => terminals::panel_hand_over(v, cx).into_iter().take(2).collect(),
            _ => vec![],
        }
    }

    /// dd-panes-term (VEL-103): one of those rows, on that panel's shell
    fn hand_over(&mut self, tile: TileId, what: terminals::HandOver, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(Panel::Terminal(v, _)) = self.panels.key_of(tile).and_then(|k| self.panels.held.get(&k)) else { return false };
        let v = v.clone();
        match what {
            terminals::HandOver::TakeBack => self.take_back_terminal(Some(v), window, cx),
            terminals::HandOver::Let(mode) => self.let_agent(Some(mode), Some(v), window, cx),
        }
    }

    fn panel_menu(&self, id: TileId, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let item = |name: &'static str, part: u64, label: &'static str, run: &str| {
            crate::menus::row((name, id as usize), label, crate::menus::key(&self.keys, run), &p)
                .px(pt(Space::M))
                .child(track(&self.rects, panel_node(id, part)))
        };
        let zoomed = self.panels.tiles.zoomed == Some(id);
        // dd-panes-term (VEL-103): a terminal panel's shell let to an agent, or taken back (TerminalHandOverItems)
        let mut hand = vec![];
        for (i, (what, label)) in self.hand_over_rows(id, cx).into_iter().enumerate() {
            let key = (what == terminals::HandOver::TakeBack).then(|| crate::menus::key(&self.keys, "terminal.take_back")).flatten();
            hand.push(
                crate::menus::row(("panel-menu-hand", id as usize * 2 + i), label, key, &p)
                    .px(pt(Space::M))
                    .child(track(&self.rects, panel_node(id, P_MENU_HAND0 + i as u64)))
                    .on_click(cx.listener(move |r, _, window, cx| {
                        r.panels.panel_menu = None;
                        r.panels.tiles.focus(id);
                        r.hand_over(id, what, window, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let menu = div()
            .id(("panel-menu-list", id as usize))
            .absolute()
            .top(pt(Parts::HOVER_TARGET + 2.))
            .right_0()
            .flex()
            .flex_col()
            .p(pt(Space::XS))
            .rounded(pt(Radius::CHIP))
            .border_1()
            .border_color(p.edge)
            .bg(p.surface)
            .shadow_md()
            .text_size(pt(13.))
            .text_color(p.text)
            .occlude()
            .children(crate::terminals::Terminals::cover())
            // a narrow bar's Split Right and Split Down, in the same places as its buttons (VEL-75)
            .when(self.bar_narrow(id), |d| {
                d.child(item("panel-menu-split-right", P_SPLIT_RIGHT, "Split Right", "panels.split_right").on_click(cx.listener(move |r, _, window, cx| {
                    r.panels.panel_menu = None;
                    r.panels.tiles.focus(id);
                    r.run_panels("panels.split_right", window, cx);
                    cx.notify();
                })))
                .child(item("panel-menu-split-down", P_SPLIT_DOWN, "Split Down", "panels.split_down").on_click(cx.listener(move |r, _, window, cx| {
                    r.panels.panel_menu = None;
                    r.panels.tiles.focus(id);
                    r.run_panels("panels.split_down", window, cx);
                    cx.notify();
                })))
            })
            .child(item("panel-menu-zoom", P_MENU_ZOOM, if zoomed { "Unzoom" } else { "Zoom" }, "panels.zoom").on_click(cx.listener(move |r, _, window, cx| {
                r.panels.panel_menu = None;
                r.panels.tiles.focus(id);
                r.run_panels("panels.zoom", window, cx);
                cx.notify();
            })))
            .child(item("panel-menu-even", P_MENU_EVEN, "Even Out", "panels.even").on_click(cx.listener(move |r, _, window, cx| {
                r.panels.panel_menu = None;
                r.run_panels("panels.even", window, cx);
                cx.notify();
            })))
            .children(hand)
            .on_mouse_down_out(cx.listener(|r, _, _, cx| {
                if r.panels.panel_menu.take().is_some() {
                    cx.notify();
                }
            }));
        gpui::deferred(menu).with_priority(1).into_any_element()
    }

    /// Where a panel dragged by its strip would land on this one (PanelDropHighlight): the half it'd take, lit, with the
    /// moved panel's name in a capsule.
    fn drop_highlight(&self, id: TileId, cx: &gpui::App) -> Option<AnyElement> {
        let (at, zone) = self.panels.drop_at?;
        let (from, moved, symbol) = self.panels.lifted.as_ref()?;
        if at != id || *from == id || !cx.has_active_drag() {
            return None;
        }
        let p = palette(cx);
        let half = div()
            .absolute()
            .flex()
            .items_center()
            .justify_center()
            .rounded(pt(Radius::CARD))
            .bg(alpha(p.accent, Fill::CHIP))
            .border_2()
            .border_dashed()
            .border_color(p.accent)
            .children(crate::terminals::Terminals::cover());
        let half = match zone {
            Zone::Left => half.top_0().bottom_0().left_0().w(relative(0.5)),
            Zone::Right => half.top_0().bottom_0().right_0().w(relative(0.5)),
            Zone::Top => half.left_0().right_0().top_0().h(relative(0.5)),
            Zone::Bottom => half.left_0().right_0().bottom_0().h(relative(0.5)),
        };
        let capsule = div()
            .flex()
            .items_center()
            .gap(pt(Space::XS))
            .px(pt(Space::M))
            .py(pt(Space::S))
            .rounded_full()
            .bg(p.surface)
            .typed(TypeStyle::Callout, p)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(p.text)
            .whitespace_nowrap()
            .child(icon(*symbol).color(p.text))
            .child(moved.clone());
        Some(half.child(capsule).into_any_element())
    }

    /// Esc while a panel is dragged: the drag ends where it began.
    pub(super) fn cancel_panel_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.panels.drop_at = None;
        self.panels.lifted = None;
        cx.stop_active_drag(window)
    }

    /// What an empty panel's picker asks: What goes here?, or (EXT-213) which machine its pane opens on.
    fn picker_headline(&self, picker: &Picker) -> SharedString {
        match picker.machines.and_then(|i| self.menu_pane(i)) {
            Some(pane) => format!("{} on which machine?", pane.title).into(),
            None => "What goes here?".into(),
        }
    }

    fn picker_element(&self, tile: TileId, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let picker = self.panels.pickers.get(&tile).cloned().unwrap_or_default();
        // KeyPicker's look: a 30 pt field on a faint chip, then 30 pt rows, each with its number's badge; the row Return
        // picks in the accent (22%, its edge at 60%), the others faint; one that can't go here at half, why at its end
        let mut list = div().flex().flex_col().gap(pt(Space::XS));
        for (pos, Row { n, kind, title, why, detail }) in self.tile_rows(tile).into_iter().enumerate() {
            let on = pos == picker.at;
            let badge = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(pt(18.))
                .rounded(pt(4.))
                .bg(alpha(p.text, Fill::HOVER_TARGET))
                .typed(TypeStyle::Caption, &p)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.dim)
                .child(format!("{n}"));
            list = list.child(
                div()
                    .id(("pick", tile as usize * 100 + pos))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .px(pt(Space::S))
                    .min_h(pt(Parts::PANEL_STRIP))
                    .rounded(pt(Radius::CHIP))
                    .border_1()
                    .border_color(alpha(p.accent, if on { PickFill::PICKED_EDGE } else { 0. }))
                    .bg(if on { alpha(p.accent, PickFill::PICKED) } else { alpha(p.text, PickFill::FIELD) })
                    .when(!on, |d| d.hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET))))
                    .cursor_pointer()
                    .when(why.is_some(), |d| d.opacity(0.5))
                    // its own id for each of the first P_ROWS (the ids after them are the strip's): a row past them shared
                    // the last one's, so that row's rect (and its node's bounds) was the picker's last row's
                    .when(pos < P_ROWS as usize, |d| d.child(track(&self.rects, panel_node(tile, P_ROW0 + pos as u64))))
                    // rows 1 to 9 show their number while nothing's typed, as KeyPicker's (`numbered && query.isEmpty`)
                    .children((n <= 9 && picker.query.is_empty()).then_some(badge))
                    .child(div().flex().flex_none().justify_center().w(pt(18.)).child(icon(row_symbol(kind)).color(p.text)))
                    // the title, Spacer(minLength: Space.s), then why (KeyPicker.swift's row): why gives way first, all of
                    // it, and the title keeps its width; only a title wider than the row on its own is cut, at the row's end
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .child(div().flex_none().whitespace_nowrap().child(title))
                            // a pane's extension, dim, as PanelChooser's menu rows' detail
                            .children(detail.map(|d| {
                                div()
                                    .flex_initial()
                                    .min_w_0()
                                    .ml(pt(Space::S))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .typed(TypeStyle::Caption, &p)
                                    .text_color(p.dim)
                                    .child(d)
                            }))
                            .child(div().flex_1().min_w(pt(Space::S)))
                            .children(why.map(|w| {
                                div()
                                    .flex_initial()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .typed(TypeStyle::Caption, &p)
                                    .text_color(p.dim)
                                    .child(w)
                            })),
                    )
                    .on_click(cx.listener(move |r, _, window, cx| {
                        r.panels.tiles.focus(tile);
                        r.pick(kind, window, cx);
                        cx.notify();
                    })),
            );
        }
        let field = div()
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::S))
            .h(pt(Parts::PANEL_STRIP))
            .rounded(pt(Radius::CHIP))
            .bg(alpha(p.text, PickFill::FIELD))
            .child(track(&self.rects, panel_node(tile, P_FIELD)))
            .child(icon("magnifyingglass").color(p.faint))
            .child(if picker.query.is_empty() {
                div().text_color(p.dim).child(if picker.machines.is_some() { "Find a machine" } else { "Find what goes here" })
            } else {
                div().text_color(p.text).child(picker.query.clone())
            });
        // in the middle while it fits; in a panel too short for it the title and the field stay where they are and only
        // the rows scroll, as KeyPicker's ScrollView holds its rows under its field (never past the strip)
        let scroll = self.panels.picker_scrolls.borrow_mut().entry(tile).or_default().clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .overflow_hidden()
            .p(pt(Space::XL))
            .child(
                div()
                    .my_auto()
                    .max_h_full()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(pt(Space::M))
                    .w_full()
                    .max_w(pt(320.))
                    .child(div().flex_none().typed(TypeStyle::Headline, &p).child(self.picker_headline(&picker)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_shrink()
                            .min_h_0()
                            .gap(pt(Space::XS))
                            .w_full()
                            .child(field.flex_none())
                            .child(
                                div()
                                    .id(("panel-picker", tile as usize))
                                    .flex_shrink()
                                    .min_h_0()
                                    .w_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&scroll)
                                    .child(list),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The screens the panels show, for the window's accessibility tree: one of each kind (two of a kind would have the
    /// same node ids), but every thread panel's posts and reply box, each in its panel's scope (`scope_thread_panels`).
    /// The active thread's own are the window's and counted there.
    pub(super) fn panel_screens(&self, cx: &gpui::App) -> Vec<gpui::EntityId> {
        if (self.panels.count() == 1 && self.panels.active_tile().is_some()) || self.shows_view() {
            return vec![];
        }
        let shown: Vec<TileId> = match self.panels.tiles.zoomed {
            Some(z) => vec![z],
            None => self.panels.tiles.leaves().iter().map(|t| t.id).collect(),
        };
        let mut kinds = vec![];
        let mut out = vec![];
        // dd-tasks: the task panels' comment boxes shown (task_panels.rs)
        let boxes: Vec<gpui::EntityId> = self.card_boxes(&shown, cx).into_iter().map(|(_, b)| b).collect();
        for t in shown {
            let Some(panel) = self.panels.key_of(t).and_then(|k| self.panels.held.get(&k)) else { continue };
            let (kind, id) = match panel {
                Panel::Project(v) => (1, v.entity_id()),
                Panel::Workflows(v) => (2, v.entity_id()),
                Panel::Today(v) => (9, v.entity_id()),
                Panel::Traces(v) => (3, v.entity_id()),
                Panel::Trace(v, _) => (4, v.entity_id()),
                Panel::Extensions(v) => (5, v.entity_id()),
                Panel::Pinned(v) => (6, v.entity_id()),
                Panel::Machines(v) => (7, v.entity_id()),
                Panel::Telemetry(v) => (8, v.entity_id()),
                // a page panel's bar (the page itself is WebKit's, outside this tree), in its panel's scope
                Panel::Page(v) => {
                    out.push(v.entity_id());
                    continue;
                }
                Panel::Card(c) => c.screen(),
                // a side thread's views are in the tree in its own scope (side_screens)
                Panel::Side(_) => continue,
                // beside Today, whose ids it has, in its panel's scope (`scope_thread_panels`)
                Panel::Todos(v) => {
                    out.push(v.entity_id());
                    continue;
                }
                // each pane panel, as each terminal panel, in its panel's scope (`scope_thread_panels`)
                Panel::Pane(v, _) => {
                    out.push(v.entity_id());
                    continue;
                }
                Panel::Settings(v) => {
                    out.push(v.entity_id());
                    continue;
                }
                // each terminal panel and its terminal, in its panel's scope (`scope_thread_panels`)
                Panel::Terminal(v, _) => {
                    out.push(v.entity_id());
                    out.extend(terminals::panel_pane(v, cx));
                    continue;
                }
                // drawn in the window's own scope (list.rs, in Root)
                Panel::Kept(_) | Panel::Inbox | Panel::NeedsYou => continue,
                Panel::Thread(Some(slot)) => {
                    out.extend(slot.posts_view.as_ref().map(|v| v.entity_id()));
                    out.push(slot.reply.entity_id());
                    continue;
                }
                Panel::Thread(None) => continue,
            };
            if !kinds.contains(&kind) {
                kinds.push(kind);
                out.push(id);
            }
        }
        // dd-tasks: every task panel's comment box, each in its own scope (task_panels.rs)
        out.extend(boxes);
        out
    }

    /// A thread panel's scope in the window's tree: with several panels, each thread panel's posts and reply box are at
    /// their own ids plus `k * a11y::SCOPE`, k from its tile, so two threads' posts are in the tree at once and a click
    /// on one reaches its own panel's view. With one panel: 0, the window's ids as always.
    pub fn scope_of(&self, tile: TileId) -> u64 {
        if self.panels.count() > 1 && !self.shows_view() { tile % 1000 + 1 } else { 0 }
    }

    /// Gives every thread panel's posts and reply box, and every terminal panel and its terminal, its panel's scope
    /// (`scope_of`), each render, as the window says which screens it shows.
    pub(super) fn scope_thread_panels(&self, cx: &gpui::App) {
        let active = self.panels.active_tile().map_or(0, |t| self.scope_of(t));
        for e in self.posts_view.iter().map(|v| v.entity_id()).chain([self.reply.entity_id()]) {
            next_ui::a11y::set_scope(cx, self.window_id, e, active);
        }
        for t in self.panels.tiles.leaves() {
            if let Some(Panel::Pane(v, _)) = self.panels.key_of(t.id).and_then(|k| self.panels.held.get(&k)) {
                next_ui::a11y::set_scope(cx, self.window_id, v.entity_id(), self.scope_of(t.id));
                continue;
            }
            if let Some(Panel::Todos(v)) = self.panels.key_of(t.id).and_then(|k| self.panels.held.get(&k)) {
                next_ui::a11y::set_scope(cx, self.window_id, v.entity_id(), self.scope_of(t.id));
                continue;
            }
            if let Some(Panel::Settings(v)) = self.panels.key_of(t.id).and_then(|k| self.panels.held.get(&k)) {
                next_ui::a11y::set_scope(cx, self.window_id, v.entity_id(), self.scope_of(t.id));
                continue;
            }
            if let Some(Panel::Terminal(v, _)) = self.panels.key_of(t.id).and_then(|k| self.panels.held.get(&k)) {
                let k = self.scope_of(t.id);
                next_ui::a11y::set_scope(cx, self.window_id, v.entity_id(), k);
                if let Some(p) = terminals::panel_pane(v, cx) {
                    next_ui::a11y::set_scope(cx, self.window_id, p, k);
                }
                continue;
            }
            let Some(Panel::Thread(Some(slot))) = self.panels.key_of(t.id).and_then(|k| self.panels.held.get(&k)) else { continue };
            for e in slot.posts_view.iter().map(|v| v.entity_id()).chain([slot.reply.entity_id()]) {
                next_ui::a11y::set_scope(cx, self.window_id, e, self.scope_of(t.id));
            }
        }
        // dd-tasks: task panels' comment boxes (task_panels.rs)
        let tiles: Vec<TileId> = self.panels.tiles.leaves().iter().map(|t| t.id).collect();
        for (k, b) in self.card_boxes(&tiles, cx) {
            next_ui::a11y::set_scope(cx, self.window_id, b, k);
        }
    }

    /// The panels' nodes: each panel a group named for what it shows, a picker's field and rows. Its focused node, while
    /// a picker has the keys.
    pub(super) fn panel_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, cx: &gpui::App) -> (Option<NodeId>, Option<NodeId>) {
        if self.panels.count() == 1 && self.panels.active_tile().is_some() && self.instructions_of(self.panels.tiles.focused, cx).is_none() {
            return (None, None);
        }
        let rects = self.rects.borrow();
        let mut kids = vec![];
        let mut focus = None;
        for t in self.panels.tiles.leaves() {
            let id = t.id;
            let Some(b) = rects.get(&panel_node(id, P_PANEL)) else { continue };
            let key = t.content.key();
            let title = match key.as_ref().and_then(|k| self.panels.held.get(k)) {
                None => self.picker_headline(&self.panels.pickers.get(&id).cloned().unwrap_or_default()).to_string(),
                Some(Panel::Thread(None)) => self.channel_label(self.shown_thread().as_deref()),
                Some(Panel::Thread(Some(s))) => self.channel_label(s.thread.as_deref()),
                Some(Panel::Project(v)) => self.project_title(v, cx),
                Some(Panel::Workflows(_)) => "Workflows".into(),
                Some(Panel::Today(_)) => "Today".into(),
                Some(Panel::Todos(_)) => "Todos".into(),
                Some(Panel::Traces(_)) => "Traces".into(),
                Some(Panel::Trace(_, thread)) => self.trace_title(thread),
                Some(Panel::Extensions(_)) => "Extensions".into(),
                Some(Panel::Pane(v, _)) => v.read(cx).title(),
                Some(Panel::Settings(v)) => v.read(cx).pane_title(),
                Some(Panel::Pinned(_)) => "Pinned".into(),
                Some(Panel::Machines(_)) => "Machines".into(),
                Some(Panel::Telemetry(_)) => "Telemetry".into(),
                Some(Panel::Inbox) => "Inbox".into(),
                Some(Panel::NeedsYou) => "Needs you".into(),
                Some(Panel::Side(_)) => "Thread".into(),
                Some(Panel::Page(v)) => v.read(cx).title(),
                Some(Panel::Terminal(v, _)) => match terminals::panel_shows(v, cx) {
                    Some(_) => format!("Terminal: {}", terminals::panel_title(v, cx)),
                    None => "Terminal".into(),
                },
                Some(Panel::Kept(c)) => kept::title(c),
                Some(Panel::Card(c)) => c.title(cx),
            };
            let mut n = Node::new(Role::Group);
            n.set_label(format!("Panel: {title}"));
            // what its bar says under its name (VEL-75): a thread's where-line, loading word and Archived
            if let Some(v) = self.panel_thread_view(key.as_deref()) {
                n.set_description(About::of(v.read(cx)).said());
            }
            n.set_bounds(next_ui::arect(*b));
            n.set_selected(self.marked_panel() == Some(id));
            let mut inner = vec![];
            // the strip's buttons, and its menu's items while it's open
            let keys = match key.as_ref().and_then(|k| self.panels.held.get(k)) {
                Some(Panel::Terminal(v, _)) => terminals::panel_keys(v, cx).map(|(_, label)| label.to_string()),
                _ => None,
            };
            let zoom = if self.panels.tiles.zoomed == Some(id) { "Unzoom" } else { "Zoom" };
            let split = if self.bar_narrow(id) { Role::MenuItem } else { Role::Button };
            let hand = self.hand_over_rows(id, cx);
            let hand_label = |i: usize| hand.get(i).map(|(_, l)| l.clone()).unwrap_or_default();
            let buttons = [
                (P_KEYS, Role::Button, keys.unwrap_or_default()),
                // dd-panes-term (VEL-103): drawn only while the menu's open, as its other items
                (P_MENU_HAND0, Role::MenuItem, hand_label(0)),
                (P_MENU_HAND1, Role::MenuItem, hand_label(1)),
                // a narrow bar's are in its ⋯ menu (VEL-75)
                (P_SPLIT_RIGHT, split, "Split right".to_string()),
                (P_SPLIT_DOWN, split, "Split down".to_string()),
                (P_MENU, Role::Button, format!("More: {title}")),
                (P_MENU_ZOOM, Role::MenuItem, zoom.to_string()),
                (P_MENU_EVEN, Role::MenuItem, "Even Out".to_string()),
                (P_CLOSE, Role::Button, format!("Close the panel: {title}")),
            ];
            for (part, role, label) in buttons {
                let Some(c) = rects.get(&panel_node(id, part)) else { continue };
                let mut x = Node::new(role);
                x.set_label(label);
                x.add_action(A11yAction::Click);
                x.set_bounds(next_ui::arect(*c));
                nodes.push((NodeId(panel_node(id, part)), x));
                inner.push(NodeId(panel_node(id, part)));
            }
            self.instructions_nodes(id, nodes, &mut inner, cx);
            if key.is_none() {
                let picker = self.panels.pickers.get(&id).cloned().unwrap_or_default();
                if let Some(f) = rects.get(&panel_node(id, P_FIELD)) {
                    let mut s = Node::new(Role::SearchInput);
                    s.set_label("Find what goes here");
                    s.set_value(picker.query.clone());
                    s.set_bounds(next_ui::arect(*f));
                    nodes.push((NodeId(panel_node(id, P_FIELD)), s));
                    inner.push(NodeId(panel_node(id, P_FIELD)));
                    if self.marked_panel() == Some(id) {
                        focus = Some(NodeId(panel_node(id, P_FIELD)));
                    }
                }
                for (pos, Row { n: num, title, why, detail, .. }) in self.tile_rows(id).into_iter().enumerate().take(P_ROWS as usize) {
                    let rid = panel_node(id, P_ROW0 + pos as u64);
                    let Some(r) = rects.get(&rid) else { continue };
                    let mut row = Node::new(Role::ListItem);
                    row.set_label(match (why, detail) {
                        (Some(w), _) => format!("{num} {title}: {w}"),
                        (None, Some(d)) => format!("{num} {title}, {d}"),
                        (None, None) => format!("{num} {title}"),
                    });
                    row.set_selected(pos == picker.at);
                    row.add_action(A11yAction::Click);
                    row.set_bounds(next_ui::arect(*r));
                    nodes.push((NodeId(rid), row));
                    inner.push(NodeId(rid));
                }
            }
            n.set_children(inner);
            nodes.push((NodeId(panel_node(id, P_PANEL)), n));
            kids.push(NodeId(panel_node(id, P_PANEL)));
        }
        // the dividers, each with its split's share
        for (ix, (axis, ratio)) in self.splits().into_iter().enumerate() {
            let did = A_DIVIDER0 + ix as u64;
            let Some(b) = rects.get(&did) else { continue };
            let mut d = Node::new(Role::Splitter);
            let a = (ratio * 100.).round() as i32;
            d.set_label(if axis == Axis::H { "Divider between panels side by side" } else { "Divider between panels one above another" });
            d.set_value(format!("{a} : {}", 100 - a));
            d.set_bounds(next_ui::arect(*b));
            nodes.push((NodeId(did), d));
            kids.push(NodeId(did));
        }
        // the saved layouts' line
        let edited_name = self.panels.current.and_then(|c| self.panels.layouts.get(c)).map(|l| l.name.clone());
        let parts: Vec<(u64, Role, String)> = (0..self.panels.layouts.len())
            .map(|i| (A_LAYOUT0 + i as u64, Role::Button, format!("Layout {}: {}", i + 1, self.panels.layouts[i].name)))
            .chain([
                (A_LAYOUT_ADD, Role::Button, "Save this layout".to_string()),
                (A_LAYOUT_NAME, Role::TextInput, "Layout name".to_string()),
                (A_LAYOUT_UPDATE, Role::Button, format!("Update {}", edited_name.unwrap_or_default())),
                (A_LAYOUT_CANCEL, Role::Button, "Cancel".to_string()),
                (A_LAYOUT_SAVE, Role::Button, "Save layout".to_string()),
                (A_LAYOUT_MENU_SAVE, Role::MenuItem, "Save the Window Here".to_string()),
                (A_LAYOUT_MENU_DELETE, Role::MenuItem, "Delete".to_string()),
            ])
            .collect();
        for (id, role, label) in parts {
            let Some(b) = rects.get(&id) else { continue };
            let mut n = Node::new(role);
            n.set_label(label);
            n.set_bounds(next_ui::arect(*b));
            if role == Role::Button || role == Role::MenuItem {
                n.add_action(A11yAction::Click);
            }
            if id >= A_LAYOUT0 && id < A_LAYOUT0 + 9 {
                n.set_selected(self.panels.current == Some((id - A_LAYOUT0) as usize));
                n.add_action(A11yAction::ShowContextMenu);
            }
            if id == A_LAYOUT_NAME {
                n.set_value(self.panels.naming.as_ref().map(|_| String::new()).unwrap_or_default());
            }
            nodes.push((NodeId(id), n));
            kids.push(NodeId(id));
        }
        let mut all = Node::new(Role::Group);
        all.set_label(format!("Panels: {}", self.panels.count()));
        if let Some(b) = rects.get(&A_PANELS) {
            all.set_bounds(next_ui::arect(*b));
        }
        all.set_children(kids);
        nodes.push((NodeId(A_PANELS), all));
        (Some(NodeId(A_PANELS)), focus)
    }

    /// A thread's title, wherever it is.
    /// a popped-out trace's panel: "Trace: " and its thread's title
    fn trace_title(&self, thread: &str) -> String {
        format!("Trace: {}", self.thread_title(thread).unwrap_or_else(|| thread.trim_start_matches("ch_").to_string()))
    }

    /// Keeps an eye on a trace navigator: ⌥↩ (or its button) pops its trace out into a panel here.
    /// A pin opened in a Pinned panel: its post, in its thread in the window's thread panel; a side pin's side thread
    /// inside it. One unpinned there: at once, with Undo (writes.rs).
    pub(super) fn watch_pinned(v: &Entity<next_pinned::PinnedView>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(v, window, |r: &mut Root, _, e: &next_pinned::PinnedEvent, _, cx| match e {
            next_pinned::PinnedEvent::Open { thread, post, side } => r.open_pin(thread, post, *side, cx),
            next_pinned::PinnedEvent::Unpin { post } => r.set_pin(post, None, true, cx),
        })
        .detach();
    }

    pub fn open_pin(&mut self, thread: &str, post: &str, side: bool, cx: &mut Context<Self>) {
        self.status.clear();
        if !self.open_thread_found(thread) {
            self.status = "Couldn't find that pin's channel on this board".into();
        } else {
            // a deleted post's pin: its thread, at its start
            self.reveal(thread, post);
            // a side pin: its side thread, inside the thread's panel
            if side {
                self.side_wanted = Some((thread.to_string(), post.to_string(), None));
            }
        }
        cx.notify();
    }

    /// What a Machines panel asks: a run's or a new agent's thread opens in the window's thread panel; Open terminal
    /// opens a Terminal panel beside it, at its opener (opening that machine's shell straight from here: not yet);
    /// Settings' item opens Settings; ← gives the keys to the sidebar.
    pub(super) fn watch_machines(v: &Entity<next_machines::MachinesView>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(v, window, |r: &mut Root, _, e: &next_machines::MachinesEvent, window, cx| {
            use next_machines::MachinesEvent;
            r.status.clear();
            match e {
                MachinesEvent::OpenThread { thread } => {
                    if !r.open_thread_found(thread) {
                        r.status = "Couldn't find that channel on this board".into();
                    }
                }
                MachinesEvent::OpenTerminal { machine } => {
                    if let Some(panel) = r.terminal_panel(None, window, cx) {
                        // VEL-146: the shell opens in the new panel at once, as its "Shell on …" row would
                        let opens = match &panel {
                            Panel::Terminal(v, _) => Some(v.clone()),
                            _ => None,
                        };
                        let axis = r.room_for_new();
                        let tile = r.panels.tiles.split(axis);
                        let key = r.panels.fresh_key();
                        r.panels.held.insert(key.clone(), panel);
                        r.panels.tiles.set_content(tile, Content::Host(key));
                        r.panels.pickers.remove(&tile);
                        r.enter_panel(false, window, cx);
                        if let Some(v) = opens {
                            terminals::panel_open_shell(&v, machine, window, cx);
                        }
                    }
                }
                MachinesEvent::OpenSettings { .. } => r.open_settings(cx),
                // VEL-105 step 7 (dd-machines): a credential's Add opens dd-panes' store sheet on its form
                MachinesEvent::AddCredential { form } => r.want_credential_form(form.clone(), None, None, cx),
                MachinesEvent::Notice { words } => r.status = words.clone(),
                // a row menu's run or agent, as a post's link to it opens
                MachinesEvent::OpenLink { link } => {
                    r.open_link(link, cx);
                }
                MachinesEvent::Left => {
                    r.area = Area::Sidebar;
                    window.focus(&r.focus);
                }
            }
            cx.notify();
        })
        .detach();
    }

    /// What the extensions manager asks: a pane in a panel of its own, with the keys; an MCP server's form in Settings; ←
    /// gives the keys to the sidebar.
    pub(super) fn watch_extensions(v: &Entity<next_extensions::ManagerView>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(v, window, |r: &mut Root, _, e: &next_extensions::ManagerEvent, window, cx| {
            use next_extensions::ManagerEvent;
            r.status.clear();
            match e {
                ManagerEvent::OpenPane(spec) => {
                    if r.open_pane_panel(spec, None, window, cx).is_some() {
                        r.enter_panel(false, window, cx);
                    }
                }
                ManagerEvent::OpenSettings => r.show_settings(next_settings::pages::Page::Agents, cx),
                ManagerEvent::Notice(words) => r.status = words.clone(),
                ManagerEvent::Left => {
                    r.area = Area::Sidebar;
                    window.focus(&r.focus);
                }
            }
            cx.notify();
        })
        .detach();
    }

    pub(super) fn watch_navigator(v: &Entity<next_trace::NavigatorView>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(v, window, |r: &mut Root, _, e: &next_trace::NavigatorEvent, window, cx| {
            // the Traces screen's navigator lists core's traces: only a pane's (VEL-103) says the rest
            let next_trace::NavigatorEvent::PopOut(thread) = e else { return };
            r.pop_out_trace(thread.clone(), window, cx);
        })
        .detach();
    }

    /// A sidebar row's panel (Pinned, Machines, Extensions, Inbox, Needs you; the Mac app's panelRow, Panels.openList): the panel showing it comes
    /// forward with the keys, else a new one opens beside the focused panel on its roomier side, with the keys. From a
    /// screen (Traces, Files…) the window first goes back to its panels, where it was.
    pub fn open_side_panel(&mut self, which: super::sidebar::SidePanel, window: &mut Window, cx: &mut Context<Self>) {
        use super::sidebar::SidePanel;
        if which == SidePanel::Browse {
            self.open_sheet(super::sheets::Kind::Browse, window, cx);
            return;
        }
        self.back_to_panels();
        let shows = |p: Option<&Panel>| match which {
            SidePanel::Pinned => matches!(p, Some(Panel::Pinned(_))),
            SidePanel::Machines => matches!(p, Some(Panel::Machines(_))),
            SidePanel::Extensions => matches!(p, Some(Panel::Extensions(_))),
            SidePanel::Workflows => matches!(p, Some(Panel::Workflows(_))),
            SidePanel::Today => matches!(p, Some(Panel::Today(_))),
            SidePanel::Todos => matches!(p, Some(Panel::Todos(_))),
            SidePanel::Inbox => matches!(p, Some(Panel::Inbox)),
            SidePanel::NeedsYou => matches!(p, Some(Panel::NeedsYou)),
            // dd-tasks (VEL-104): a Project panel on the Roadmap
            SidePanel::Roadmap => matches!(p, Some(Panel::Project(v)) if v.read(cx).on_roadmap()),
            SidePanel::Browse => false,
        };
        let there = self.panels.tiles.leaves().iter().find(|t| shows(t.content.key().and_then(|k| self.panels.held.get(&k)))).map(|t| t.id);
        match there {
            Some(tile) => {
                self.panels.tiles.zoomed = None;
                self.panels.tiles.focus(tile);
            }
            None => {
                let kind = match which {
                    SidePanel::Pinned => Kind::Pinned,
                    SidePanel::Machines => Kind::Machines,
                    SidePanel::Extensions => Kind::Extensions,
                    SidePanel::Workflows => Kind::Workflows,
                    SidePanel::Today => Kind::Today,
                    SidePanel::Todos => Kind::Todos,
                    SidePanel::Inbox => Kind::Inbox,
                    SidePanel::NeedsYou => Kind::NeedsYou,
                    SidePanel::Roadmap => Kind::Project,
                    SidePanel::Browse => return,
                };
                let Some(panel) = self.make_panel(kind, window, cx) else { return };
                if let (SidePanel::Roadmap, Panel::Project(v)) = (which, &panel) {
                    v.update(cx, |v, cx| v.open_roadmap(cx));
                }
                let axis = self.room_for_new();
                let tile = self.panels.tiles.split(axis);
                let key = self.panels.fresh_key();
                self.panels.held.insert(key.clone(), panel);
                self.panels.tiles.set_content(tile, Content::Host(key));
                self.panels.pickers.remove(&tile);
            }
        }
        self.status.clear();
        self.enter_panel(false, window, cx);
        cx.notify();
    }

    /// From a screen (Traces, Files…), the window goes back to its panels, where it was, with its thread.
    fn back_to_panels(&mut self) {
        if self.shows_view() {
            let back = self.panels_place.clone().unwrap_or(super::sidebar::Place::Inbox);
            // as they were: a window with no thread panel (VEL-144) gets none for coming back
            self.set_place(back, false);
        }
    }

    /// A thread's trace in a panel of its own beside the focused one, on its roomier side, with the keys (Swift's popOut
    /// into PanelsView's openPanel). From the Traces screen the window first goes back to its panels, where it was.
    pub fn pop_out_trace(&mut self, thread: String, window: &mut Window, cx: &mut Context<Self>) {
        self.back_to_panels();
        let axis = self.room_for_new();
        let tile = self.panels.tiles.split(axis);
        let key = self.panels.fresh_key();
        let panel = self.trace_panel(thread, window, cx);
        self.panels.held.insert(key.clone(), panel);
        self.panels.tiles.set_content(tile, Content::Host(key));
        self.panels.pickers.remove(&tile);
        self.status.clear();
        self.enter_panel(false, window, cx);
        cx.notify();
    }

    /// One extension's pane in a panel of its own (VEL-89): its view on the spec (next_panes::one), in its panel's scope
    /// of the window's tree; `thread`, the one it was opened beside.
    pub(super) fn pane_panel(&mut self, spec: Map<String, Value>, thread: Option<i64>, window: &mut Window, cx: &mut Context<Self>) -> Panel {
        // MB-1007: the retired Trace extension's panes are core's traces (a pane's navigator pops one out as its spec)
        match kept::core_trace(&spec) {
            Some(What::Trace(t)) => return self.trace_panel(t, window, cx),
            // the extension's `live` pane opens as Live, its `traces` as All
            Some(_) => return self.navigator_panel(spec.get("open").and_then(Value::as_str) == Some("live"), window, cx),
            None => {}
        }
        let v = next_panes::one_view(self.board.clone(), spec, cx);
        next_ui::a11y::add_screen_for(cx, self.window_id, &v);
        // dd-calls (VEL-109): a call's panel: its view a screen of its own, and its Leave or Close closes the panel, as a
        // terminal's end does (the window's last goes back to What goes here?)
        if let Some(c) = v.read(cx).call_view() {
            next_ui::a11y::add_screen_for(cx, self.window_id, &c);
        }
        cx.subscribe_in(&v, window, |r: &mut Root, v, e: &next_panes::PanesEvent, window, cx| match e {
            next_panes::PanesEvent::Close => {
                let Some(tile) = r.pane_tile_of(v) else { return };
                r.close_pane_tile(tile, window, cx);
            }
            e @ next_panes::PanesEvent::Credential { .. } => r.pane_credential(v, e, cx),
            // VEL-103: a pane's trace popped out of its navigator: the extension's `trace` pane, a panel of its own
            next_panes::PanesEvent::Panel(spec) => {
                r.open_pane_panel(spec, None, window, cx);
            }
            next_panes::PanesEvent::Post(post) => r.pane_post(post, cx),
            next_panes::PanesEvent::Clicked => r.native_clicked(r.pane_tile_of(v), window, cx),
        })
        .detach();
        Panel::Pane(v, thread)
    }

    /// A click in a panel's page, a native view GPUI never hears (a web page's, an extension pane's): the panel takes the
    /// focus, as a click anywhere else in it does (EXT-223).
    pub(super) fn native_clicked(&mut self, tile: Option<TileId>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tile) = tile
            && self.panels.tiles.focused != tile
        {
            self.panels.tiles.focus(tile);
            self.enter_panel(false, window, cx);
            cx.notify();
        }
    }

    /// VEL-103: a pane's row link or file tile, opened as a post's (a profile's posts do the same: task_panels.rs).
    pub(super) fn pane_post(&mut self, e: &next_posts::ctx::PostEvent, cx: &mut Context<Self>) {
        match e {
            next_posts::ctx::PostEvent::Open(link) => {
                self.open_link(link, cx);
            }
            next_posts::ctx::PostEvent::OpenFile { file, version } => self.open_post_file(file, version.clone(), None, cx),
            _ => {}
        }
    }

    /// VEL-103: a pane's credential block's Add: the store sheet on its extension's form; once it's in, that pane's view
    /// sends `tap "added"` (secret_form.rs).
    pub(super) fn pane_credential(&mut self, v: &Entity<next_panes::PanesView>, e: &next_panes::PanesEvent, cx: &mut Context<Self>) {
        if let next_panes::PanesEvent::Credential { form, label, pane, block } = e {
            self.want_credential_form(form.clone(), label.clone(), Some((v.downgrade(), pane.clone(), block.clone())), cx);
        }
    }

    /// A pane's panel closes (a call's Leave or Close, a terminal's end): the window's last goes back to What goes here?
    fn close_pane_tile(&mut self, tile: TileId, window: &mut Window, cx: &mut Context<Self>) {
        if self.panels.count() > 1 {
            self.close_panel(Some(tile), window, cx);
        } else {
            if let Some(key) = self.panels.key_of(tile) {
                self.panels.held.remove(&key);
            }
            self.panels.tiles.set_content(tile, Content::Empty);
            self.panels.pickers.insert(tile, Picker::default());
            self.enter_panel(false, window, cx);
        }
        cx.notify();
    }

    /// The panel showing this call closes, where one does: you left it from the bar or with ⇧⌘H.
    pub fn close_call_panel(&mut self, call: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tile) = self.call_tile(call, cx) {
            self.close_pane_tile(tile, window, cx);
        }
    }

    /// The tile of the panel holding this pane view.
    fn pane_tile_of(&self, v: &Entity<next_panes::PanesView>) -> Option<TileId> {
        self.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
            Some(Panel::Pane(o, _)) if o == v => Some(t.id),
            _ => None,
        })
    }

    /// The tile of the panel showing this call (a pane panel whose spec is the call's).
    pub(crate) fn call_tile(&self, call: &str, cx: &gpui::App) -> Option<TileId> {
        self.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
            Some(Panel::Pane(v, _)) if v.read(cx).spec().as_ref().and_then(next_panes::one::call) == Some(call) => Some(t.id),
            _ => None,
        })
    }

    /// The call whose panel has the focus, if one does (tests: which call's panel came forward).
    pub fn call_panel_shown(&self, cx: &gpui::App) -> Option<String> {
        let key = self.panels.key_of(self.panels.tiles.focused)?;
        match self.panels.held.get(&key) {
            Some(Panel::Pane(v, _)) => v.read(cx).spec().as_ref().and_then(next_panes::one::call).map(str::to_string),
            _ => None,
        }
    }

    /// A call's panel, forward (VEL-109; Swift's Panels.openCall): the panel already showing it takes the focus (and
    /// the zoom goes); else a new one goes beside its thread's panel (else the focused one), on its roomier side, with
    /// the focus. Its spec is Swift's PaneLayout.Spec.call, `{kind: call, call, machine}`, so a saved layout keeps it.
    /// None: a call the board doesn't know.
    pub fn open_call_panel(&mut self, call: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<TileId> {
        let c = self.board.borrow().calls()?.call(call).cloned()?;
        let thread = next_board::calls::thread_of(&c).to_string();
        self.back_to_panels();
        if let Some(tile) = self.call_tile(call, cx) {
            self.panels.tiles.zoomed = None;
            self.panels.tiles.focus(tile);
            // VEL-115's rule 2: a panel that comes forward takes the keys, and the outline with them
            self.enter_panel(false, window, cx);
            cx.notify();
            return Some(tile);
        }
        let beside = self.panels.tiles.leaves().iter().find_map(|l| match l.content.key().and_then(|k| self.panels.held.get(&k)) {
            Some(Panel::Thread(None)) if self.shown_thread().as_deref() == Some(thread.as_str()) => Some(l.id),
            Some(Panel::Thread(Some(s))) if s.thread.as_deref() == Some(thread.as_str()) => Some(l.id),
            _ => None,
        });
        if let Some(b) = beside {
            self.panels.tiles.focus(b);
        }
        self.panels.tiles.zoomed = None;
        let axis = self.room_for_new();
        let tile = self.panels.tiles.split(axis);
        let mut spec = Map::new();
        spec.insert("kind".into(), Value::from("call"));
        spec.insert("call".into(), Value::from(call));
        spec.insert("machine".into(), Value::from(next_board::calls::machine_of(&c)));
        let panel = self.pane_panel(spec, kept::thread_number(&thread), window, cx);
        if let Some(old) = self.panels.key_of(tile) {
            self.panels.held.remove(&old);
        }
        let key = self.panels.fresh_key();
        self.panels.held.insert(key.clone(), panel);
        self.panels.tiles.set_content(tile, Content::Host(key));
        self.panels.pickers.remove(&tile);
        self.panels.tiles.focus(tile);
        self.enter_panel(false, window, cx);
        cx.notify();
        Some(tile)
    }

    /// The call the board says should come forward (one this device just started or joined, once its node has it),
    /// into its panel: looked at with the board, twice a second (main.rs).
    pub fn bring_calls_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.board.borrow_mut().take_call_open();
        if let Some(call) = call {
            self.open_call_panel(&call, window, cx);
        }
    }

    /// The tile of the panel showing this pane spec, if one does (next_panes::one::same_spec).
    /// EXT-182: an extension's page in Settings as a panel: Settings' own view on that one page, so it shows and writes
    /// what Settings does and each follows the other.
    pub(super) fn settings_panel(&mut self, extension: &str, cx: &mut Context<Self>) -> Panel {
        let v = next_settings::pane(self.board.clone(), extension, cx);
        next_ui::a11y::add_screen_for(cx, self.window_id, &v);
        Panel::Settings(v)
    }

    /// The tile of the panel showing an extension's Settings page.
    /// VEL-213: what a panel's gear opens, and ⌘I with it focused: its project's settings on a board, or its extension's
    /// Settings page (EXT-182) where the extension has one. None: no gear. (EXT-192's per-pane key lists come next.)
    pub(super) fn gear(&self, tile: TileId, cx: &gpui::App) -> Option<Gear> {
        match self.panels.key_of(tile).and_then(|k| self.panels.held.get(&k))? {
            Panel::Project(v) => v.read(cx).open_key().map(|_| Gear::Project(v.clone())),
            Panel::Pane(v, _) => {
                let ext = v.read(cx).spec()?.get("extension")?.as_str()?.to_string();
                let panes = next_board::extensions::menu_panes(&self.board.borrow().extensions());
                panes.iter().position(|p| p.settings && p.extension == ext).map(|i| Gear::Extension(i as u16))
            }
            _ => None,
        }
    }

    /// Opens what the panel's gear does: a board's settings over it, or its extension's Settings page in a panel beside it
    /// (the one there is, if one shows it already). False: it has none.
    pub(super) fn open_gear(&mut self, tile: TileId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.gear(tile, cx) {
            Some(Gear::Project(v)) => v.update(cx, |v, cx| v.open_settings(cx)),
            Some(Gear::Extension(i)) => {
                self.panels.tiles.focus(tile);
                self.split_panel(Axis::H);
                self.pick(Kind::Pane(i), window, cx)
            }
            None => false,
        }
    }

    /// VEL-208: the panel showing Today, if one is.
    pub fn today_tile(&self) -> Option<TileId> {
        self.panels.tiles.leaves().iter().find(|t| matches!(t.content.key().and_then(|k| self.panels.held.get(&k)), Some(Panel::Today(_)))).map(|t| t.id)
    }

    fn settings_tile(&self, extension: &str, cx: &gpui::App) -> Option<TileId> {
        self.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
            Some(Panel::Settings(v)) if v.read(cx).pane_extension() == Some(extension) => Some(t.id),
            _ => None,
        })
    }

    fn pane_tile(&self, spec: &Map<String, Value>, cx: &gpui::App) -> Option<TileId> {
        self.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
            Some(Panel::Pane(v, _)) if v.read(cx).spec().is_some_and(|s| next_panes::one::same_spec(&s, spec)) => Some(t.id),
            _ => None,
        })
    }

    /// An extension's pane (a layout's spec: `{extension, open, target}`, as an agent's open_pane brings it) in a panel
    /// of its own, as Swift's Panels.openPane puts it. A panel already showing it takes the focus. Failing that, the
    /// pane panel of the same extension beside that thread takes it. Failing that, a new panel goes beside the
    /// thread's panel (else the focused one), on its roomier side, with the focus. The keys stay where they are.
    /// None: the spec names no extension.
    pub fn open_pane_panel(&mut self, spec: &Map<String, Value>, from_thread: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Option<TileId> {
        let ext = next_panes::one::extension(spec)?.to_string();
        self.back_to_panels();
        let thread = from_thread.and_then(kept::thread_number);
        if let Some(tile) = self.pane_tile(spec, cx) {
            self.panels.tiles.zoomed = None;
            self.panels.tiles.focus(tile);
            cx.notify();
            return Some(tile);
        }
        let same_ext = thread.and_then(|n| {
            self.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
                Some(Panel::Pane(v, Some(of))) if *of == n && v.read(cx).spec().as_ref().and_then(next_panes::one::extension) == Some(ext.as_str()) => Some(t.id),
                _ => None,
            })
        });
        let tile = match same_ext {
            Some(tile) => {
                self.panels.tiles.zoomed = None;
                tile
            }
            None => {
                // beside the thread's panel, where there's one
                let beside = from_thread.and_then(|t| {
                    self.panels.tiles.leaves().iter().find_map(|l| match l.content.key().and_then(|k| self.panels.held.get(&k)) {
                        Some(Panel::Thread(None)) if self.shown_thread().as_deref() == Some(t) => Some(l.id),
                        Some(Panel::Thread(Some(s))) if s.thread.as_deref() == Some(t) => Some(l.id),
                        _ => None,
                    })
                });
                if let Some(b) = beside {
                    self.panels.tiles.focus(b);
                }
                self.panels.tiles.zoomed = None;
                let axis = self.room_for_new();
                self.panels.tiles.split(axis)
            }
        };
        let panel = self.pane_panel(spec.clone(), thread, window, cx);
        if let Some(old) = self.panels.key_of(tile) {
            self.panels.held.remove(&old);
        }
        let key = self.panels.fresh_key();
        self.panels.held.insert(key.clone(), panel);
        self.panels.tiles.set_content(tile, Content::Host(key));
        self.panels.pickers.remove(&tile);
        self.panels.tiles.focus(tile);
        let _ = window;
        cx.notify();
        Some(tile)
    }

    /// Closes every panel showing this pane (by its id, as `close_pane` names it), as ⌘W does: how many closed.
    pub fn close_pane_panels(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let tiles: Vec<TileId> = self
            .panels
            .tiles
            .leaves()
            .iter()
            .filter_map(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
                Some(Panel::Pane(v, _)) => {
                    let v = v.read(cx);
                    let id = v.spec().and_then(|s| s.get("id").and_then(Value::as_str).map(str::to_string));
                    (id.as_deref() == Some(pane_id) || v.shown_pane().and_then(|p| p.id.as_deref()) == Some(pane_id)).then_some(t.id)
                }
                _ => None,
            })
            .collect();
        // the last panel isn't the panels' to close (close_panel): it stays, showing its pane closed
        tiles.into_iter().filter(|t| self.close_panel(Some(*t), window, cx)).count()
    }

    /// One thread's trace in a panel of its own (popped out, or kept so): Esc with nothing of its own to close gives the
    /// keys back to the window.
    fn trace_panel(&mut self, thread: String, window: &mut Window, cx: &mut Context<Self>) -> Panel {
        let v = next_trace::trace_view(self.board.clone(), &thread, cx);
        next_ui::a11y::add_screen_for(cx, self.window_id, &v);
        cx.subscribe_in(&v, window, |r: &mut Root, _, e: &next_trace::trace::TraceEvent, window, cx| match e {
            next_trace::trace::TraceEvent::Leave => {
                r.area = Area::Thread;
                window.focus(&r.focus);
                cx.notify();
            }
            // only a pane's trace asks for a span's words (VEL-103); a thread's has them from core
            next_trace::trace::TraceEvent::OpenSpan(_) => {}
        })
        .detach();
        Panel::Trace(v, thread)
    }

    /// A terminal panel (`spec`: what a layout says it had), at Open a terminal. A terminal it takes is shown nowhere
    /// else (another terminal panel, or beside the thread, lets it go); when its program ends with `on_exit` close, the
    /// panel closes, the window's last going back to What goes here?, as Esc does with nothing typed.
    pub(super) fn terminal_panel(&mut self, came: Option<Map<String, Value>>, window: &mut Window, cx: &mut Context<Self>) -> Option<Panel> {
        let spec = came.as_ref().and_then(|c| c.get("pane")).and_then(Value::as_object).cloned();
        let v = terminals::new_panel(&self.board, spec, cx);
        next_ui::a11y::add_screen_for(cx, self.window_id, &v);
        cx.subscribe_in(&v, window, |r: &mut Root, v, e: &PanelEvent, window, cx| {
            match e {
                PanelEvent::Took(id) => {
                    r.terminals.let_go(id, cx);
                    let others: Vec<_> = r
                        .panels
                        .held
                        .values()
                        .filter_map(|p| match p {
                            Panel::Terminal(o, _) if o != v => Some(o.clone()),
                            _ => None,
                        })
                        .collect();
                    for o in others {
                        terminals::panel_let_go(&o, id, cx);
                    }
                }
                // its terminal took the focus (a click GPUI never sees): this panel is the active one, the mark on it
                PanelEvent::Focused => {
                    if let Some(tile) = r.terminal_tile(v)
                        && (r.panels.tiles.focused != tile || r.area != Area::Thread)
                    {
                        r.panels.tiles.focus(tile);
                        r.area = Area::Thread;
                        cx.notify();
                    }
                }
                PanelEvent::Close if r.panels.count() > 1 => {
                    if let Some(tile) = r.terminal_tile(v) {
                        r.close_panel(Some(tile), window, cx);
                    }
                }
                PanelEvent::Close | PanelEvent::Back => {
                    if let Some(tile) = r.terminal_tile(v) {
                        if let Some(key) = r.panels.key_of(tile) {
                            r.panels.held.remove(&key);
                        }
                        r.panels.tiles.set_content(tile, Content::Empty);
                        r.panels.pickers.insert(tile, Picker::default());
                        r.enter_panel(false, window, cx);
                    }
                }
            }
            cx.notify();
        })
        .detach();
        Some(Panel::Terminal(v, came))
    }

    /// dd-panes-term (VEL-103): a terminal's link (`pointman://terminal/term_42`), as the Mac app's Navigator.show(terminal:):
    /// the panel showing it takes the keys, else a new terminal panel beside the focused one shows it. Only a terminal
    /// this app opened can show here, as only it holds the key: for another the status says so, as Swift's notice.
    pub(super) fn open_terminal_link(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (listed, held) = {
            let b = self.board.borrow();
            (b.terminals().iter().any(|t| t.id == id), b.holds_terminal(id))
        };
        if !held {
            self.status = TERMINAL_NOT_HERE.into();
            return false;
        }
        if !listed {
            self.status = "Couldn't find that terminal on this board".into();
            return false;
        }
        let shown = self
            .panels
            .tiles
            .leaves()
            .iter()
            .find(|t| match t.content.key().and_then(|k| self.panels.held.get(&k)) {
                Some(Panel::Terminal(v, _)) => terminals::panel_shows(v, cx).as_deref() == Some(id),
                _ => false,
            })
            .map(|t| t.id);
        let tile = match shown {
            Some(tile) => tile,
            None => {
                let Some(panel) = self.terminal_panel(None, window, cx) else { return false };
                let Panel::Terminal(v, _) = &panel else { return false };
                // it shows once the panel draws (Open a terminal's waiting: at once, as the board lists it and holds it)
                terminals::panel_wait_for(v, id, cx);
                self.put_beside(panel).0
            }
        };
        self.panels.tiles.focus(tile);
        self.status.clear();
        self.enter_panel(false, window, cx);
        cx.notify();
        true
    }

    /// the tile a terminal panel is in
    fn terminal_tile(&self, v: &Entity<TerminalPanel>) -> Option<TileId> {
        self.panels.tiles.leaves().iter().find(|t| matches!(t.content.key().and_then(|k| self.panels.held.get(&k)), Some(Panel::Terminal(o, _)) if o == v)).map(|t| t.id)
    }

    /// The terminals the window's terminal panels show (their ids), and their panes, while the panels are drawn.
    pub(super) fn panel_terminals(&self, cx: &gpui::App) -> (Vec<String>, Vec<gpui::EntityId>) {
        let mut ids = vec![];
        let mut panes = vec![];
        if self.shows_view() {
            return (ids, panes);
        }
        for t in self.panels.tiles.leaves() {
            if let Some(Panel::Terminal(v, _)) = t.content.key().and_then(|k| self.panels.held.get(&k)) {
                if let Some(p) = terminals::panel_pane(v, cx) {
                    panes.push(p);
                }
                ids.extend(terminals::panel_shows(v, cx));
            }
        }
        (ids, panes)
    }

    pub(super) fn thread_title(&self, id: &str) -> Option<String> {
        let b = self.board.borrow();
        b.channel(id).map(|c| next_board::title(&c))
    }

    /// What VoiceOver hears of a panel showing a channel: "Channel: Planning", "Direct message: airlane".
    fn channel_label(&self, id: Option<&str>) -> String {
        let c = id.and_then(|id| self.board.borrow().channel(id));
        let what = if c.as_ref().is_some_and(next_board::is_dm) { "Direct message" } else { "Channel" };
        format!("{what}: {}", c.map(|c| next_board::title(&c)).unwrap_or_default())
    }

    /// The window's own thread panel while no thread is on it (PanelsView.swift:571): "No channel selected" and what to
    /// do, over the whole panel, with no reply box
    fn no_thread(&self, cx: &gpui::App) -> AnyElement {
        let p = palette(cx).clone();
        let note = match self.key_symbol("new.thread") {
            Some(k) => format!("Pick a channel, or make one with {k}."),
            None => "Pick a channel, or make one.".into(),
        };
        div().relative().flex_1().min_w_0().h_full().flex().child(unavailable(&p, crate::sidebar::CHANNEL_ICON, "No channel selected", &note)).into_any_element()
    }

    /// The thread the window's own thread panel shows, for its strip: the one on screen (kept while the list shows
    /// Today, as Swift's panel keeps its content), else the list's
    fn shown_thread(&self) -> Option<String> {
        self.posts_thread.clone().or_else(|| self.current_thread())
    }

    /// A project panel's name (PanelTitles.title): its project's name as the sidebar says it, else its key; "Project"
    /// while it shows the projects list, as Swift's panel with no project
    fn project_title(&self, v: &Entity<next_projects::ProjectsView>, cx: &gpui::App) -> String {
        let Some(key) = v.read(cx).open_key() else { return "Project".into() };
        let projects = self.board.borrow().projects();
        projects.iter().find(|p| p.key == key).and_then(|p| p.work.as_option().map(|w| w.title.clone())).unwrap_or_else(|| key.to_string())
    }

    /// A click from the accessibility tree on a panel's ✕ or a picker's row: done on the next draw, which has the window
    /// (the keys move with it).
    /// Each split's axis and share, in the order the dividers are drawn (depth first).
    pub fn splits(&self) -> Vec<(Axis, f32)> {
        fn walk(n: &TreeNode, out: &mut Vec<(Axis, f32)>) {
            if let TreeNode::Split { axis, ratio, a, b } = n {
                out.push((*axis, *ratio));
                walk(a, out);
                walk(b, out);
            }
        }
        let mut out = vec![];
        if self.panels.tiles.zoomed.is_none() {
            walk(&self.panels.tiles.root, &mut out);
        }
        out
    }

    pub(super) fn panel_click(&mut self, node: u64) -> bool {
        if (A_LAYOUT0..A_LAYOUT0 + 9).contains(&node) || (A_LAYOUT_ADD..=A_LAYOUT_MENU_DELETE).contains(&node) {
            self.deferred = Some(node);
            return true;
        }
        if (super::A_THREAD_ROW..super::A_REPLY).contains(&node) {
            // a thread row, while an empty panel has the focus: it goes there
            self.area = Area::List;
            self.deferred = Some(node);
            return true;
        }
        if !(A_PANEL0..A_PANELS_END).contains(&node) || self.panels.tiles.leaves().iter().all(|t| t.id % 200 != (node - A_PANEL0) / 40) {
            return false;
        }
        self.deferred = Some(node);
        true
    }

    /// The click `panel_click` kept.
    pub(super) fn panel_act(&mut self, node: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if node == super::A_SIDE_MAC {
            self.open_side_panel(super::sidebar::SidePanel::Machines, window, cx);
            return true;
        }
        if (super::A_SIDE_ROW..super::A_THREADS).contains(&node) {
            // a sidebar row that opens a panel (Pinned, Machines), or a channel in the empty panel with the focus
            self.open_row_in((node - super::A_SIDE_ROW) as usize, window, cx);
            return true;
        }
        if (super::A_THREAD_ROW..super::A_REPLY).contains(&node) {
            self.open_item_here((node - super::A_THREAD_ROW) as usize, window, cx);
            return true;
        }
        match node {
            n if (A_LAYOUT0..A_LAYOUT0 + 9).contains(&n) => return self.use_layout((n - A_LAYOUT0) as usize, window, cx),
            A_LAYOUT_ADD => return self.start_naming(window, cx),
            A_LAYOUT_SAVE => {
                let name = self.panels.naming.as_ref().map(|f| f.read(cx).value().to_string()).unwrap_or_default();
                self.finish_naming(Some(name), None, window, cx);
                return true;
            }
            A_LAYOUT_UPDATE => {
                let at = self.panels.current;
                let name = at.and_then(|c| self.panels.layouts.get(c)).map(|l| l.name.clone());
                self.finish_naming(name, at, window, cx);
                return true;
            }
            A_LAYOUT_CANCEL => {
                self.finish_naming(None, None, window, cx);
                return true;
            }
            A_LAYOUT_MENU_SAVE | A_LAYOUT_MENU_DELETE => {
                let Some(i) = self.panels.layout_menu else { return false };
                return if node == A_LAYOUT_MENU_SAVE { self.save_window_here(i, cx) } else { self.delete_layout_here(i, cx) };
            }
            _ => {}
        }
        if !(A_PANEL0..A_PANELS_END).contains(&node) {
            return false;
        }
        let rel = node - A_PANEL0;
        let (place, part) = (rel / 40, rel % 40);
        let Some(tile) = self.panels.tiles.leaves().iter().map(|t| t.id).find(|t| t % 200 == place) else { return false };
        match part {
            P_CLOSE => self.close_panel(Some(tile), window, cx),
            P_INSTR_DONE => self.instructions_done(tile, cx),
            P_INSTR_HIDE => self.instructions_hide(tile, cx),
            P_INSTR_SHOW => self.instructions_show(tile),
            P_SPLIT_RIGHT | P_SPLIT_DOWN => {
                // from a narrow bar's ⋯ menu too (VEL-75)
                self.panels.panel_menu = None;
                self.panels.tiles.focus(tile);
                self.run_panels(if part == P_SPLIT_RIGHT { "panels.split_right" } else { "panels.split_down" }, window, cx)
            }
            P_MENU => {
                self.panels.panel_menu = if self.panels.panel_menu == Some(tile) { None } else { Some(tile) };
                cx.notify();
                true
            }
            P_MENU_ZOOM => {
                self.panels.panel_menu = None;
                self.panels.tiles.focus(tile);
                self.run_panels("panels.zoom", window, cx)
            }
            P_MENU_EVEN => {
                self.panels.panel_menu = None;
                self.run_panels("panels.even", window, cx)
            }
            P_MENU_HAND0 | P_MENU_HAND1 => {
                let Some((what, _)) = self.hand_over_rows(tile, cx).into_iter().nth((part - P_MENU_HAND0) as usize) else { return false };
                self.panels.panel_menu = None;
                self.panels.tiles.focus(tile);
                self.hand_over(tile, what, window, cx)
            }
            P_KEYS => {
                let Some(Panel::Terminal(v, _)) = self.panels.key_of(tile).and_then(|k| self.panels.held.get(&k)) else { return false };
                let v = v.clone();
                match terminals::panel_keys(&v, cx) {
                    Some((action, _)) => terminals::panel_run(&v, action, window, cx),
                    None => false,
                }
            }
            p if (P_ROW0..P_ROW0 + P_ROWS).contains(&p) => {
                let Some(row) = self.tile_rows(tile).into_iter().nth((p - P_ROW0) as usize) else { return false };
                self.panels.tiles.focus(tile);
                self.pick(row.kind, window, cx)
            }
            _ => false,
        }
    }
}

// ---- a workflow's instructions on top of a panel (FLOW-4; PaneInstructions.swift, PanelKeys.swift's instructions)

impl Root {
    /// What a thread or Project panel is on, as its layout entry would say (the kinds whose `pane` spec Next keeps).
    fn spec_what(&self, key: &str, cx: &gpui::App) -> Option<What> {
        match self.panels.held.get(key)? {
            Panel::Thread(None) => Some(What::Thread(self.current_thread())),
            Panel::Thread(Some(slot)) => Some(What::Thread(slot.thread.clone())),
            // dd-tasks (VEL-104)
            Panel::Project(v) if v.read(cx).on_roadmap() => Some(What::Roadmap),
            Panel::Project(v) => {
                Some(What::Project(v.read(cx).open_key().map(str::to_string).or_else(|| self.panels.wants.get(key).cloned())))
            }
            _ => None,
        }
    }

    /// The panel's `pane` spec as its layout gave it, while it's still on what it was then.
    fn panel_spec(&self, key: &str, what: &What) -> Option<&Map<String, Value>> {
        self.panels.specs.get(key).filter(|(w, _)| w == what).map(|(_, s)| s)
    }

    /// The panel's instructions, in its layout entry: shown or put away.
    pub fn instructions_of(&self, tile: TileId, cx: &gpui::App) -> Option<kept::Instructions> {
        let key = self.panels.key_of(tile)?;
        let what = self.spec_what(&key, cx)?;
        kept::instructions(self.panel_spec(&key, &what)?)
    }

    /// The panel's instructions while they show (not put away): PaneInstructionsHidden.shown.
    pub fn shown_instructions(&self, tile: TileId, cx: &gpui::App) -> Option<kept::Instructions> {
        let i = self.instructions_of(tile, cx)?;
        let hidden = self.panels.ids.get(&tile).and_then(|id| self.panels.hidden.get(id));
        (hidden != Some(&i.text)).then_some(i)
    }

    /// Done: the instructions leave the panel's spec, so the next layout save leaves them out (who opened it stays).
    pub fn instructions_done(&mut self, tile: TileId, cx: &gpui::App) -> bool {
        let Some(key) = self.panels.key_of(tile) else { return false };
        let Some(what) = self.spec_what(&key, cx) else { return false };
        let Some((w, spec)) = self.panels.specs.get_mut(&key) else { return false };
        if *w != what || spec.remove("instructions").is_none() {
            return false;
        }
        if let Some(id) = self.panels.ids.get(&tile) {
            self.panels.hidden.remove(id);
        }
        true
    }

    /// Hide: put away on this Mac, kept in the layout; Instructions at the panel's top shows them again.
    pub fn instructions_hide(&mut self, tile: TileId, cx: &gpui::App) -> bool {
        let Some(i) = self.shown_instructions(tile, cx) else { return false };
        let id = self.panels.ids.entry(tile).or_insert_with(kept::new_id).clone();
        self.panels.hidden.insert(id, i.text);
        true
    }

    /// The tab at the panel's top: the instructions put away show again.
    pub fn instructions_show(&mut self, tile: TileId) -> bool {
        self.panels.ids.get(&tile).and_then(|id| self.panels.hidden.remove(id)).is_some()
    }

    /// A panel's content as a layout says it (PanelContent's fields, a `pane` spec with them): what core's layout sync
    /// gives a panel (VEL-44), and a workflow's panel step with its instructions. On the same thread or project it
    /// only takes the spec; else the window opens again from its kept shape with this panel's content in place.
    pub fn set_panel_content(&mut self, tile: TileId, content: Option<Map<String, Value>>, window: &mut Window, cx: &mut Context<Self>) {
        let came = kept::what(content.as_ref());
        if let Some(key) = self.panels.key_of(tile)
            && self.spec_what(&key, cx).as_ref() == Some(&came)
        {
            match content.as_ref().and_then(|c| c.get("pane")).and_then(Value::as_object) {
                Some(pane) => self.panels.specs.insert(key, (came, pane.clone())),
                None => self.panels.specs.remove(&key),
            };
            cx.notify();
            return;
        }
        fn put(n: &mut SNode, id: &str, content: &Option<Map<String, Value>>) {
            match n {
                SNode::Leaf { panel } if panel.id == id => panel.content = content.clone(),
                SNode::Leaf { .. } => {}
                SNode::Split { first, second, .. } => {
                    put(first, id, content);
                    put(second, id, content);
                }
            }
        }
        let mut saved = self.saved_panels(cx);
        let Some(id) = self.panels.ids.get(&tile).cloned() else { return };
        put(&mut saved.tree, &id, &content);
        self.show_tree(&saved.tree, &saved.focused, None, window, cx);
    }

    /// The focused panel's instructions take Esc (Hide) and ⌘↩ (Done) while that panel has the keys, not the sidebar
    /// or the list. Typing there, Esc stays the reply box's; ⌘↩ never types, so it's Done there too. None: not theirs.
    pub(super) fn instructions_key(&mut self, stroke: &Stroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let now = std::time::Instant::now();
        if self.area != Area::Thread || self.shows_view() || self.keys.waiting("window", now) || self.keys.waiting("post", now) {
            return None;
        }
        let tile = self.panels.tiles.focused;
        self.shown_instructions(tile, cx)?;
        let typing = self.reply.focus_handle(cx).is_focused(window) || terminals::Terminals::focused(window, cx);
        if typing && stroke.mods & next_actions::CMD == 0 {
            return None;
        }
        match self.keys.feed(stroke, "instructions", false, false, now) {
            next_actions::Outcome::Act(id) => {
                let done = self.run(&id, window, cx);
                cx.notify();
                Some(done)
            }
            next_actions::Outcome::Hold => Some(true),
            next_actions::Outcome::Pass => None,
        }
    }

    /// The card over the panel's top (PaneInstructionsCard): who put it there, the text as written (no Markdown, no
    /// links), Done and Hide with their keys; under half the panel, scrolling past that. Put away: a tab that brings it
    /// back.
    /// `top`: how far down from the panel's top they sit (under a hover bar, HOVER_INSTRUCTIONS)
    fn instructions_element(&self, tile: TileId, top: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let i = self.instructions_of(tile, cx)?;
        let p = palette(cx).clone();
        let over = div().absolute().top(pt(top)).left_0().right_0().px_3().pt_2().flex().flex_col();
        if self.shown_instructions(tile, cx).is_none() {
            let tab = div()
                .id(("instructions-show", tile as usize))
                .relative()
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(p.accent)
                .bg(p.surface)
                .text_xs()
                .cursor_pointer()
                .child(track(&self.rects, panel_node(tile, P_INSTR_SHOW)))
                .child("⚡ Instructions")
                .on_click(cx.listener(move |r, _, _, cx| {
                    r.instructions_show(tile);
                    cx.notify();
                }));
            return Some(over.items_end().child(tab).into_any_element());
        }
        let height = self.rects.borrow().get(&panel_node(tile, P_PANEL)).map(|b| f32::from(b.size.height)).unwrap_or(600.);
        let cap = (height * 0.4).clamp(66., 360.);
        let key = |id: &str| self.keys.keys(id).first().map(|t| t.symbol()).unwrap_or_default();
        let button = |label: &str, keys: String, prominent: bool, part: u64| {
            div()
                .id(("instructions-button", (tile * 10 + part) as usize))
                .relative()
                .flex()
                .items_center()
                .gap_1()
                .px_3()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if prominent { p.ink } else { p.accent })
                .bg(if prominent { p.accent } else { p.top })
                .child(track(&self.rects, panel_node(tile, part)))
                .child(label.to_string())
                .when(!keys.is_empty(), |d| d.child(div().text_xs().px_1().rounded_full().border_1().border_color(p.edge).child(keys)))
        };
        let done = button("Done", key("instructions.done"), true, P_INSTR_DONE).on_click(cx.listener(move |r, _, _, cx| {
            r.instructions_done(tile, cx);
            cx.notify();
        }));
        let hide = button("Hide", key("instructions.hide"), false, P_INSTR_HIDE).on_click(cx.listener(move |r, _, _, cx| {
            r.instructions_hide(tile, cx);
            cx.notify();
        }));
        let card = div()
            .relative()
            .max_w(gpui::px(680.))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(p.accent)
            .bg(p.surface)
            .shadow_md()
            .child(track(&self.rects, panel_node(tile, P_INSTR)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_sm()
                    .child(div().text_color(p.warm).child("⚡"))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Instructions"))
                    .children(i.by.as_ref().map(|by| div().text_xs().text_color(p.dim).child(format!("· from @{by}")))),
            )
            .child(
                div()
                    .id(("instructions-text", tile as usize))
                    .relative()
                    .max_h(gpui::px(cap))
                    .overflow_y_scroll()
                    .text_sm()
                    .child(track(&self.rects, panel_node(tile, P_INSTR_TEXT)))
                    .child(i.text.clone()),
            )
            .child(div().flex().gap_2().child(done).child(hide));
        Some(over.child(card).into_any_element())
    }

    /// The card's nodes in the tree, with the Mac app's identifiers (pane-instructions, -text, -done, -hide, -show).
    fn instructions_nodes(&self, tile: TileId, nodes: &mut Vec<(NodeId, Node)>, inner: &mut Vec<NodeId>, cx: &gpui::App) {
        let Some(i) = self.instructions_of(tile, cx) else { return };
        let rects = self.rects.borrow();
        let shown = self.shown_instructions(tile, cx).is_some();
        let mut part = |part: u64, role: Role, label: String, ident: &str, click: bool| -> Option<NodeId> {
            let b = rects.get(&panel_node(tile, part))?;
            let mut n = Node::new(role);
            n.set_label(label);
            n.set_author_id(ident);
            n.set_bounds(next_ui::arect(*b));
            if click {
                n.add_action(A11yAction::Click);
            }
            let id = NodeId(panel_node(tile, part));
            nodes.push((id, n));
            Some(id)
        };
        if !shown {
            inner.extend(part(P_INSTR_SHOW, Role::Button, "Show the instructions".into(), "pane-instructions-show", true));
            return;
        }
        let by = i.by.as_ref().map(|b| format!(" from @{b}")).unwrap_or_default();
        let kids: Vec<NodeId> = [
            part(P_INSTR_TEXT, Role::Label, i.text.clone(), "pane-instructions-text", false),
            part(P_INSTR_DONE, Role::Button, "Done".into(), "pane-instructions-done", true),
            part(P_INSTR_HIDE, Role::Button, "Hide".into(), "pane-instructions-hide", true),
        ]
        .into_iter()
        .flatten()
        .collect();
        if let Some(card) = part(P_INSTR, Role::Group, format!("Instructions{by}"), "pane-instructions", false) {
            if let Some((_, n)) = nodes.iter_mut().find(|(id, _)| *id == card) {
                n.set_children(kids);
            }
            inner.push(card);
        }
    }
}

// ---- kept between launches, and the saved layouts (Panels.swift's Saved and SavedLayout, in its shape: kept.rs)

impl Root {
    /// What a panel holds, as the Mac app keeps it (none: an empty panel).
    fn panel_content(&self, t: &Tile, cx: &gpui::App) -> Option<Map<String, Value>> {
        let key = t.content.key()?;
        let what = match self.panels.held.get(&key)? {
            Panel::Thread(None) => What::Thread(self.window_thread().or_else(|| self.reopening(&key))),
            Panel::Thread(Some(slot)) => What::Thread(slot.thread.clone().or_else(|| self.reopening(&key))),
            // dd-tasks (VEL-104)
            Panel::Project(v) if v.read(cx).on_roadmap() => What::Roadmap,
            Panel::Project(v) => What::Project(v.read(cx).open_key().map(str::to_string).or_else(|| self.panels.wants.get(&key).cloned())),
            Panel::Workflows(_) => What::Workflows,
            Panel::Today(_) => What::Today,
            Panel::Todos(_) => What::Todos,
            Panel::Traces(_) => What::Traces,
            Panel::Trace(_, thread) => What::Trace(thread.clone()),
            Panel::Extensions(v) => What::Extensions(v.read(cx).listing()),
            // VEL-103: rota's accounts pane is kept as Swift's Rota panel, its machine as its source
            Panel::Pane(v, _) if v.read(cx).spec().is_some_and(|s| is_rota(&s)) => What::Rota(rota_source(&v.read(cx).spec().unwrap_or_default())),
            Panel::Pane(v, thread) => What::Pane(v.read(cx).spec().unwrap_or_default(), *thread),
            Panel::Settings(v) => What::Settings(v.read(cx).pane_extension().unwrap_or_default().to_string()),
            Panel::Pinned(_) => What::Pinned,
            Panel::Machines(_) => What::Machines,
            Panel::Telemetry(_) => What::Telemetry,
            // dd-files: an artifact's page is kept as Swift's artifact (artifact.rs)
            Panel::Page(v) => What::Page(self.artifact_content(v).unwrap_or_else(|| v.read(cx).content())),
            Panel::Inbox => What::Inbox,
            Panel::NeedsYou => What::NeedsYou,
            Panel::Side(s) => What::Side(s.thread.clone(), s.root.clone()),
            Panel::Terminal(v, came) => {
                let spec = terminals::panel_spec(v, cx);
                // as the layout had it (the Mac app's session too) while it's on the same terminal
                if let Some(c) = came.as_ref().filter(|c| c.get("pane").and_then(Value::as_object) == spec.as_ref()) {
                    return Some(c.clone());
                }
                What::Terminal(spec)
            }
            Panel::Kept(c) => return Some(c.clone()),
            // VEL-181: never kept (what's typed in it stays in memory): the next launch's panel there asks what goes in it
            Panel::Card(task_panels::Card::Form(_)) => return None,
            Panel::Card(c) => return Some(c.content(cx)),
        };
        let mut c = kept::content(&what)?;
        // who opened it, its state and a workflow's instructions, while it's on what its layout gave it
        if let Some(spec) = self.panel_spec(&key, &what) {
            c.insert("pane".into(), Value::Object(spec.clone()));
        }
        // VEL-103: a panel opened for an agent's pane keeps its spec, so saving the layout to core keeps the agent's pane
        // (layout_bridge's spec says it again while the panel still shows the same); only while saving to core is on, and
        // only while it does show the same (MB-1065: a kept agent's thread panel moved to another thread isn't theirs)
        if crate::layout_bridge::save_on()
            && !c.contains_key("pane")
            && c.get("kind").and_then(Value::as_str) != Some("pane")
            && let Some(spec) = self.arranged_spec(&key, cx)
            && crate::layout_bridge::covers(&spec, &crate::layout_bridge::spec(Some(&c)))
        {
            c.insert("pane".into(), Value::Object(spec));
        }
        Some(c)
    }

    /// VEL-142: the thread the panel `key` was kept on and hasn't opened yet (`Panels::reopen`).
    fn reopening(&self, key: &str) -> Option<String> {
        self.panels.reopen.as_ref().filter(|(k, _)| k == key).map(|(_, t)| t.clone())
    }

    /// VEL-142: the kept thread waiting to reopen is let go once its panel shows a thread (it opened, or you put one
    /// there) or isn't a thread panel any more.
    fn settle_reopen(&mut self) {
        let Some((key, _)) = &self.panels.reopen else { return };
        let waiting = match self.panels.held.get(key) {
            Some(Panel::Thread(None)) => self.current_thread().is_none(),
            Some(Panel::Thread(Some(slot))) => slot.thread.is_none(),
            _ => false,
        };
        if !waiting {
            self.panels.reopen = None;
        }
    }

    fn kept_node(&self, n: &TreeNode, cx: &gpui::App) -> SNode {
        match n {
            TreeNode::Leaf(t) => SNode::Leaf { panel: SPanel { id: self.panels.ids.get(&t.id).cloned().unwrap_or_default(), content: self.panel_content(t, cx) } },
            TreeNode::Split { axis, ratio, a, b } => SNode::Split {
                axis: if *axis == Axis::H { SAxis::H } else { SAxis::V },
                // a share to four places: what a person can drag to (f32 as f64 would write 0.6200000047683716)
                ratio: (f64::from(*ratio) * 10_000.).round() / 10_000.,
                first: Box::new(self.kept_node(a, cx)),
                second: Box::new(self.kept_node(b, cx)),
            },
        }
    }

    /// The window's panels as the Mac app keeps them: its tree (each panel with its id, given now if it has none yet), the
    /// focused panel, the saved layouts and the one in use.
    pub fn saved_panels(&mut self, cx: &gpui::App) -> Saved {
        for t in self.panels.tiles.leaves().iter().map(|t| t.id).collect::<Vec<_>>() {
            self.panels.ids.entry(t).or_insert_with(kept::new_id);
        }
        let tree = self.kept_node(&self.panels.tiles.root, cx);
        let focused = self.panels.ids.get(&self.panels.tiles.focused).cloned().unwrap_or_default();
        Saved { tree, focused, layouts: self.panels.layouts.clone(), current: self.panels.current, sides: self.kept_sides() }
    }

    /// Writes the panels where they're kept if they've changed since they were last (each change, as Swift's persist(),
    /// on the window's 500 ms tick; not while something's dragged, so a divider is written once, where it's let go).
    /// VEL-103: and, with saving to core switched on (layout_bridge's `CORE_SAVE`, on), saves them to core as this
    /// device's layout once they've settled (`CORE_SETTLE`, Swift's LayoutSync), trying again while the board doesn't
    /// take it yet. What an agent opens still opens beside (VEL-85): core's layout isn't followed here. VEL-142: nothing
    /// goes to core while a link is still opening (the thread the window's panel was kept on, its channel's threads
    /// loading), so a launch's save never has that panel empty before it's had its chance to open.
    pub fn keep_panels(&mut self, cx: &gpui::App) {
        self.settle_reopen();
        if self.panels.store == Store::None || cx.has_active_drag() {
            return;
        }
        let saved = self.saved_panels(cx);
        let bytes = saved.bytes();
        if bytes != self.panels.kept {
            self.panels.store.write(&bytes);
            self.panels.kept = bytes;
        }
        if !crate::layout_bridge::save_on() || self.pending_link.is_some() {
            return;
        }
        let node = crate::layout_bridge::node(&saved.tree);
        if self.panels.core_sent.as_ref() == Some(&node) {
            self.panels.core_due = None;
            return;
        }
        match self.panels.core_due.take() {
            Some((due, at)) if due == node && at.elapsed() >= CORE_SETTLE => {
                if self.board.borrow_mut().save_layout(node.clone()) {
                    let out = crate::layout_bridge::left_out(&saved.tree);
                    if !out.is_empty() {
                        eprintln!("pointman-next: panels saved to core without {out:?}: core's layout can't hold them (they stay here)");
                    }
                    self.panels.core_sent = Some(node);
                } else {
                    self.panels.core_due = Some((due, at));
                }
            }
            Some((due, at)) if due == node => self.panels.core_due = Some((due, at)),
            _ => self.panels.core_due = Some((node, std::time::Instant::now())),
        }
    }

    /// As the window opens: the panels as they were kept (the last launch's, Next's or the Mac app's), and kept there from
    /// now on.
    pub fn restore_panels(&mut self, store: Store, window: &mut Window, cx: &mut Context<Self>) {
        let saved = store.read().and_then(|b| Saved::read(&b));
        self.machines_seen_at = store.seen_at();
        self.sidebar_kept = store.sidebar_items();
        // your keys as core last gave them here, in force from the first key until core says (VEL-108); main installs
        // the menus with them next
        self.keys_kept = store.your_keys();
        if let Some(kept) = self.keys_kept.clone() {
            self.board.borrow_mut().start_with_keys(kept);
            let mine = self.board.borrow().your_keys();
            self.keys.adopt(&mine);
        }
        self.panels.store = store;
        self.refresh_rows();
        let Some(saved) = saved else { return };
        self.panels.layouts = saved.layouts.clone();
        self.panels.current = saved.current;
        self.panels.sides = saved.sides.clone();
        self.show_tree(&saved.tree, &saved.focused, None, window, cx);
        self.adopt_kept(&saved.tree, cx);
        if let Some(sides) = &saved.sides {
            self.open_kept_sides(sides, window, cx);
        }
        self.panels.kept = self.saved_panels(cx).bytes();
        // the keys where they were left, in the focused panel (Panels.swift keeps it), once the window has taken its own
        // focus as it opens (main.rs); nothing kept leaves them in the sidebar
        cx.defer_in(window, |r, window, cx| r.enter_panel(false, window, cx));
    }

    /// ⌃1–9: a saved layout. Its panels come back as they were saved, the focus on its first thread panel; a panel saved
    /// empty (Chat's one) keeps the thread you were on.
    pub fn use_layout(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(layout) = self.panels.layouts.get(i).cloned() else { return false };
        let leaves = layout.tree.leaves();
        let focused = leaves
            .iter()
            .find(|p| p.content.as_ref().and_then(|c| c.get("kind")).and_then(Value::as_str) == Some("thread"))
            .or(leaves.first())
            .map(|p| p.id.clone())
            .unwrap_or_default();
        let was = self.current_thread();
        self.panels.current = Some(i);
        self.show_tree(&layout.tree, &focused, was, window, cx);
        self.enter_panel(false, window, cx);
        true
    }

    /// ⇧⌘S: the window as it is, under `name`, in the next free slot or (`replacing`) over one; it's the one in use.
    pub fn save_layout(&mut self, name: &str, replacing: Option<usize>, cx: &gpui::App) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let layout = SavedLayout { id: kept::new_id(), name: name.to_string(), tree: self.saved_panels(cx).tree };
        match replacing.filter(|i| *i < self.panels.layouts.len()) {
            Some(i) => {
                self.panels.layouts[i] = layout;
                self.panels.current = Some(i);
            }
            None if self.panels.layouts.len() < kept::MOST_LAYOUTS => {
                self.panels.layouts.push(layout);
                self.panels.current = Some(self.panels.layouts.len() - 1);
            }
            None => return false,
        }
        true
    }

    /// A saved layout deleted (the last one stays).
    pub fn delete_layout(&mut self, i: usize) -> bool {
        if i >= self.panels.layouts.len() || self.panels.layouts.len() < 2 {
            return false;
        }
        self.panels.layouts.remove(i);
        self.panels.current = match self.panels.current {
            Some(c) if c == i => None,
            Some(c) if c > i => Some(c - 1),
            c => c,
        };
        true
    }

    /// The window has drifted from the saved layout it's on (an amber dot on its name): Swift's `edited`, by shape.
    pub fn layout_edited(&mut self, cx: &gpui::App) -> bool {
        let Some(c) = self.panels.current.and_then(|c| self.panels.layouts.get(c)).map(|l| l.tree.shape()) else { return false };
        c != self.saved_panels(cx).tree.shape()
    }

    /// Puts `tree` in the window in place of its panels: each panel made fresh for what it holds, keeping its id, the focus
    /// on `focused`'s. The focused thread panel (else the first) takes the window's own posts and reply box and opens its
    /// thread; `was`, the thread you were on, goes into the focused panel if it was saved empty.
    fn show_tree(&mut self, tree: &SNode, focused: &str, was: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let focused_is_open = tree.leaves().iter().find(|p| p.id == focused).map(|p| kept::what(p.content.as_ref()));
        let fill = match (&was, &focused_is_open) {
            (Some(t), Some(What::Empty | What::Thread(None))) => Some(t.clone()),
            _ => None,
        };
        // the thread panel that takes the window's views
        let whats: Vec<(String, What)> = tree.leaves().iter().map(|p| (p.id.clone(), kept::what(p.content.as_ref()))).collect();
        let active_id = whats
            .iter()
            .find(|(id, w)| id == focused && (matches!(w, What::Thread(_)) || fill.is_some()))
            .or_else(|| whats.iter().find(|(_, w)| matches!(w, What::Thread(_))))
            .map(|(id, _)| id.clone());
        // the Inbox and Needs you panels' own state goes with them: the new panels' keys start again from panel:1
        let lists: Vec<String> =
            self.panels.held.iter().filter(|(_, p)| matches!(p, Panel::Inbox | Panel::NeedsYou)).map(|(k, _)| k.clone()).collect();
        for k in lists {
            self.drop_list_panel(&k);
        }
        let mut panels = Panels::new();
        panels.tiles = Tiles::new();
        panels.held.clear();
        panels.active = None;
        panels.next = 0;
        let (store, kept_bytes) = (std::mem::take(&mut self.panels.store), std::mem::take(&mut self.panels.kept));
        panels.layouts = std::mem::take(&mut self.panels.layouts);
        panels.current = self.panels.current;
        panels.sides = self.panels.sides.take();
        panels.hidden = std::mem::take(&mut self.panels.hidden);
        panels.store = store;
        panels.kept = kept_bytes;
        let mut tile = 0;
        let mut focus = None;
        let mut active_thread = None;
        let root = self.kept_tree(tree, focused, &fill, active_id.as_deref(), &mut panels, &mut tile, &mut focus, &mut active_thread, window, cx);
        panels.tiles = Tiles::from_root(root, focus);
        self.panels = panels;
        // the active panel's thread in the window's own views (none: they're emptied)
        match active_thread.flatten() {
            Some(t) => {
                if !self.open_thread_found(&t) {
                    if let Some(n) = kept::thread_number(&t) {
                        self.pending_link = Some((format!("pointman://channel/{n}"), std::time::Instant::now()));
                        // VEL-142: kept in what's saved while it opens, and if it doesn't come in time
                        self.panels.reopen = self.panels.active.clone().map(|k| (k, t.clone()));
                        self.panels.reopen_in = Some(self.place.clone());
                    }
                }
                self.open_unasked(); // the panels coming back aren't an open: no mark unless something's new
            }
            None if self.panels.active.is_some() => {
                self.item_ix = None;
                self.posts.clear();
                self.post_ix = None;
                self.post_list.reset(0);
            }
            None => {}
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn kept_tree(
        &mut self,
        n: &SNode,
        focused: &str,
        fill: &Option<String>,
        active: Option<&str>,
        panels: &mut Panels,
        tile: &mut TileId,
        focus: &mut Option<TileId>,
        active_thread: &mut Option<Option<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TreeNode {
        match n {
            SNode::Split { axis, ratio, first, second } => TreeNode::Split {
                axis: if *axis == SAxis::H { Axis::H } else { Axis::V },
                ratio: (*ratio as f32).clamp(0.15, 0.85),
                a: Box::new(self.kept_tree(first, focused, fill, active, panels, tile, focus, active_thread, window, cx)),
                b: Box::new(self.kept_tree(second, focused, fill, active, panels, tile, focus, active_thread, window, cx)),
            },
            SNode::Leaf { panel } => {
                *tile += 1;
                let id = *tile;
                panels.ids.insert(id, panel.id.clone());
                if panel.id == focused {
                    *focus = Some(id);
                }
                let mut what = kept::what(panel.content.as_ref());
                // a thread or Project panel's spec, kept with what it was on (a thread filled in below isn't)
                if let (What::Thread(_) | What::Project(_), Some(pane)) =
                    (&what, panel.content.as_ref().and_then(|c| c.get("pane")).and_then(Value::as_object))
                {
                    panels.specs.insert(format!("panel:{}", panels.next + 1), (what.clone(), pane.clone()));
                }
                if panel.id == focused && fill.is_some() {
                    what = What::Thread(fill.clone());
                }
                panels.next += 1;
                let key = format!("panel:{}", panels.next);
                let made = match &what {
                    What::Empty => None,
                    What::Thread(t) if active == Some(panel.id.as_str()) => {
                        *active_thread = Some(t.clone());
                        panels.active = Some(key.clone());
                        Some(Panel::Thread(None))
                    }
                    What::Thread(t) => Some(Panel::Thread(Some(self.kept_slot(t.clone(), window, cx)))),
                    What::Project(p) => {
                        let made = self.make_panel(Kind::Project, window, cx);
                        if let (Some(Panel::Project(v)), Some(p)) = (&made, p) {
                            v.update(cx, |v, cx| v.open_project(p, cx));
                            if v.read(cx).open_key().is_none() {
                                // its board hasn't loaded yet: it opens when it has (sync_board)
                                panels.wants.insert(key.clone(), p.clone());
                            }
                        }
                        made
                    }
                    // dd-tasks (VEL-104): a Project panel on the Roadmap
                    What::Roadmap => {
                        let made = self.make_panel(Kind::Project, window, cx);
                        if let Some(Panel::Project(v)) = &made {
                            v.update(cx, |v, cx| v.open_roadmap(cx));
                        }
                        made
                    }
                    What::Workflows => self.make_panel(Kind::Workflows, window, cx),
                    What::Extensions(listing) => {
                        let made = self.make_panel(Kind::Extensions, window, cx);
                        if let (Some(Panel::Extensions(v)), Some(l)) = (&made, listing) {
                            v.update(cx, |v, cx| v.open_listing(l, cx));
                        }
                        made
                    }
                    What::Pinned => self.make_panel(Kind::Pinned, window, cx),
                    What::Machines => self.make_panel(Kind::Machines, window, cx),
                    What::Telemetry => self.make_panel(Kind::Usage, window, cx),
                    What::Inbox => self.make_panel(Kind::Inbox, window, cx),
                    What::NeedsYou => self.make_panel(Kind::NeedsYou, window, cx),
                    What::Traces => Some(self.navigator_panel(true, window, cx)),
                    // VEL-208: one Today: a second kept one comes back empty
                    What::Today if self.today_tile().is_some() => None,
                    What::Today => self.make_panel(Kind::Today, window, cx),
                    What::Todos => self.make_panel(Kind::Todos, window, cx),
                    What::Trace(t) => Some(self.trace_panel(t.clone(), window, cx)),
                    What::Pane(spec, t) => Some(self.pane_panel(spec.clone(), *t, window, cx)),
                    What::Settings(e) => Some(self.settings_panel(e, cx)),
                    What::Rota(src) => Some(self.pane_panel(rota_spec(src.as_deref()), None, window, cx)),
                    What::Terminal(_) => self.terminal_panel(panel.content.clone(), window, cx),
                    What::Side(t, r) => Some(Panel::Side(self.make_side(t, r, window, cx))),
                    What::Page(c) if crate::page::panes_on() => self.page_panel(c, window, cx),
                    What::Page(c) => Some(Panel::Kept(c.clone())),
                    What::Kept(_) => self.kept_or_card(panel.content.clone(), window, cx),
                };
                let content = match made {
                    Some(p) => {
                        panels.held.insert(key.clone(), p);
                        Content::Host(key)
                    }
                    None => {
                        panels.pickers.insert(id, Picker::default());
                        Content::Empty
                    }
                };
                TreeNode::Leaf(Tile { id, content })
            }
        }
    }

    /// A thread panel's own posts and reply box, on `thread`, for a panel that isn't the window's.
    fn kept_slot(&mut self, thread: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Slot {
        let reply = next_reply::view(self.board.clone(), cx);
        Root::watch_reply(&reply, self.window_id, window, cx);
        let vim = self.settings.vim;
        reply.update(cx, |r, cx| r.set_vim(vim, cx));
        let posts_view = thread.as_ref().map(|t| {
            let v = cx.new(|cx| next_posts::ThreadView::new(self.board.clone(), t, cx));
            next_ui::a11y::add_screen_for(cx, self.window_id, &v);
            let root = cx.weak_entity();
            let thread = t.clone();
            let view = v.entity_id();
            v.update(cx, |v, _| {
                v.on_event(move |e, cx| match e {
                    next_posts::ctx::PostEvent::Open(link) => {
                        let _ = root.update(cx, |r, cx| r.open_link(&link, cx));
                    }
                    // dd-files: a file tile, in its panel, on this panel's thread (asset_links.rs); its own menu (file_menu.rs)
                    next_posts::ctx::PostEvent::OpenFile { file, version } => {
                        let thread = thread.clone();
                        let _ = root.update(cx, |r, cx| r.open_post_file(&file, version, Some(thread), cx));
                    }
                    e @ next_posts::ctx::PostEvent::FileMenu { .. } => {
                        let _ = root.update(cx, |r, cx| {
                            r.press_wanted = Some(view);
                            r.file_menu_event(e, Some(thread.clone()), cx)
                        });
                    }
                    // dd-files (VEL-120): a file card's Retry (file_menu.rs)
                    next_posts::ctx::PostEvent::FileRetry { post, file } => {
                        let _ = root.update(cx, |r, cx| r.retry_file(&post, &file, cx));
                    }
                    // dd-files: a chart post's chart in its window (chart_window.rs)
                    next_posts::ctx::PostEvent::OpenChart { post, block } => {
                        let thread = thread.clone();
                        let _ = root.update(cx, |r, cx| r.open_chart_window(Some(thread), &post, &block, cx));
                    }
                    // VEL-181: an agent's form (form_panel.rs)
                    next_posts::ctx::PostEvent::Form(form) => {
                        let thread = thread.clone();
                        let _ = root.update(cx, |r, cx| r.want_form(form, Some(thread), cx));
                    }
                    // MB-1190: a command's card's Cancel or Try again (secret_form.rs)
                    next_posts::ctx::PostEvent::Command { post, act } => {
                        let thread = thread.clone();
                        let _ = root.update(cx, |r, cx| r.command_act(&post, act, Some(thread), cx));
                    }
                    // MB-1056: a sign-in card's Ask for a new link (writes.rs)
                    next_posts::ctx::PostEvent::AskNewLink { post, text } => {
                        let thread = thread.clone();
                        let _ = root.update(cx, |r, cx| r.ask_new_link(Some(thread), &post, &text, cx));
                    }
                    next_posts::ctx::PostEvent::Pressed => {
                        let _ = root.update(cx, |r, cx| {
                            r.press_wanted = Some(view);
                            cx.notify();
                        });
                    }
                    next_posts::ctx::PostEvent::OpenSide(post) => {
                        let thread = thread.clone();
                        let _ = root.update(cx, |r, cx| {
                            r.side_wanted = Some((thread, post, None));
                            cx.notify();
                        });
                    }
                    next_posts::ctx::PostEvent::React { post, emoji } => {
                        let _ = root.update(cx, |r, cx| r.react(&post, &emoji, cx));
                    }
                    // dd-posts: a decision's option (post_writes.rs)
                    next_posts::ctx::PostEvent::Answer { post, option } => {
                        let _ = root.update(cx, |r, cx| r.answer_ask(&post, option, cx));
                    }
                    next_posts::ctx::PostEvent::Decide { post, approve } => {
                        let _ = root.update(cx, |r, cx| r.decide_permission(&post, approve, cx));
                    }
                    // dd-chips (VEL-102): a secret's chip (secret_keys.rs)
                    next_posts::ctx::PostEvent::Secret { post, name, act } => {
                        let _ = root.update(cx, |r, cx| r.secret_event(&post, &name, act, cx));
                    }
                    // dd-calls (VEL-109): its thread's Call button, where the panel draws its own header; a call card's
                    // Join and Open (calls.rs)
                    next_posts::ctx::PostEvent::CallButton { at } => {
                        let _ = root.update(cx, |r, cx| r.call_button(Some(thread.clone()), at, cx));
                    }
                    next_posts::ctx::PostEvent::JoinCall { call } => {
                        let _ = root.update(cx, |r, cx| r.card_join(&call, cx));
                    }
                    next_posts::ctx::PostEvent::OpenCall { call } => {
                        let _ = root.update(cx, |r, cx| r.card_open(&call, cx));
                    }
                    // VEL-145: a run's Stop above the panel's reply box (thread_writes.rs)
                    next_posts::ctx::PostEvent::StopRun { thread, run } => {
                        let _ = root.update(cx, |r, cx| r.stop_run(&thread, &run, cx));
                    }
                    // VEL-145: a run row's terminal button: its agent's session, in a panel beside this one
                    next_posts::ctx::PostEvent::OpenSession { handle } => {
                        let _ = root.update(cx, |r, cx| r.want_session(&handle, cx));
                    }
                    // dd-posts: a post's menu, this panel taking the keys as a click on it does (post_menu.rs)
                    e @ (next_posts::ctx::PostEvent::Menu { .. } | next_posts::ctx::PostEvent::More { .. } | next_posts::ctx::PostEvent::Reactors { .. } | next_posts::ctx::PostEvent::Other { .. }) => {
                        let _ = root.update(cx, |r, cx| {
                            r.press_wanted = Some(view);
                            r.post_menu_event(e, Some(thread.clone()), None, cx)
                        });
                    }
                    _ => {}
                })
            });
            reply.update(cx, |r, cx| r.open_quiet(next_reply::Target::thread(t), cx));
            v
        });
        Slot { posts_thread: thread.clone(), reply_thread: thread.clone(), thread, posts_view, reply, post_ix: None }
    }

    /// A kept Project panel whose board has loaded since: it opens the project it was on.
    pub(super) fn open_wanted_projects(&mut self, cx: &mut Context<Self>) {
        if self.panels.wants.is_empty() {
            return;
        }
        let wants: Vec<(String, String)> = self.panels.wants.iter().map(|(k, p)| (k.clone(), p.clone())).collect();
        for (key, project) in wants {
            match self.panels.held.get(&key) {
                Some(Panel::Project(v)) => {
                    let v = v.clone();
                    // only while the panel still wants it: once another's picked there, it's that one's panel
                    v.update(cx, |v, cx| {
                        if v.wants() == Some(project.as_str()) {
                            v.open_project(&project, cx)
                        }
                    });
                    if v.read(cx).wants().is_none() {
                        self.panels.wants.remove(&key);
                    }
                }
                _ => {
                    self.panels.wants.remove(&key);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::{self, Place};
    use gpui::{Keystroke, TestAppContext, VisualTestContext};
    use next_theme::settings::Settings;

    fn open(cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext) {
        open_on(cx, next_board::fixture())
    }

    fn open_on(cx: &mut TestAppContext, board: next_board::SharedBoard) -> (Entity<Root>, &mut VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::default(), window, cx)
        });
        cx.update(|_, cx| next_ui::a11y::add_screen(cx, &root));
        root.update(cx, |r, _| {
            let channel = sidebar::channel_order(&r.rows).into_iter().next().expect("a channel");
            r.open_place(Place::Channel(channel));
            r.area = Area::Thread;
        });
        draw(cx);
        (root, cx)
    }

    /// The Inbox in the middle column, its first one open: a channel has no list (MB-821).
    fn inbox(root: &Entity<Root>, cx: &mut VisualTestContext) {
        root.update(cx, |r, _| {
            r.open_place(Place::Inbox);
            r.area = Area::Thread;
        });
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.items.len() >= 3 && r.item_ix == Some(0)), "its rows");
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    fn act(root: &Entity<Root>, cx: &mut VisualTestContext, id: &str) {
        cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        draw(cx);
    }

    fn thread(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.read_with(cx, |r, _| r.current_thread())
    }

    /// The dividers between panels (Swift's PanelDivider): dragged, the split shares the room as the pointer says, kept to
    /// the tiles' minimum, its share in a pill while it moves and gone after; the split inside moves on its own; a
    /// double-click evens every panel out.
    #[gpui::test]
    fn a_divider_drags_its_split_and_a_double_click_evens_them_out(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, point};
        let (root, cx) = open(cx);
        cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
        act(&root, cx, "panels.split_right");
        root.update(cx, |r, _| r.panels.pickers.clear());
        act(&root, cx, "panels.split_down");
        // panel 1 | (2 over 3): the root's divider is the first drawn, the one inside the second
        let rect = |cx: &mut VisualTestContext, id: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&id).copied()).unwrap_or_else(|| panic!("{id} drawn"));
        let ratio = |cx: &mut VisualTestContext, path: &[bool]| root.read_with(cx, |r, _| r.panels.tiles.ratio(path)).expect("a split there");
        let (outer, inner) = (rect(cx, A_DIVIDER0), rect(cx, A_DIVIDER0 + 1));
        assert!(outer.size.height > outer.size.width && inner.size.width > inner.size.height, "a column divider, then a row one");
        let whole = rect(cx, A_PANELS);
        let none = Modifiers::default();
        let press = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>| {
            cx.simulate_mouse_down(at, MouseButton::Left, none);
            cx.simulate_mouse_move(point(at.x + gpui::px(6.), at.y + gpui::px(6.)), Some(MouseButton::Left), none);
        };
        let to = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>| {
            cx.simulate_mouse_move(at, Some(MouseButton::Left), none);
            draw(cx);
        };
        // the root's divider to 70% of the panels' width: the pill says so while it's held
        let d = outer.center();
        press(cx, d);
        let x = |f: f32| whole.origin.x + whole.size.width * f;
        to(cx, point(x(0.7), d.y));
        let held = root.read_with(cx, |r, _| r.panels.dragging.clone());
        let (path, share) = held.expect("a divider held");
        assert!(path.is_empty() && (share - 0.7).abs() < 0.02, "the root's split at {share}");
        assert!((ratio(cx, &[]) - share).abs() < 1e-6);
        let w1 = rect(cx, panel_node(1, P_PANEL)).size.width;
        assert!((f32::from(w1) / f32::from(whole.size.width) - 0.7).abs() < 0.02, "the first panel follows: {w1:?} of {:?}", whole.size.width);
        // past the edge: kept to the minimum
        to(cx, point(whole.origin.x + gpui::px(2.), d.y));
        assert!((ratio(cx, &[]) - 0.15).abs() < 1e-6, "kept to 15%: {}", ratio(cx, &[]));
        to(cx, point(x(0.6), d.y));
        cx.simulate_mouse_up(point(x(0.6), d.y), MouseButton::Left, none);
        draw(cx);
        assert!((ratio(cx, &[]) - 0.6).abs() < 0.02, "left at 60%: {}", ratio(cx, &[]));
        assert!(root.read_with(cx, |r, _| r.panels.dragging.is_none()), "the pill goes with the drag");
        assert!((ratio(cx, &[true]) - 0.5).abs() < 1e-6, "the split inside didn't move");

        // the divider inside: its own split, by the second side's height
        let (inner, right) = (rect(cx, A_DIVIDER0 + 1), rect(cx, panel_node(2, P_PANEL)).union(&rect(cx, panel_node(3, P_PANEL))));
        press(cx, inner.center());
        to(cx, point(inner.center().x, right.origin.y + right.size.height * 0.25));
        cx.simulate_mouse_up(point(inner.center().x, right.origin.y + right.size.height * 0.25), MouseButton::Left, none);
        draw(cx);
        assert!((ratio(cx, &[true]) - 0.25).abs() < 0.03, "the inner split at {}", ratio(cx, &[true]));
        assert!((ratio(cx, &[]) - 0.6).abs() < 0.02, "the root's stayed");

        // a double-click on a divider: every panel an even share (1 | 2 over 3: a third, then half each)
        let c = rect(cx, A_DIVIDER0).center();
        cx.simulate_click(c, none);
        cx.simulate_event(gpui::MouseDownEvent { button: MouseButton::Left, position: c, modifiers: none, click_count: 2, first_mouse: false });
        cx.simulate_event(gpui::MouseUpEvent { button: MouseButton::Left, position: c, modifiers: none, click_count: 2 });
        draw(cx);
        assert!((ratio(cx, &[]) - 1. / 3.).abs() < 1e-6 && (ratio(cx, &[true]) - 0.5).abs() < 1e-6, "even: {} {}", ratio(cx, &[]), ratio(cx, &[true]));
    }

    /// A panel drags onto another (VEL-219): pressed on its bar (or, with no bar, the invisible strip at its top) and
    /// moved, it's lifted; over the other panel's right half that half shows where it lands; let go there, the two swap.
    #[gpui::test]
    fn a_panel_drags_by_its_bar_onto_another_with_the_bar_always_there(cx: &mut TestAppContext) {
        drag_by_bar(cx, PaneBar::Always);
    }

    #[gpui::test]
    fn a_panel_drags_by_its_bar_onto_another_with_the_bar_on_hover(cx: &mut TestAppContext) {
        drag_by_bar(cx, PaneBar::Hover);
    }

    #[gpui::test]
    fn a_panel_drags_by_the_strip_at_its_top_with_no_bar(cx: &mut TestAppContext) {
        drag_by_bar(cx, PaneBar::Hidden);
    }

    fn drag_by_bar(cx: &mut TestAppContext, bar: PaneBar) {
        use gpui::{Modifiers, MouseButton, point, px};
        let (root, cx) = open_on(cx, next_board::fixture_with(|f| f.look_config.bar = bar));
        cx.simulate_resize(gpui::size(px(1600.), px(900.)));
        root.update(cx, |r, _| r.open_item(0));
        draw(cx);
        act(&root, cx, "panels.split_right");
        let order = |cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.panels.tiles.leaves().iter().map(|t| t.id).collect::<Vec<_>>());
        let [one, two] = order(cx)[..] else { panic!("two panels") };
        let drawn = |cx: &mut VisualTestContext, id: TileId, part: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&panel_node(id, part)).copied());
        let lifted = |cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.panels.lifted.as_ref().map(|(t, _, _)| *t));
        let none = Modifiers::none();
        let panel = drawn(cx, one, P_PANEL).expect("panel 1");
        let at = if bar == PaneBar::Hidden {
            // no bar, and none shows with the pointer at the top; a press under the strip is the panel's own, no drag
            cx.simulate_mouse_move(point(panel.center().x, panel.top() + px(2.)), None, none);
            draw(cx);
            assert_eq!(drawn(cx, one, P_BAR), None, "no bar drawn");
            let under = point(panel.center().x, panel.top() + px(16.));
            cx.simulate_mouse_down(under, MouseButton::Left, none);
            cx.simulate_mouse_move(point(under.x + px(8.), under.y + px(8.)), Some(MouseButton::Left), none);
            draw(cx);
            assert_eq!(lifted(cx), None, "a press 10 pt under the strip doesn't lift it");
            cx.simulate_mouse_up(point(under.x + px(8.), under.y + px(8.)), MouseButton::Left, none);
            draw(cx);
            point(panel.left() + panel.size.width * 0.4, panel.top() + px(3.))
        } else {
            if bar == PaneBar::Hover {
                let band = drawn(cx, one, P_TOP).expect("its band");
                cx.simulate_mouse_move(point(band.center().x, band.top() + px(6.)), None, none);
                draw(cx);
            }
            let grip = drawn(cx, one, P_BAR).expect("panel 1's bar");
            point(grip.left() + grip.size.width * 0.4, grip.center().y)
        };
        cx.simulate_mouse_down(at, MouseButton::Left, none);
        cx.simulate_mouse_move(point(at.x + px(8.), at.y + px(8.)), Some(MouseButton::Left), none);
        draw(cx);
        assert_eq!(lifted(cx), Some(one), "{bar:?}: lifted");
        let target = drawn(cx, two, P_PANEL).expect("panel 2");
        let to = point(target.right() - px(20.), target.center().y);
        cx.simulate_mouse_move(to, Some(MouseButton::Left), none);
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.panels.drop_at), Some((two, Zone::Right)), "{bar:?}: over panel 2's right half");
        if bar == PaneBar::Hidden {
            assert_eq!(drawn(cx, one, P_BAR), None, "no bar drawn mid-drag");
        }
        cx.simulate_mouse_up(to, MouseButton::Left, none);
        draw(cx);
        assert_eq!(order(cx), vec![two, one], "{bar:?}: panel 1 lands right of panel 2");
        assert!(root.read_with(cx, |r, _| r.panels.lifted.is_none() && r.panels.drop_at.is_none()), "{bar:?}: nothing held after");
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let f = std::env::temp_dir().join(format!("next-panels-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&f);
        f
    }

    fn json(b: &[u8]) -> serde_json::Value {
        serde_json::from_slice(b).expect("json")
    }

    /// Each extension's pane is a panel of its own, as the Mac app keeps them (VEL-89): a kept `.pane` panel opens on the
    /// board's pane its spec is, named for it in its bar and the window's tree, and is kept again as Swift wrote it, with
    /// the pane's id beside.
    #[gpui::test]
    fn a_kept_pane_panel_opens_on_its_pane_and_is_kept_as_swift_keeps_it(cx: &mut TestAppContext) {
        let kept = serde_json::json!({
            "tree": {"split": {"axis": "h", "ratio": 0.5,
                "first": {"leaf": {"_0": {"id": "A1111111-1111-4111-8111-111111111111", "content": {"kind": "thread"}}}},
                "second": {"leaf": {"_0": {"id": "B2222222-2222-4222-8222-222222222222", "content": {"kind": "pane", "thread": 28818,
                    "pane": {"extension": "github", "open": "view", "target": {}}}}}}}},
            "focused": "A1111111-1111-4111-8111-111111111111",
            "layouts": [{"id": "C3333333-3333-4333-8333-333333333333", "name": "Chat",
                         "tree": {"leaf": {"_0": {"id": "D4444444-4444-4444-8444-444444444444"}}}}],
            "current": 0
        });
        let file = temp("pane-panel");
        std::fs::write(&file, serde_json::to_vec(&kept).unwrap()).unwrap();
        let (root, cx) = open(cx);
        let f = file.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        draw(cx);
        let window = root.read_with(cx, |r, _| r.window_id);
        root.read_with(cx, |r, cx| {
            let key = r.panels.tiles.leaves()[1].content.key().unwrap();
            match r.panels.held.get(&key) {
                Some(Panel::Pane(v, thread)) => {
                    assert_eq!(v.read(cx).shown_pane().and_then(|p| p.id.as_deref()), Some("pane_2"), "the board's GitHub pane");
                    assert_eq!(*thread, Some(28818));
                }
                _ => panic!("a pane panel, not kept as not in Next yet"),
            }
        });
        let named = cx.update(|_, cx| next_ui::a11y::nodes(cx, window).iter().any(|(_, n)| n.label() == Some("Panel: GitHub")));
        assert!(named, "the panel is named for its pane in the window's tree");
        let again = root.update(cx, |r, cx| r.saved_panels(cx).tree.leaves()[1].content.clone().map(serde_json::Value::Object));
        assert_eq!(again, Some(serde_json::json!({"kind": "pane", "thread": 28818,
            "pane": {"extension": "github", "open": "view", "target": {}, "id": "pane_2"}})), "kept as Swift wrote it, the pane's id beside");
        let _ = std::fs::remove_file(&file);
    }

    /// What goes here? lists, after its kinds, each pane the running extensions declare to be picked by hand (VEL-203; as
    /// PanelChooser lists extensions' menu panes), its extension dim beside it where its title doesn't say it: not the
    /// panes open now, nor one opened only for something (release's notes), nor one no node runs (clock's). Typing finds
    /// one, and ↩ puts it in the panel; picked again, the panel showing it takes the focus and the empty one goes.
    #[gpui::test]
    fn what_goes_here_lists_the_panes_extensions_declare_and_goes_to_one_already_open(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        act(&root, cx, "panels.split_right");
        root.read_with(cx, |r, _| {
            let rows = r.picker_rows("");
            let panes: Vec<(usize, String, Option<String>)> =
                rows.iter().filter(|r| matches!(r.kind, Kind::Pane(_))).map(|r| (r.n, r.title.to_string(), r.detail.as_ref().map(|d| d.to_string()))).collect();
            let want = vec![(ROWS.len() + 1, "Release".to_string(), None), (ROWS.len() + 2, "Issue queue".to_string(), Some("triage".to_string()))];
            assert_eq!(panes, want, "numbered on after the kinds; Release's name says its extension");
            assert_eq!(rows.len(), ROWS.len() + 2, "and nothing else: no row for each pane open now (Linear, GitHub, Demo cut)");
            assert_eq!(r.picker_rows("queue")[0].title.as_ref(), "Issue queue", "typing finds a pane by its name");
            assert!(r.picker_rows("triage").iter().any(|r| r.title.as_ref() == "Issue queue"), "or by its extension");
        });
        let key = |k: &str| Keystroke::parse(k).unwrap();
        let type_in = |root: &Entity<Root>, cx: &mut VisualTestContext, keys: &[&str]| {
            for k in keys {
                cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&key(k), window, cx)));
            }
            draw(cx);
        };
        type_in(&root, cx, &["i", "s", "s", "u", "e", "enter"]);
        let tile = root.read_with(cx, |r, cx| {
            match r.panels.focused_panel() {
                Some(Panel::Pane(v, None)) => {
                    let spec = v.read(cx).spec().expect("a spec");
                    assert_eq!((spec.get("extension"), spec.get("open")), (Some(&serde_json::json!("triage")), Some(&serde_json::json!("triage"))));
                    assert_eq!(spec.get("machine"), None, "core opens it where a node runs triage");
                    assert_eq!(v.read(cx).shown_pane().and_then(|p| p.id.as_deref()), Some("pane_7"), "the board's triage pane, on its own");
                }
                _ => panic!("a pane panel"),
            }
            r.panels.tiles.focused
        });
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 2);
        act(&root, cx, "panels.split_down");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 3);
        type_in(&root, cx, &["q", "u", "e", "u", "e", "enter"]);
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), 2, "the empty panel went");
            assert_eq!(r.panels.tiles.focused, tile, "and the panel showing it has the focus, no second one opened");
        });
    }

    /// EXT-213: a menu pane on two or more machines asks which first (online ones first, an offline one greyed with why),
    /// Esc going back to What goes here?; a machine picked opens it there (its spec names it) and is kept for next time;
    /// its bar names the machine, and a click there brings the list back to switch it in the same panel.
    #[gpui::test]
    fn a_pane_on_two_machines_asks_which_and_its_bar_switches_it(cx: &mut TestAppContext) {
        let mut f = next_board::FixtureBoard::new();
        let on = |m: &str| serde_json::json!({"node": {"id": format!("node_{m}")}, "machine": {"name": m}, "state": "running", "version": "0.6.0"});
        f.extensions.push(
            serde_json::from_value(serde_json::json!({"id": "screen", "name": "Screen", "state": "STATE_READY",
                "nodes": [on("nixos"), on("mac-m4"), on("jamess-macbook-air")],
                "panes": [{"id": "live", "title": "Screen", "opens": ["OPENS_MENU"]}]}))
            .unwrap(),
        );
        let (root, cx) = open_on(cx, std::rc::Rc::new(std::cell::RefCell::new(f)));
        let kept = std::env::temp_dir().join(format!("next-pane-machines-{}", std::process::id()));
        std::fs::create_dir_all(&kept).unwrap();
        let _ = std::fs::remove_file(kept.join("pane_machines.json"));
        root.update(cx, |r, _| r.panels.store = Store::File(kept.join("panels.json")));
        act(&root, cx, "panels.split_right");
        let key = |root: &Entity<Root>, cx: &mut VisualTestContext, k: &str| {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&Keystroke::parse(k).unwrap(), window, cx)));
            draw(cx);
        };
        let screen = root.read_with(cx, |r, _| r.picker_rows("screen").into_iter().find(|row| matches!(row.kind, Kind::Pane(_))).expect("its row").kind);
        let pick_screen = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| root.update(cx, |r, cx| assert!(r.pick(screen, window, cx))));
            draw(cx);
        };
        let listed = |cx: &mut VisualTestContext| {
            root.read_with(cx, |r, _| {
                let tile = r.panels.tiles.focused;
                let rows: Vec<(usize, String, Option<&str>)> = r.tile_rows(tile).into_iter().map(|row| (row.n, row.title.to_string(), row.why)).collect();
                (rows, r.panels.pickers.get(&tile).map(|p| p.at))
            })
        };
        pick_screen(cx);
        let (rows, at) = listed(cx);
        assert_eq!(rows, [(1, "mac-m4".to_string(), None), (2, "jamess-macbook-air".to_string(), None), (3, "nixos".to_string(), Some("offline"))]);
        assert_eq!(at, Some(0));
        key(&root, cx, "escape");
        assert_eq!(root.read_with(cx, |r, _| r.panels.pickers.get(&r.panels.tiles.focused).cloned()), Some(Picker::default()), "back to What goes here?");
        pick_screen(cx);
        key(&root, cx, "2");
        let spec_shown = |cx: &mut VisualTestContext| {
            root.read_with(cx, |r, cx| match r.panels.focused_panel() {
                Some(Panel::Pane(v, _)) => v.read(cx).spec().and_then(|s| s.get("machine").cloned()),
                _ => None,
            })
        };
        assert_eq!(spec_shown(cx), Some(Value::from("jamess-macbook-air")), "opened on the machine picked");
        let tile = root.read_with(cx, |r, _| r.panels.tiles.focused);
        let count = root.read_with(cx, |r, _| r.panels.count());
        assert_eq!(root.read_with(cx, |r, _| r.panels.store.pane_machine("screen")), Some("jamess-macbook-air".into()), "kept for next time");
        let bar = root.read_with(cx, |r, cx| r.pane_switch(tile, cx)).expect("its bar names its machine");
        assert!(bar.starts_with("jamess-macbook-air"), "{bar}");
        // its bar's machine: the list again in the same panel, on the machine it shows; Esc puts it back as it was
        cx.update(|window, cx| root.update(cx, |r, cx| assert!(r.switch_pane_machine(tile, window, cx))));
        draw(cx);
        assert_eq!(listed(cx).1, Some(1));
        key(&root, cx, "escape");
        assert_eq!(spec_shown(cx), Some(Value::from("jamess-macbook-air")));
        cx.update(|window, cx| root.update(cx, |r, cx| assert!(r.switch_pane_machine(tile, window, cx))));
        draw(cx);
        key(&root, cx, "1");
        assert_eq!(spec_shown(cx), Some(Value::from("mac-m4")), "switched");
        assert_eq!(root.read_with(cx, |r, _| (r.panels.tiles.focused, r.panels.count())), (tile, count), "in the same panel");
        cx.update(|window, cx| root.update(cx, |r, cx| assert!(r.switch_pane_machine(tile, window, cx))));
        draw(cx);
        key(&root, cx, "2");
        // the next time, the list starts on the one picked last
        act(&root, cx, "panels.split_right");
        pick_screen(cx);
        assert_eq!(listed(cx).1, Some(1));
        let _ = std::fs::remove_dir_all(&kept);
    }

    /// VEL-213: a panel with settings has a gear in its bar (an extension's pane whose extension has a Settings page), one
    /// without has none. ⌘I with it focused opens the page beside it, the one there is after that; with the bar hidden
    /// the gear isn't drawn and ⌘I still opens it.
    #[gpui::test]
    fn a_panel_with_settings_has_a_gear_and_cmd_i_opens_them(cx: &mut TestAppContext) {
        let mut f = next_board::FixtureBoard::new();
        f.extensions.push(
            serde_json::from_value(serde_json::json!({
                "id": "ambient", "name": "Ambient", "state": "STATE_READY",
                "settings": {"type": "object", "properties": {"movie": {"type": "string"}}},
                "settingsPage": {"title": "Ambient", "keys": ["app.panes.blur", "movie"]}
            }))
            .unwrap(),
        );
        let (root, cx) = open_on(cx, std::rc::Rc::new(std::cell::RefCell::new(f)));
        let spec = serde_json::json!({"extension": "ambient", "open": "player", "target": {}}).as_object().unwrap().clone();
        let pane = root.update_in(cx, |r, window, cx| r.open_pane_panel(&spec, None, window, cx)).expect("its panel");
        draw(cx);
        let thread = root.read_with(cx, |r, _| r.panels.tiles.leaves().iter().map(|l| l.id).find(|t| *t != pane)).expect("the thread's");
        let drawn = |cx: &mut VisualTestContext, id: TileId| root.read_with(cx, |r, _| r.rects.borrow().contains_key(&panel_node(id, P_GEAR)));
        assert!(drawn(cx, pane), "the pane's gear");
        assert!(!drawn(cx, thread), "a thread has no settings: no gear");
        let settings = |cx: &mut VisualTestContext| {
            root.read_with(cx, |r, cx| {
                let n = r.panels.held.values().filter(|p| matches!(p, Panel::Settings(_))).count();
                let focused = matches!(r.panels.focused_panel(), Some(Panel::Settings(v)) if v.read(cx).pane_extension() == Some("ambient"));
                (n, focused, r.panels.count())
            })
        };
        root.update(cx, |r, _| r.panels.tiles.focus(pane));
        act(&root, cx, "project.settings");
        assert_eq!(settings(cx), (1, true, 3), "its extension's page beside it, focused");
        root.update(cx, |r, _| r.panels.tiles.focus(pane));
        act(&root, cx, "project.settings");
        assert_eq!(settings(cx), (1, true, 3), "again: the one there is");
        root.update(cx, |r, _| {
            r.look.bar = next_board::PaneBar::Hidden;
            r.rects.borrow_mut().clear();
            r.panels.tiles.focus(pane);
        });
        draw(cx);
        assert!(!drawn(cx, pane), "no bar: no gear");
        act(&root, cx, "project.settings");
        assert_eq!(settings(cx), (1, true, 3), "⌘I still opens it");
    }

    /// EXT-182: an installed extension that declares a page in Settings has a row in What goes here? for it, though no
    /// node runs it (Next draws it): ↩ puts Settings' own view of that one page in the panel, with the keys, named for
    /// the page and kept as Next's; picked again, the panel showing it takes the focus and the empty one goes.
    #[gpui::test]
    fn an_extensions_settings_page_is_a_pane_of_its_own(cx: &mut TestAppContext) {
        let mut f = next_board::FixtureBoard::new();
        f.extensions.push(
            serde_json::from_value(serde_json::json!({
                "id": "ambient", "name": "Ambient", "state": "STATE_READY",
                "settings": {"type": "object", "properties": {"movie": {"type": "string"}}},
                "settingsPage": {"title": "Ambient", "keys": ["app.panes.blur", "movie"]}
            }))
            .unwrap(),
        );
        let fx = std::rc::Rc::new(std::cell::RefCell::new(f));
        let (root, cx) = open_on(cx, fx.clone());
        act(&root, cx, "panels.split_right");
        root.read_with(cx, |r, _| {
            let rows = r.picker_rows("ambient");
            assert_eq!(rows.first().map(|r| (r.title.to_string(), matches!(r.kind, Kind::Pane(_)), r.detail.clone())), Some(("Ambient".into(), true, None)));
        });
        for k in ["a", "m", "b", "i", "e", "n", "t", "enter"] {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&Keystroke::parse(k).unwrap(), window, cx)));
        }
        draw(cx);
        let (tile, view) = root.read_with(cx, |r, cx| match r.panels.focused_panel() {
            Some(Panel::Settings(v)) => {
                assert_eq!(v.read(cx).pane_extension(), Some("ambient"));
                let ids: Vec<_> = v.read(cx).rows().iter().filter_map(|r| r.id.clone()).collect();
                assert_eq!(ids, ["ext.ambient.app.panes.blur", "ext.ambient.movie"], "its page's rows in Settings");
                (r.panels.tiles.focused, v.clone())
            }
            _ => panic!("ambient's Settings page in a panel"),
        });
        cx.update(|window, cx| assert!(view.focus_handle(cx).is_focused(window), "the panel has the keys"));
        let window = root.read_with(cx, |r, _| r.window_id);
        let named = cx.update(|_, cx| next_ui::a11y::nodes(cx, window).iter().any(|(_, n)| n.label() == Some("Panel: Ambient")));
        assert!(named, "named for its page in the window's tree");
        let kept = root.update(cx, |r, cx| r.saved_panels(cx).tree.leaves()[1].content.clone().map(serde_json::Value::Object));
        assert_eq!(kept, Some(serde_json::json!({"kind": "pane", "pane": {"kind": "next.settings", "extension": "ambient"}})));
        act(&root, cx, "panels.split_down");
        for k in ["a", "m", "b", "i", "e", "n", "t", "enter"] {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&Keystroke::parse(k).unwrap(), window, cx)));
        }
        draw(cx);
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), 2, "the empty panel went");
            assert_eq!(r.panels.tiles.focused, tile, "and the one showing it has the focus");
        });
    }

    /// VEL-212: one Traces row in What goes here?, not the trace extension's Live traces and Trace beside it: it opens on
    /// Live, and keys.toml's `view.next_trace_view` (or its switch) moves it to the shown channel's trace, then every
    /// trace, then Live again, in the same panel. MB-1007: all three are core's, even where a node still runs Trace.
    #[gpui::test]
    fn one_traces_row_opens_on_live_and_its_key_switches_views(cx: &mut TestAppContext) {
        let mut f = next_board::FixtureBoard::new();
        f.extensions.push(
            serde_json::from_value(serde_json::json!({
                "id": "trace", "name": "Trace", "state": "STATE_READY", "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE",
                "nodes": [{"node": {"id": "node_1"}, "machine": {"id": "machine_1", "name": "mac-m4"}, "state": "running"}],
                "panes": [{"id": "trace", "title": "Trace", "opens": ["OPENS_MENU"]}, {"id": "live", "title": "Live traces", "opens": ["OPENS_MENU"]}]
            }))
            .unwrap(),
        );
        let (root, cx) = open_on(cx, std::rc::Rc::new(std::cell::RefCell::new(f)));
        act(&root, cx, "panels.split_right");
        root.read_with(cx, |r, _| {
            let rows: Vec<String> = r.picker_rows("trace").iter().map(|r| r.title.to_string()).collect();
            assert_eq!(rows, ["Traces"], "one row, no Live traces or Trace");
        });
        cx.update(|window, cx| root.update(cx, |r, cx| assert!(r.pick(Kind::Traces, window, cx))));
        draw(cx);
        let (key, channel) = root.read_with(cx, |r, _| (r.panels.focused_key().unwrap(), r.shown_thread()));
        assert!(channel.is_some(), "a channel is shown");
        #[derive(Debug, PartialEq)]
        enum Shows {
            Live,
            Trace(String),
            All,
        }
        let shows = |root: &Entity<Root>, cx: &mut VisualTestContext| {
            root.read_with(cx, |r, cx| match r.panels.held.get(&key) {
                Some(Panel::Traces(v)) if v.read(cx).live_only() => Shows::Live,
                Some(Panel::Traces(_)) => Shows::All,
                Some(Panel::Trace(_, t)) => Shows::Trace(t.clone()),
                _ => panic!("a Traces panel"),
            })
        };
        assert_eq!(shows(&root, cx), Shows::Live, "opens on Live");
        act(&root, cx, "view.next_trace_view");
        assert_eq!(shows(&root, cx), Shows::Trace(channel.clone().unwrap()), "the channel's trace");
        act(&root, cx, "view.next_trace_view");
        assert_eq!(shows(&root, cx), Shows::All, "every trace");
        act(&root, cx, "view.next_trace_view");
        assert_eq!(shows(&root, cx), Shows::Live, "and round to Live");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 2, "all in the one panel");
        // a saved layout's Trace pane, from before, comes back as core's
        let old = serde_json::json!({"extension": "trace", "open": "trace", "target": {"channel": 28818}}).as_object().cloned().unwrap();
        cx.update(|window, cx| root.update(cx, |r, cx| assert!(matches!(r.pane_panel(old, None, window, cx), Panel::Trace(_, t) if t == "ch_28818"))));
    }

    /// The row the keys are on stays in sight as ↓ and ↑ walk What goes here? in a panel too short for all its rows (the
    /// kinds and a row per pane), as KeyPicker's list scrolls (VEL-89; James moves by keys alone).
    #[gpui::test]
    fn the_pickers_row_with_the_keys_stays_in_sight_in_a_short_panel(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        // a quarter of the column: room for the title, the field and a few rows, not all of them (an eighth leaves no row
        // under the title and the field, in KeyPicker too)
        for _ in 0..2 {
            act(&root, cx, "panels.split_down");
        }
        let tile = root.read_with(cx, |r, _| r.panels.tiles.focused);
        let key = |k: &str| Keystroke::parse(k).unwrap();
        let in_sight = |root: &Entity<Root>, cx: &mut VisualTestContext, at: usize| {
            root.read_with(cx, |r, _| {
                let row = r.rects.borrow().get(&panel_node(tile, P_ROW0 + at as u64)).copied().expect("the row is drawn");
                let view = r.panels.picker_scrolls.borrow().get(&tile).map(|s| s.bounds()).expect("the picker scrolls");
                assert!(view.size.height < gpui::px(600.), "a short panel: {view:?}");
                assert!(view.size.height >= row.size.height, "room for a row under the field: {view:?}");
                row.top() >= view.top() && row.bottom() <= view.bottom()
            })
        };
        let field = |root: &Entity<Root>, cx: &mut VisualTestContext| {
            root.read_with(cx, |r, _| r.rects.borrow().get(&panel_node(tile, P_FIELD)).copied().expect("the field is drawn"))
        };
        let top = field(&root, cx);
        let rows = root.read_with(cx, |r, _| r.picker_rows("").len());
        assert_eq!(rows, ROWS.len() + 2);
        for at in 1..rows.min(P_ROWS as usize) {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&key("down"), window, cx)));
            draw(cx);
            assert_eq!(root.read_with(cx, |r, _| r.panels.pickers.get(&tile).map(|p| p.at)), Some(at));
            assert!(in_sight(&root, cx, at), "↓ to row {}: in sight", at + 1);
        }
        // at the last row the title and the field are where they were, above the rows that scrolled (KeyPicker's field
        // sits outside its ScrollView): what's typed stays in sight
        let view = root.read_with(cx, |r, _| r.panels.picker_scrolls.borrow().get(&tile).map(|s| s.bounds()).expect("the picker scrolls"));
        assert_eq!(field(&root, cx), top, "the field stays put as the rows scroll");
        assert!(top.bottom() <= view.top(), "the field is above the rows' scroll, not in it: {top:?} {view:?}");
        for at in (0..rows.min(P_ROWS as usize) - 1).rev() {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&key("up"), window, cx)));
            draw(cx);
            assert!(in_sight(&root, cx, at), "↑ to row {}: in sight", at + 1);
        }
    }

    /// A number picks its row only while nothing's typed (KeyPicker.pickNumber); after a letter it's part of what's typed,
    /// as the rows' numbers are gone by then: t then 4 finds "t4" and opens nothing, where it opened the 4th row found
    /// (Traces) while 4's badge sat on Terminal.
    #[gpui::test]
    fn a_number_typed_after_a_letter_goes_into_what_is_typed(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        act(&root, cx, "panels.split_right");
        let tile = root.read_with(cx, |r, _| r.panels.tiles.focused);
        let key = |k: &str| Keystroke::parse(k).unwrap();
        let press = |root: &Entity<Root>, cx: &mut VisualTestContext, k: &str| {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&key(k), window, cx)));
            draw(cx);
        };
        root.read_with(cx, |r, _| {
            let found = r.picker_rows("t");
            assert!(found.len() >= 4 && found[3].n != 4, "the 4th row found for t isn't row 4: {:?}", found.iter().map(|r| r.n).collect::<Vec<_>>());
        });
        for k in ["t", "4"] {
            press(&root, cx, k);
        }
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.pickers.get(&tile).map(|p| p.query.as_str()), Some("t4"), "the 4 is typed");
            assert_eq!(r.panels.key_of(tile), None, "and the panel still asks What goes here?");
            assert_eq!(r.panels.count(), 2);
        });
        // with nothing typed again, a number picks its row
        for k in ["backspace", "backspace", "1"] {
            press(&root, cx, k);
        }
        root.read_with(cx, |r, _| assert!(matches!(r.panels.focused_panel(), Some(Panel::Thread(_))), "1 picks Thread"));
    }

    /// An agent's pane (open_pane: a layout's spec) opens in a panel of its own beside the thread it came from, as Swift's
    /// Panels.openPane: once, however often it's asked; the board asked to open it, and the panel on it when it's listed.
    /// close_pane closes that panel.
    #[gpui::test]
    fn an_agents_pane_opens_beside_its_thread_once_and_close_pane_closes_it(cx: &mut TestAppContext) {
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (root, cx) = open_on(cx, fx.clone());
        let thread = thread(&root, cx).expect("a thread open");
        let spec = serde_json::json!({"extension": "screen", "open": "live", "target": {}, "opened_by": "board"}).as_object().cloned().unwrap();
        let first = cx.update(|window, cx| root.update(cx, |r, cx| r.open_pane_panel(&spec, Some(&thread), window, cx)));
        draw(cx);
        let tile = first.expect("a panel for it");
        root.read_with(cx, |r, cx| {
            assert_eq!(r.panels.count(), 2, "beside the thread's panel");
            assert_eq!(r.panels.tiles.focused, tile, "with the focus");
            match r.panels.focused_panel() {
                Some(Panel::Pane(v, of)) => {
                    assert_eq!(v.read(cx).shown_pane().and_then(|p| p.id.as_deref()), Some("pane_101"), "on the pane the board opened");
                    assert_eq!(*of, kept::thread_number(&thread));
                }
                _ => panic!("a pane panel"),
            }
        });
        assert_eq!(fx.borrow().panes_asked.len(), 1, "the board asked once");
        let again = cx.update(|window, cx| root.update(cx, |r, cx| r.open_pane_panel(&spec, Some(&thread), window, cx)));
        draw(cx);
        assert_eq!(again, Some(tile), "the panel already showing it takes the focus");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 2);
        assert_eq!(fx.borrow().panes_asked.len(), 1, "and nothing more is asked");
        let none = cx.update(|window, cx| root.update(cx, |r, cx| r.open_pane_panel(&serde_json::Map::new(), Some(&thread), window, cx)));
        assert_eq!(none, None, "a spec with no extension is no pane");
        let closed = cx.update(|window, cx| root.update(cx, |r, cx| r.close_pane_panels("pane_101", window, cx)));
        draw(cx);
        assert_eq!(closed, 1);
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), 1);
            assert!(matches!(r.panels.focused_panel(), Some(Panel::Thread(_))), "the thread's panel is left");
        });
    }

    /// The Mac app's window, as it kept it (written by its own types, before it was retired), opens in Next
    /// as it was: the same panels in the same places and sizes, each with its id, the focus on the same one, its terminal
    /// panel offering to open its shell again. Kept again with nothing changed, it's what Swift wrote, field for field; a divider dragged is
    /// written once it's let go, and a window opened from that has it.
    /// A thread panel's `pane` spec (who opened it, its state, a workflow's instructions) is kept as it came while the
    /// panel stays on its thread: the card shows from a kept window, Hide keeps them in the layout, Done drops only them,
    /// and the spec goes once the panel's on another thread.
    #[gpui::test]
    fn a_kept_panels_instructions_show_and_its_spec_is_kept_while_its_on_that_thread(cx: &mut TestAppContext) {
        let kept = serde_json::json!({
            "tree": {"split": {"axis": "h", "ratio": 0.5,
                "first": {"leaf": {"_0": {"id": "A1111111-1111-4111-8111-111111111111", "content": {"kind": "thread"}}}},
                "second": {"leaf": {"_0": {"id": "B2222222-2222-4222-8222-222222222222", "content": {"kind": "thread", "thread": 28818,
                    "pane": {"kind": "channel", "channel": "ch_28818", "opened_by": "board", "state": {"post": 3},
                             "instructions": "Ship what's green."}}}}}}},
            "focused": "B2222222-2222-4222-8222-222222222222",
            "layouts": [{"id": "C3333333-3333-4333-8333-333333333333", "name": "Chat",
                         "tree": {"leaf": {"_0": {"id": "D4444444-4444-4444-8444-444444444444"}}}}],
            "current": 0
        });
        let file = temp("instructions");
        std::fs::write(&file, serde_json::to_vec(&kept).unwrap()).unwrap();
        let (root, cx) = open(cx);
        let f = file.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        draw(cx);
        let right = root.read_with(cx, |r, _| r.panels.tiles.leaves()[1].id);
        let pane = |root: &Entity<Root>, cx: &mut VisualTestContext| {
            root.update(cx, |r, cx| {
                let s = r.saved_panels(cx);
                s.tree.leaves()[1].content.as_ref().and_then(|c| c.get("pane").cloned())
            })
        };
        root.update(cx, |r, cx| {
            let i = r.shown_instructions(right, cx).expect("the kept panel's instructions show");
            assert_eq!((i.text.as_str(), i.by.as_deref()), ("Ship what's green.", Some("board")));
            assert_eq!(json(&r.saved_panels(cx).bytes()), kept, "kept again as it came");
            assert!(r.instructions_hide(right, cx) && r.shown_instructions(right, cx).is_none());
            assert_eq!(json(&r.saved_panels(cx).bytes()), kept, "put away on this Mac only: the layout keeps them");
            assert!(r.instructions_done(right, cx));
        });
        assert_eq!(
            pane(&root, cx),
            Some(serde_json::json!({"kind": "channel", "channel": "ch_28818", "opened_by": "board", "state": {"post": 3}})),
            "Done drops only the instructions"
        );
        // on another thread, the panel's spec is the old thread's: it's left out
        root.update(cx, |r, cx| {
            let board = r.board.borrow();
            let other = board.channels().into_iter().map(|c| c.id).find(|c| c != "ch_28818").unwrap();
            drop(board);
            assert!(r.open_thread_found(&other), "another thread in the active panel");
            cx.notify();
        });
        draw(cx);
        assert_eq!(pane(&root, cx), None, "a spec goes with the thread it came on");
        std::fs::remove_file(file).ok();
    }

    /// One panel, the window's thread, with a workflow's instructions: the card is in the tree (the panels' nodes, which
    /// one panel has none of otherwise), by the Mac app's identifiers.
    #[gpui::test]
    fn one_thread_panel_with_instructions_has_the_card_in_the_tree(cx: &mut TestAppContext) {
        let kept = serde_json::json!({
            "tree": {"leaf": {"_0": {"id": "A1111111-1111-4111-8111-111111111111", "content": {"kind": "thread", "thread": 28818,
                "pane": {"kind": "channel", "channel": "ch_28818", "opened_by": "board", "instructions": "Ship what's green."}}}}},
            "focused": "A1111111-1111-4111-8111-111111111111",
            "layouts": [{"id": "C3333333-3333-4333-8333-333333333333", "name": "Chat",
                         "tree": {"leaf": {"_0": {"id": "D4444444-4444-4444-8444-444444444444"}}}}],
            "current": 0
        });
        let file = temp("instructions-one");
        std::fs::write(&file, serde_json::to_vec(&kept).unwrap()).unwrap();
        let (root, cx) = open(cx);
        let f = file.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        draw(cx);
        draw(cx);
        let idents: Vec<String> = cx.update(|window, cx| {
            next_ui::a11y::nodes(cx, window.window_handle().window_id()).into_iter().filter_map(|(_, n)| n.author_id().map(str::to_string)).collect()
        });
        for id in ["pane-instructions", "pane-instructions-text", "pane-instructions-done", "pane-instructions-hide"] {
            assert!(idents.iter().any(|i| i == id), "{id} in the tree: {idents:?}");
        }
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 1);
        std::fs::remove_file(file).ok();
    }

    #[gpui::test]
    fn a_window_the_mac_app_kept_opens_as_it_was_and_is_kept_in_its_shape(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, point};
        const SWIFT: &[u8] = include_bytes!("../tests/fixtures/swift_panels.json");
        let file = temp("swift");
        std::fs::write(&file, SWIFT).unwrap();
        let (root, cx) = open(cx);
        cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
        let f = file.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        draw(cx);
        cx.update(|window, cx| {
            let r = root.read(cx);
            assert_eq!(r.area, Area::Thread, "the keys where they were left, in the focused panel");
            assert!(r.panels.focused_view(cx).is_some_and(|h| h.is_focused(window)), "VEL's board has them");
        });
        root.update(cx, |r, cx| {
            assert_eq!(r.panels.count(), 5);
            let s = r.saved_panels(cx);
            assert_eq!(s.tree.shape(), "h62(thread,v40(v50(project,inbox),h30(terminal,·)))", "the same panels, places and sizes");
            assert_eq!(json(&s.bytes()), json(SWIFT), "kept again, it's what Swift wrote");
            assert_eq!(r.current_thread().as_deref(), Some("ch_28818"), "the thread panel has the window's views, on its thread");
            let inside: Vec<(String, String)> = r.panels.inside.values().map(|s| (s.thread.clone(), s.root.clone())).collect();
            assert_eq!(inside, [("ch_28818".to_string(), "post_42078".to_string())], "the side thread the Mac app left inside it, open again");
            assert_eq!(r.panels.keyed.len(), 1, "with the keys, as it had them");
            assert_eq!(r.panels.ids.get(&r.panels.tiles.focused).map(String::as_str), Some("22222222-2222-4222-8222-222222222222"));
            match r.panels.focused_panel() {
                Some(Panel::Project(v)) => assert_eq!(v.read(cx).open_key(), Some("VEL"), "the focused panel: VEL's board"),
                _ => panic!("the focused panel is the project's"),
            }
            let kinds: Vec<&str> = r
                .panels
                .tiles
                .leaves()
                .iter()
                .map(|t| match t.content.key().and_then(|k| r.panels.held.get(&k)) {
                    None => "empty",
                    Some(Panel::Thread(None)) => "thread",
                    Some(Panel::Project(_)) => "project",
                    Some(Panel::Workflows(_)) => "workflows",
                    Some(Panel::Terminal(_, Some(_))) => "terminal",
                    Some(Panel::Kept(_)) => "kept",
                    Some(_) => "other",
                })
                .collect();
            assert_eq!(kinds, ["thread", "project", "workflows", "terminal", "empty"]);
            #[cfg(target_os = "macos")]
            {
                let t = r.panels.tiles.leaves().iter().find_map(|t| match t.content.key().and_then(|k| r.panels.held.get(&k)) {
                    Some(Panel::Terminal(v, _)) => Some(v.clone()),
                    _ => None,
                });
                let rows = t.expect("the terminal panel").read(cx).rows();
                assert_eq!(rows.last().map(|r| r.title.as_str()), Some("Open ~/vel29 on mac-m4 again"), "its shell, from the layout");
            }
            assert_eq!(r.panels.layouts.len(), 2);
            assert_eq!(r.panels.current, Some(1));
        });
        assert_eq!(std::fs::read(&file).unwrap(), SWIFT, "nothing written while nothing changed");
        cx.update(|_, cx| root.update(cx, |r, cx| r.keep_panels(cx)));
        assert_eq!(std::fs::read(&file).unwrap(), SWIFT, "still nothing");
        root.read_with(cx, |r, _| assert!(r.rects.borrow().get(&panel_node(4, P_PANEL)).is_some(), "the terminal's panel is drawn"));

        // the root's divider dragged to 50%: written once it's let go
        let rect = |cx: &mut VisualTestContext, id: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&id).copied()).unwrap_or_else(|| panic!("{id} drawn"));
        let (d, whole) = (rect(cx, A_DIVIDER0).center(), rect(cx, A_PANELS));
        let none = Modifiers::default();
        let half = point(whole.origin.x + whole.size.width * 0.5, d.y);
        cx.simulate_mouse_down(d, MouseButton::Left, none);
        cx.simulate_mouse_move(point(d.x - gpui::px(6.), d.y), Some(MouseButton::Left), none);
        cx.simulate_mouse_move(half, Some(MouseButton::Left), none);
        draw(cx);
        cx.update(|_, cx| root.update(cx, |r, cx| r.keep_panels(cx)));
        assert_eq!(std::fs::read(&file).unwrap(), SWIFT, "not while it's held");
        cx.simulate_mouse_up(half, MouseButton::Left, none);
        draw(cx);
        cx.update(|_, cx| root.update(cx, |r, cx| r.sync_board(cx)));
        let written = Saved::read(&std::fs::read(&file).unwrap()).expect("Swift's shape still");
        assert_eq!(written.tree.shape(), "h50(thread,v40(v50(project,inbox),h30(terminal,·)))");
        assert_eq!(written.sides, Saved::read(SWIFT).unwrap().sides, "the side thread inside the thread panel, kept as the Mac app keeps it");
        // and another window opened from it has it
        let (again, cx2) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), Settings::default(), window, cx));
        let f = file.clone();
        cx2.update(|window, cx| again.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        cx2.update(|_, cx| again.update(cx, |r, cx| assert_eq!(r.saved_panels(cx), written)));
        // NEXT_PANELS_OUT=<folder>: what Next wrote, to compare by hand
        if let Ok(out) = std::env::var("NEXT_PANELS_OUT") {
            let _ = std::fs::copy(&file, std::path::Path::new(&out).join("next_kept.json"));
        }
        let _ = std::fs::remove_file(&file);
    }

    /// Saved layouts (Panels.swift's): ⇧⌘S names the window as it is and it's the one in use (Save as ⌃2); ⌃1 is Chat, one
    /// panel keeping the thread you were on; ⌃2 brings the panels back as they were saved. Drifting from it puts a dot on
    /// its name until Update; Esc closes the field with nothing saved; the last layout can't be deleted.
    #[gpui::test]
    fn save_layout_names_the_window_and_ctrl_digits_bring_them_back(cx: &mut TestAppContext) {
        let file = temp("layouts");
        let (root, cx) = open(cx);
        cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
        let f = file.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        let was = thread(&root, cx).expect("a thread open");
        act(&root, cx, "panels.save_layout");
        assert!(root.read_with(cx, |r, _| r.panels.naming.is_none()), "one panel: no layouts line, so no field");
        act(&root, cx, "panels.split_right");
        cx.update(|window, cx| root.update(cx, |r, cx| assert!(r.pick(Kind::Workflows, window, cx))));
        draw(cx);
        root.read_with(cx, |r, _| {
            let rects = r.rects.borrow();
            assert!(rects.get(&A_LAYOUT0).is_some() && rects.get(&A_LAYOUT_ADD).is_some(), "several panels: the layouts' line");
        });
        act(&root, cx, "panels.save_layout");
        let focused_field = cx.update(|window, cx| root.read(cx).panels.naming.as_ref().map(|f| f.focus_handle(cx).is_focused(window)));
        assert_eq!(focused_field, Some(true), "Save Layout's field, with the keys");
        root.read_with(cx, |r, _| assert!(r.rects.borrow().get(&A_LAYOUT_SAVE).is_some()));
        cx.simulate_input("Two up");
        cx.simulate_keystrokes("enter");
        draw(cx);
        root.update(cx, |r, cx| {
            assert!(r.panels.naming.is_none(), "closed once it's saved");
            assert_eq!(r.panels.layouts.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Chat", "Two up"]);
            assert_eq!(r.panels.current, Some(1));
            assert!(!r.layout_edited(cx));
        });
        let kept = Saved::read(&std::fs::read(&file).expect("kept at once")).unwrap();
        assert_eq!(kept.layouts[1].tree.shape(), "h50(thread,inbox)");

        act(&root, cx, "panels.layout_1");
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), 1, "Chat: one panel");
            assert_eq!(r.panels.current, Some(0));
        });
        assert_eq!(thread(&root, cx), Some(was.clone()), "the thread you were on, in Chat's empty panel");
        act(&root, cx, "panels.layout_2");
        root.update(cx, |r, cx| {
            assert_eq!(r.panels.count(), 2);
            assert_eq!(r.saved_panels(cx).tree.shape(), "h50(thread,inbox)");
            assert!(r.panels.tiles.leaves().iter().any(|t| matches!(t.content.key().and_then(|k| r.panels.held.get(&k)), Some(Panel::Workflows(_)))));
            assert_eq!(r.panels.ids.values().cloned().collect::<std::collections::BTreeSet<_>>(),
                       kept.layouts[1].tree.leaves().iter().map(|p| p.id.clone()).collect(), "each panel with the id it was saved with");
        });
        assert_eq!(thread(&root, cx), Some(was.clone()));
        assert!(!act_done(&root, cx, "panels.layout_7"), "no seventh layout");

        // drifting: a dot until Update
        act(&root, cx, "panels.resize_right");
        assert!(root.update(cx, |r, cx| r.layout_edited(cx)), "resized: changed since it was saved");
        cx.update(|window, cx| root.update(cx, |r, cx| r.finish_naming(Some("Two up".into()), Some(1), window, cx)));
        root.update(cx, |r, cx| {
            assert!(!r.layout_edited(cx), "updated");
            assert_eq!(r.panels.layouts.len(), 2, "over the one in use, not another");
        });
        // Esc: nothing saved
        act(&root, cx, "panels.save_layout");
        cx.simulate_input("Nope");
        cx.simulate_keystrokes("escape");
        draw(cx);
        root.read_with(cx, |r, _| {
            assert!(r.panels.naming.is_none());
            assert_eq!(r.panels.layouts.len(), 2);
        });
        // deleting: the one in use goes; the last stays
        root.update(cx, |r, _| {
            assert!(r.delete_layout(1));
            assert_eq!(r.panels.current, None);
            assert!(!r.delete_layout(0), "the last layout stays");
        });
        cx.update(|_, cx| root.update(cx, |r, cx| r.keep_panels(cx)));
        if let Ok(out) = std::env::var("NEXT_PANELS_OUT") {
            let _ = std::fs::copy(&file, std::path::Path::new(&out).join("next_layouts.json"));
        }
        let _ = std::fs::remove_file(&file);
    }

    fn act_done(root: &Entity<Root>, cx: &mut VisualTestContext, id: &str) -> bool {
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        draw(cx);
        done
    }

    #[gpui::test]
    fn a_trace_popped_out_of_a_navigator_gets_a_panel_of_its_own_with_the_keys(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let (place, was) = root.read_with(cx, |r, _| (r.place.clone(), r.current_thread()));
        let focused_trace = |root: &Entity<Root>, cx: &mut VisualTestContext| -> Option<(String, bool)> {
            cx.update(|window, cx| {
                let r = root.read(cx);
                match r.panels.focused_panel() {
                    Some(Panel::Trace(v, t)) => {
                        assert_eq!(v.read(cx).thread(), Some(t.as_str()));
                        Some((t.clone(), v.focus_handle(cx).is_focused(window)))
                    }
                    _ => None,
                }
            })
        };
        // from the Traces screen: back to the panels it showed, the trace beside the thread
        root.update(cx, |r, _| r.open_place(Place::Traces));
        draw(cx);
        let nav = root.read_with(cx, |r, _| r.traces.clone()).expect("the navigator is made");
        nav.update(cx, |n, cx| n.open("ch_28818", true, cx));
        draw(cx);
        nav.update(cx, |n, cx| n.pop_out(n.opened().map(str::to_string), cx));
        draw(cx);
        root.read_with(cx, |r, _| {
            assert_eq!(r.place, place, "back where it was");
            assert_eq!(r.current_thread(), was, "on the thread it had open");
            assert_eq!(r.panels.count(), 2);
        });
        assert_eq!(focused_trace(&root, cx), Some(("ch_28818".into(), true)), "the trace's panel, with the keys");
        nav.read_with(cx, |n, _| assert!(n.opened().is_none(), "gone from the navigator's right"));
        let title = root.read_with(cx, |r, _| r.trace_title("ch_28818"));
        assert!(title.starts_with("Trace: ") && title.len() > "Trace: ".len(), "{title}");
        // from a Traces panel: the trace goes beside it
        cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                r.split_panel(Axis::H);
                assert!(r.pick(Kind::Traces, window, cx));
            })
        });
        draw(cx);
        let nav2 = root.read_with(cx, |r, _| match r.panels.focused_panel() {
            Some(Panel::Traces(v)) => v.clone(),
            _ => panic!("a Traces panel"),
        });
        nav2.update(cx, |n, cx| n.pop_out(Some("ch_38611".into()), cx));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 4);
        assert_eq!(focused_trace(&root, cx), Some(("ch_38611".into(), true)));
        // Esc in it with nothing to close: the keys go back to the window
        cx.simulate_keystrokes("escape");
        draw(cx);
        cx.update(|window, cx| assert!(root.read(cx).focus.is_focused(window), "the window has the keys"));
    }

    /// VEL-103: Telemetry in What goes here? is the telemetry board in a panel, kept as the Mac app keeps its Telemetry
    /// panel (an Inbox panel on its `usage` list), and a kept one comes back as it.
    #[gpui::test]
    fn telemetry_opens_in_a_panel_and_is_kept_as_swifts(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                r.split_panel(Axis::H);
                assert!(r.pick(Kind::Usage, window, cx), "not \"not in Next yet\" any more");
            })
        });
        draw(cx);
        let kept = root.read_with(cx, |r, cx| {
            assert!(matches!(r.panels.focused_panel(), Some(Panel::Telemetry(_))), "a Telemetry panel, focused");
            assert_eq!(r.status, "");
            let leaves = r.panels.tiles.leaves();
            let t = leaves.into_iter().find(|t| t.id == r.panels.tiles.focused).expect("its tile");
            r.panel_content(t, cx)
        });
        assert_eq!(kept, serde_json::json!({"kind": "inbox", "list": "usage"}).as_object().cloned());
        assert_eq!(kept::what(kept.as_ref()), What::Telemetry);
    }

    /// VEL-103: Rota in What goes here? is rota's accounts pane (`rota/accounts`, wherever a node runs rota), kept as
    /// the Mac app keeps its Rota panel; one kept on a machine opens there.
    #[gpui::test]
    fn rota_opens_its_accounts_pane_and_is_kept_as_swifts(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                r.split_panel(Axis::H);
                assert!(r.pick(Kind::Rota, window, cx), "not \"not in Next yet\" any more");
            })
        });
        draw(cx);
        let (spec, kept) = root.read_with(cx, |r, cx| {
            let spec = match r.panels.focused_panel() {
                Some(Panel::Pane(v, _)) => v.read(cx).spec(),
                _ => None,
            };
            let leaves = r.panels.tiles.leaves();
            let t = leaves.into_iter().find(|t| t.id == r.panels.tiles.focused).expect("its tile");
            (spec, r.panel_content(t, cx))
        });
        let spec = spec.expect("a pane panel, focused");
        assert_eq!((spec.get("extension"), spec.get("open"), spec.get("machine")), (Some(&Value::from("rota")), Some(&Value::from("accounts")), None));
        assert_eq!(kept, serde_json::json!({"kind": "accounts"}).as_object().cloned(), "Swift's Rota panel");
        let on_m4 = rota_spec(Some("rota/accounts@mac-m4"));
        assert_eq!(on_m4.get("machine"), Some(&Value::from("mac-m4")));
        assert_eq!(rota_source(&on_m4).as_deref(), Some("rota/accounts@mac-m4"), "kept with its machine");
    }

    /// VEL-103: the panels go to core as this device's layout once they've settled (0.7 s), once per change; a page
    /// panel an agent opened keeps the agent's spec there (who opened it), so core doesn't read its pane as gone.
    #[gpui::test]
    fn the_panels_go_to_core_once_settled_keeping_an_agents_spec(cx: &mut TestAppContext) {
        crate::layout_bridge::force_save(Some(true));
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (root, cx) = open_on(cx, fx.clone());
        let f = temp("core-layout");
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f.clone()), window, cx)));
        draw(cx);
        let keep = |root: &Entity<Root>, cx: &mut VisualTestContext| cx.update(|_, cx| root.update(cx, |r, cx| r.keep_panels(cx)));
        let settle = || std::thread::sleep(CORE_SETTLE + std::time::Duration::from_millis(50));
        keep(&root, cx);
        assert!(fx.borrow().layout_saves.is_empty(), "not before it's settled");
        settle();
        keep(&root, cx);
        let saves = fx.borrow().layout_saves.clone();
        assert_eq!(saves.len(), 1, "{saves:?}");
        assert_eq!(saves[0].pointer("/pane/kind"), Some(&serde_json::json!("channel")), "the window's channel, as core's tree");
        settle();
        keep(&root, cx);
        assert_eq!(fx.borrow().layout_saves.len(), 1, "nothing changed: not saved again");
        // an agent's page, opened beside (VEL-85): the next save says it as the agent's layout had it
        crate::page::force_panes(Some(true));
        let page = serde_json::json!({"kind": "page", "url": "https://a.test/", "opened_by": "velocity"}).as_object().cloned().unwrap();
        next_board::arranged::fixture_arrange(next_board::arranged::Arranged::Open { spec: page.clone(), by: "velocity".into() });
        cx.update(|window, cx| root.update(cx, |r, cx| r.sync_arranged(window, cx)));
        draw(cx);
        keep(&root, cx);
        settle();
        keep(&root, cx);
        let last = fx.borrow().layout_saves.last().cloned().expect("saved again");
        assert_eq!(fx.borrow().layout_saves.len(), 2);
        let panes = next_board::arranged::panes(&serde_json::json!({"windows": [{"tab": 0, "tabs": [{"root": last}]}]}));
        assert!(panes.contains(&page), "the agent's pane as its layout had it: {panes:?}");
        crate::layout_bridge::force_save(None);
        crate::page::force_panes(None);
        let _ = std::fs::remove_file(&f);
    }

    /// VEL-103: with saving to core switched off (`POINTMAN_NEXT_CORE_LAYOUT=0`), the panels are kept on this Mac as before and nothing
    /// goes to core, however long they stay the same.
    #[gpui::test]
    fn with_saving_to_core_off_nothing_goes_to_core(cx: &mut TestAppContext) {
        crate::layout_bridge::force_save(Some(false));
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (root, cx) = open_on(cx, fx.clone());
        let f = temp("core-layout-off");
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f.clone()), window, cx)));
        draw(cx);
        cx.update(|_, cx| root.update(cx, |r, cx| r.keep_panels(cx)));
        std::thread::sleep(CORE_SETTLE + std::time::Duration::from_millis(50));
        cx.update(|_, cx| root.update(cx, |r, cx| r.keep_panels(cx)));
        assert!(fx.borrow().layout_saves.is_empty(), "nothing saved to core: {:?}", fx.borrow().layout_saves);
        assert!(std::fs::metadata(&f).is_ok_and(|m| m.len() > 0), "still kept on this Mac");
        crate::layout_bridge::force_save(None);
        let _ = std::fs::remove_file(&f);
    }

    /// VEL-142: a launch whose kept panels are one thread panel on thread `n`, nothing open yet as the window opens (a
    /// live board has nothing for Today then), saving to core on; and the file they're kept in.
    fn launch_kept_on<'a>(
        cx: &'a mut TestAppContext,
        fx: std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>,
        name: &str,
        n: i64,
    ) -> (Entity<Root>, &'a mut VisualTestContext, std::path::PathBuf) {
        crate::layout_bridge::force_save(Some(true));
        let kept = serde_json::json!({
            "tree": {"leaf": {"_0": {"id": "A1111111-1111-4111-8111-111111111111", "content": {"kind": "thread", "thread": n}}}},
            "focused": "A1111111-1111-4111-8111-111111111111",
            "layouts": [{"id": "C3333333-3333-4333-8333-333333333333", "name": "Chat",
                         "tree": {"leaf": {"_0": {"id": "D4444444-4444-4444-8444-444444444444"}}}}],
            "current": 0
        });
        let file = temp(name);
        std::fs::write(&file, serde_json::to_vec(&kept).unwrap()).unwrap();
        let (root, cx) = open_on(cx, fx);
        root.update(cx, |r, _| {
            r.item_ix = None;
            r.kept = None;
            r.posts.clear();
            r.post_ix = None;
        });
        let f = file.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        draw(cx);
        (root, cx, file)
    }

    /// The window's panel as it'd be kept now: its content.
    fn first_panel_kept(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<Value> {
        root.update(cx, |r, cx| r.saved_panels(cx).tree.leaves()[0].content.clone().map(Value::Object))
    }

    /// VEL-142: a panel kept on a thread whose channel's threads come late (a live board lists a channel's threads once
    /// they're asked for) waits for them and opens on it. Nothing goes to core while it waits, so no save has that panel
    /// empty; the save after names the thread.
    #[gpui::test]
    fn a_kept_thread_that_comes_late_reopens_and_core_never_gets_its_panel_empty(cx: &mut TestAppContext) {
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        fx.borrow_mut().threads_later = vec!["ch_28818".into()];
        let (root, cx, f) = launch_kept_on(cx, fx.clone(), "reopen-late", 28818);
        let keep = |root: &Entity<Root>, cx: &mut VisualTestContext| cx.update(|_, cx| root.update(cx, |r, cx| r.keep_panels(cx)));
        let settle = || std::thread::sleep(CORE_SETTLE + std::time::Duration::from_millis(50));
        assert_eq!(thread(&root, cx), None, "its channel's threads haven't come");
        assert_eq!(root.read_with(cx, |r, _| r.panels.reopen.clone().map(|(_, t)| t)).as_deref(), Some("ch_28818"));
        // the board moves on, the channel's threads still loading: it waits, and doesn't give up; nothing's said for
        // 400 ms, then that it's opening (no number: nobody knows a thread by it)
        assert!(!root.update(cx, |r, cx| r.open_link("pointman://channel/28818", cx)), "it waits");
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "", "nothing said yet");
        root.update(cx, |r, cx| {
            if let Some((_, since)) = r.pending_link.as_mut() {
                *since -= crate::root::OPENING_SHOWN;
            }
            r.sync_board(cx);
        });
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Opening…");
        assert_eq!(first_panel_kept(&root, cx), Some(serde_json::json!({"kind": "thread", "thread": 28818})), "kept as it was");
        keep(&root, cx);
        settle();
        keep(&root, cx);
        assert!(fx.borrow().layout_saves.is_empty(), "nothing to core while it opens: {:?}", fx.borrow().layout_saves);
        // the threads come: the panel opens on it
        fx.borrow_mut().threads_come();
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        assert_eq!(thread(&root, cx).as_deref(), Some("ch_28818"), "reopened");
        assert!(root.read_with(cx, |r, _| r.pending_link.is_none() && r.status.is_empty()), "{:?}", root.read_with(cx, |r, _| r.status.clone()));
        keep(&root, cx);
        settle();
        keep(&root, cx);
        let saves = fx.borrow().layout_saves.clone();
        assert_eq!(saves.len(), 1, "{saves:?}");
        assert_eq!(saves[0].pointer("/pane/channel"), Some(&serde_json::json!("ch_28818")), "the save names the channel");
        assert!(root.read_with(cx, |r, _| r.panels.reopen.is_none()), "let go once open");
        crate::layout_bridge::force_save(None);
        let _ = std::fs::remove_file(&f);
    }

    /// VEL-142: a kept thread that doesn't come in time (PENDING_LINK) says so, and its panel still names it in what's
    /// saved, on this Mac and to core: no save has it empty, so the next launch tries again; another panel's change
    /// still goes out.
    #[gpui::test]
    fn a_kept_thread_that_never_comes_says_so_and_its_panel_keeps_it(cx: &mut TestAppContext) {
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        fx.borrow_mut().threads_later = vec!["ch_28818".into()];
        let (root, cx, f) = launch_kept_on(cx, fx.clone(), "reopen-never", 28818);
        let keep = |root: &Entity<Root>, cx: &mut VisualTestContext| cx.update(|_, cx| root.update(cx, |r, cx| r.keep_panels(cx)));
        let settle = || std::thread::sleep(CORE_SETTLE + std::time::Duration::from_millis(50));
        keep(&root, cx);
        settle();
        keep(&root, cx);
        assert!(fx.borrow().layout_saves.is_empty(), "nothing to core while it waits");
        root.update(cx, |r, cx| {
            if let Some((_, since)) = r.pending_link.as_mut() {
                *since -= crate::root::PENDING_LINK + std::time::Duration::from_millis(1);
            }
            r.sync_board(cx);
        });
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Couldn't open the channel", "not put down to the board");
        assert_eq!(thread(&root, cx), None, "nothing opened in its place");
        assert_eq!(first_panel_kept(&root, cx), Some(serde_json::json!({"kind": "thread", "thread": 28818})), "still kept on it");
        // another panel beside it: kept here and saved to core, the first panel still on its thread
        act(&root, cx, "panels.split_right");
        keep(&root, cx);
        settle();
        keep(&root, cx);
        let saves = fx.borrow().layout_saves.clone();
        assert!(!saves.is_empty(), "another panel's change goes to core");
        for s in &saves {
            assert!(s.to_string().contains(r#""channel":"ch_28818""#), "no save has that panel empty: {s}");
        }
        let here = std::fs::read_to_string(&f).expect("kept on this Mac");
        assert!(here.contains(r#""thread":28818"#), "kept on this Mac with its thread: {here}");
        assert_eq!(first_panel_kept(&root, cx), Some(serde_json::json!({"kind": "thread", "thread": 28818})));
        crate::layout_bridge::force_save(None);
        let _ = std::fs::remove_file(&f);
    }

    /// VEL-199: a kept thread that never comes holds back only the place it waited from. Gone to another channel whose
    /// threads come after it opens (picked in the sidebar, or a link once core has said what the channel is), that
    /// channel's first thread opens, in the panel that waited.
    #[gpui::test]
    fn a_kept_thread_that_never_comes_lets_another_channel_open_its_first_thread(cx: &mut TestAppContext) {
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        fx.borrow_mut().threads_later = vec!["ch_28818".into(), "ch_30001".into()];
        let (root, cx, f) = launch_kept_on(cx, fx.clone(), "reopen-elsewhere", 28818);
        root.update(cx, |r, cx| {
            if let Some((_, since)) = r.pending_link.as_mut() {
                *since -= crate::root::PENDING_LINK + std::time::Duration::from_millis(1);
            }
            r.sync_board(cx);
        });
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Couldn't open the channel");
        assert_eq!(thread(&root, cx), None, "nothing opened in its place");
        assert!(root.read_with(cx, |r, _| r.panels.reopen.is_some()), "still waiting on its thread");
        // another channel, its threads not in yet: nothing to open until they come
        root.update(cx, |r, _| r.open_place(Place::Channel("ch_30001".into())));
        draw(cx);
        assert_eq!(thread(&root, cx), None, "its threads haven't come");
        fx.borrow_mut().threads_come();
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        assert_eq!(thread(&root, cx).as_deref(), Some("ch_30001"), "the channel gone to opens");
        crate::layout_bridge::force_save(None);
        let _ = std::fs::remove_file(&f);
    }

    /// VEL-142: a kept thread no channel has once they've all loaded (gone, or older than the threads a channel keeps)
    /// is said in the same words as one that never came, and its panel still names it in what's saved.
    #[gpui::test]
    fn a_kept_thread_no_channel_has_says_so_and_its_panel_keeps_it(cx: &mut TestAppContext) {
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (root, cx, f) = launch_kept_on(cx, fx.clone(), "reopen-gone", 999999);
        assert!(root.update(cx, |r, cx| r.open_link("pointman://channel/999999", cx)), "every channel's threads are in: no wait");
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Couldn't open the channel");
        assert_eq!(first_panel_kept(&root, cx), Some(serde_json::json!({"kind": "thread", "thread": 999999})), "still kept on it");
        // a link to it from a post, with no panel kept on it, says so as before
        root.update(cx, |r, _| r.panels.reopen = None);
        assert!(root.update(cx, |r, cx| r.open_link("pointman://channel/999999", cx)));
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Couldn't find channel 999999 on this board");
        crate::layout_bridge::force_save(None);
        let _ = std::fs::remove_file(&f);
    }

    #[gpui::test]
    fn a_thread_clicked_in_the_list_fills_the_empty_panel_with_the_focus(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        inbox(&root, cx);
        let first = thread(&root, cx);
        act(&root, cx, "panels.split_right");
        let blank = root.read_with(cx, |r, _| r.panels.tiles.focused);
        assert!(root.read_with(cx, |r, _| r.panels.picking()));
        let row = root.read_with(cx, |r, _| r.rects.borrow().get(&(crate::root::A_THREAD_ROW + 2)).copied()).expect("the third row");
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        draw(cx);
        root.read_with(cx, |r, _| {
            assert!(matches!(r.panels.key_of(blank).and_then(|k| r.panels.held.get(&k)), Some(Panel::Thread(None))), "a thread panel, the active one");
            assert_eq!(r.item_ix, Some(2), "with the thread clicked");
            assert_eq!(r.area, Area::List, "the keys stay in the list");
        });
        // the first panel kept its thread
        let left = root.read_with(cx, |r, _| r.panels.tiles.leaves()[0].content.key()).expect("the first panel");
        root.read_with(cx, |r, _| match r.panels.held.get(&left) {
            Some(Panel::Thread(Some(slot))) => assert_eq!(slot.thread, first),
            _ => panic!("the first panel is a thread panel with its own views"),
        });
    }

    /// MB-821: a channel picked in the sidebar, by a click or by Return, goes in the empty panel with the focus; the other
    /// keeps its own.
    #[gpui::test]
    fn a_channel_picked_in_the_sidebar_fills_the_empty_panel_with_the_focus(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let first = thread(&root, cx);
        let side = |r: &Root, id: &str| r.rows.iter().position(|row| row.place() == Some(&Place::Channel(id.into()))).expect("in the sidebar");
        let kept = |cx: &mut VisualTestContext| {
            let left = root.read_with(cx, |r, _| r.panels.tiles.leaves()[0].content.key()).expect("the first panel");
            root.read_with(cx, |r, _| match r.panels.held.get(&left) {
                Some(Panel::Thread(Some(slot))) => slot.thread.clone(),
                _ => panic!("the first panel is a thread panel with its own views"),
            })
        };
        act(&root, cx, "panels.split_right");
        let row = root.read_with(cx, |r, _| r.rects.borrow().get(&(crate::root::A_SIDE_ROW + side(r, "ch_31002") as u64)).copied()).expect("its row");
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        draw(cx);
        assert_eq!(thread(&root, cx).as_deref(), Some("ch_31002"), "in the empty panel");
        assert_eq!(root.read_with(cx, |r, _| (r.panels.count(), r.area)), (2, Area::Sidebar), "the keys stay in the sidebar");
        assert_eq!(kept(cx), first, "the first panel keeps its channel");
        act(&root, cx, "panels.split_right");
        root.update(cx, |r, _| {
            r.cursor = side(r, "ch_31003");
            r.area = Area::Sidebar;
        });
        act(&root, cx, "sidebar.open");
        assert_eq!(thread(&root, cx).as_deref(), Some("ch_31003"), "by Return too");
        assert_eq!(root.read_with(cx, |r, _| (r.panels.count(), r.area)), (3, Area::Thread), "its posts have the keys");
        assert_eq!(kept(cx), first);
    }

    /// VEL-151: one click in the reply box of a thread panel without the keys puts the caret there, as in Slack, Mail and
    /// the Swift app: the panel takes the keys on the way down and the box keeps them, so what's typed goes in at once.
    #[gpui::test]
    fn one_click_in_another_panels_reply_box_types_there(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        inbox(&root, cx);
        act(&root, cx, "panels.split_right");
        let row = root.read_with(cx, |r, _| r.rects.borrow().get(&(crate::root::A_THREAD_ROW + 2)).copied()).expect("the third row");
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        draw(cx);
        // the right panel is the active one, the keys in the list; the left keeps its thread and its own reply box
        let (left, key) = root.read_with(cx, |r, _| {
            let t = &r.panels.tiles.leaves()[0];
            (t.id, t.content.key().expect("the first panel"))
        });
        let input = root.read_with(cx, |r, cx| match r.panels.held.get(&key) {
            Some(Panel::Thread(Some(slot))) => slot.reply.read(cx).input().clone(),
            _ => panic!("the first panel is a thread panel with its own reply box"),
        });
        assert_ne!(root.read_with(cx, |r, _| r.panels.tiles.focused), left, "the keys aren't in the left panel");
        let at = cx.update(|_, cx| input.read(cx).bounds()).expect("its box drawn").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        draw(cx);
        assert!(cx.update(|window, cx| input.focus_handle(cx).is_focused(window)), "one click: the box has the keys");
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.tiles.focused, left, "and its panel");
            assert_eq!(r.area, Area::Thread);
        });
        cx.simulate_input("hi");
        draw(cx);
        assert_eq!(cx.update(|_, cx| input.read(cx).value().to_string()), "hi", "what's typed goes in at once");
    }

    /// The keys' pick shows as theirs (its mark in the accent, and Selected to VoiceOver) only in the thread panel that
    /// has the keys (ThreadView.swift:168's postsFocused): the other keeps its pick marked in grey for when they come
    /// back (VEL-75's c), and a press on one of its posts from the accessibility tree brings them there, as a click on it
    /// does.
    #[gpui::test]
    fn only_the_thread_panel_with_the_keys_shows_its_pick(cx: &mut TestAppContext) {
        use next_ui::a11y::Screen;
        use next_ui::accesskit::{Action, ActionRequest, NodeId, Role, TreeId};
        let (root, cx) = open(cx);
        inbox(&root, cx);
        cx.update(|window, cx| window.focus(&root.read(cx).focus));
        // a post picked in the first thread, then a second thread panel on the right with the keys in its posts
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("thread.select_post", window, cx))));
        draw(cx);
        act(&root, cx, "panels.split_right");
        let key = |k: &str| Keystroke::parse(k).unwrap();
        cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&key("1"), window, cx)));
        draw(cx);
        root.update(cx, |r, _| r.open_item(1));
        draw(cx);
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.run("thread.select_post", window, cx))));
        draw(cx);
        let (left, right) = root.read_with(cx, |r, _| {
            let key = r.panels.tiles.leaves()[0].content.key().expect("the left panel");
            let Some(Panel::Thread(Some(slot))) = r.panels.held.get(&key) else { panic!("the left panel has its own views") };
            (slot.posts_view.clone().expect("its posts"), r.posts_view().expect("the window's posts"))
        });
        // (picked, its mark drawn, the mark the accent's (the keys here) not grey, Selected in the tree)
        let shows = |v: &Entity<next_posts::ThreadView>, cx: &mut VisualTestContext| {
            v.read_with(cx, |v, cx| {
                let mark = v.ctx().rects.borrow().get(&next_posts::post::A_MARK).is_some();
                let selected = v.fragment(cx).nodes.iter().any(|(_, n)| n.role() == Role::ListItem && n.is_selected() == Some(true));
                (v.selected().is_some(), mark, v.keys_here(), selected)
            })
        };
        assert_eq!(shows(&right, cx), (true, true, true, true), "the right panel has the keys: its pick marked in the accent, and selected");
        assert_eq!(shows(&left, cx), (true, true, false, false), "the left panel keeps its pick, marked in grey, not selected");

        // a press on a post in the left panel: it takes the keys
        let ix = left.read_with(cx, |v, _| v.posts().len() - 2);
        let press = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: NodeId(next_posts::post::A_OFF0 + ix as u64), data: None };
        assert!(left.update(cx, |v, cx| v.act(&press, cx)));
        draw(cx);
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.posts_view().map(|v| v.entity_id())), Some(left.entity_id()), "the left panel is the window's");
        assert_eq!((shows(&left, cx), left.read_with(cx, |v, _| v.selected())), ((true, true, true, true), Some(ix)), "pressed: marked in the accent, selected");
        assert_eq!(root.read_with(cx, |r, _| r.post_ix), Some(ix), "the keys' pick");
        assert_eq!(shows(&right, cx), (true, true, false, false), "the right keeps its pick, marked in grey, not selected");
    }

    #[gpui::test]
    fn closing_the_active_thread_panel_gives_the_window_another_and_reopen_brings_it_back(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        inbox(&root, cx);
        let first = thread(&root, cx);
        act(&root, cx, "panels.split_right");
        let key = |k: &str| Keystroke::parse(k).unwrap();
        cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&key("1"), window, cx)));
        draw(cx);
        root.update(cx, |r, _| r.open_item(1));
        draw(cx);
        let second = thread(&root, cx);
        assert_ne!(first, second);
        act(&root, cx, "panels.close");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 1);
        assert_eq!(thread(&root, cx), first, "the other thread panel has the window's views: its thread is open");
        act(&root, cx, "panels.reopen");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 2, "Reopen brings the closed panel back");
        act(&root, cx, "panels.focus_right");
        assert_eq!(thread(&root, cx), second, "with its thread");
    }

    /// VEL-144: what the window shows (its panels, whether a tile shows the window's thread in a thread panel, the open
    /// thread), and a thread row's rect in the list.
    fn shows(root: &Entity<Root>, cx: &mut VisualTestContext) -> (usize, bool, Option<String>) {
        root.read_with(cx, |r, _| {
            let held = r.panels.active_tile().and_then(|t| r.panels.key_of(t)).and_then(|k| r.panels.held.get(&k).map(|p| matches!(p, Panel::Thread(None))));
            (r.panels.count(), held == Some(true), r.current_thread())
        })
    }

    fn thread_row(root: &Entity<Root>, cx: &mut VisualTestContext, ix: usize) -> gpui::Bounds<gpui::Pixels> {
        root.read_with(cx, |r, _| r.rects.borrow().get(&(crate::root::A_THREAD_ROW + ix as u64)).copied()).unwrap_or_else(|| panic!("thread row {ix} drawn"))
    }

    /// VEL-144: the last thread panel closed beside a terminal leaves no panel for the window's thread. A thread then
    /// picked in the list, by a click or by the keys, or a channel by Return in the sidebar, opens in a new thread panel
    /// beside the terminal, the keys staying where they were; a lone empty panel takes the thread itself.
    #[gpui::test]
    fn a_thread_picked_with_no_thread_panel_left_opens_in_a_new_one(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        inbox(&root, cx);
        let key = |k: &str| Keystroke::parse(k).unwrap();
        let close = |cx: &mut VisualTestContext, tile: TileId| {
            cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.close_panel(Some(tile), window, cx)), "panel {tile} closes"));
            draw(cx);
        };
        let active = |cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.panels.active_tile()).expect("a thread panel shows the window's thread");
        let first = root.read_with(cx, |r, _| r.panels.tiles.focused);
        // ⌘D's empty panel, then Terminal: a terminal beside the thread
        act(&root, cx, "panels.split_right");
        cx.update(|window, cx| root.update(cx, |r, cx| r.pick(Kind::Terminal, window, cx)));
        draw(cx);
        let terminal = root.read_with(cx, |r, _| r.panels.tiles.focused);
        assert!(root.read_with(cx, |r, _| matches!(r.panels.focused_panel(), Some(Panel::Terminal(..)))), "a terminal panel");

        // the thread panel closed: the terminal alone, and nothing shows the window's thread
        close(cx, first);
        assert_eq!(root.read_with(cx, |r, _| (r.panels.count(), r.panels.active_tile())), (1, None), "the terminal alone");
        // a click on the list's third thread: a thread panel with it, beside the terminal; the keys in the list
        let row = thread_row(&root, cx, 2);
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        draw(cx);
        let third = root.read_with(cx, |r, _| r.items[2].thread.clone());
        assert!(third.is_some());
        assert_eq!(shows(&root, cx), (2, true, third), "the clicked thread in a new thread panel");
        root.read_with(cx, |r, _| {
            assert_eq!(r.area, Area::List, "the keys stay in the list");
            assert!(r.panels.tiles.leaves().iter().any(|t| t.id == terminal), "the terminal stays");
        });

        // closed again, then ↑ in the list: the thread above, in a new thread panel; ↩ takes the keys to its posts
        let shown = active(cx);
        close(cx, shown);
        assert_eq!(root.read_with(cx, |r, _| r.panels.active_tile()), None);
        act(&root, cx, "list.previous");
        let second = root.read_with(cx, |r, _| r.items[1].thread.clone());
        assert_eq!(shows(&root, cx), (2, true, second), "↑ opens the thread above in a new thread panel");
        act(&root, cx, "list.select_post");
        assert_eq!(root.read_with(cx, |r, _| r.area), Area::Thread, "↩: the keys in its posts");

        // closed again, then Return on another channel in the sidebar: its thread in a new thread panel
        let shown = active(cx);
        close(cx, shown);
        let other = root.update(cx, |r, _| {
            let here = r.place.clone();
            let ix = r.rows.iter().position(|row| matches!(row.place(), Some(Place::Channel(c)) if Place::Channel(c.clone()) != here));
            r.cursor = ix.expect("another channel with threads");
            r.area = Area::Sidebar;
            r.rows[r.cursor].place().cloned()
        });
        act(&root, cx, "sidebar.open");
        let (count, panel, open) = shows(&root, cx);
        assert_eq!((count, panel), (2, true), "the channel's thread in a new thread panel");
        assert!(open.is_some() && root.read_with(cx, |r, _| Some(r.place.clone()) == other), "the channel picked, and a thread of it open");

        // the empty panel alone (the thread and the terminal closed): it takes the channel clicked in the sidebar (a channel
        // has no list to click in), the window's one panel
        let thread_tile = active(cx);
        root.update(cx, |r, _| r.panels.tiles.focus(thread_tile));
        act(&root, cx, "panels.split_right");
        close(cx, terminal);
        close(cx, thread_tile);
        assert!(root.read_with(cx, |r, _| r.panels.count() == 1 && r.panels.picking() && r.panels.active_tile().is_none()), "What goes here? alone");
        let (ix, top) = root.read_with(cx, |r, _| {
            let here = r.place.clone();
            let ix = r.rows.iter().position(|row| matches!(row.place(), Some(Place::Channel(_))) && row.place() != Some(&here)).expect("another channel");
            let Some(Place::Channel(id)) = r.rows[ix].place().cloned() else { unreachable!() };
            (ix, id)
        });
        let row = root.read_with(cx, |r, _| r.rects.borrow().get(&(crate::root::A_SIDE_ROW + ix as u64)).copied()).expect("its row");
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        draw(cx);
        assert_eq!(shows(&root, cx), (1, true, Some(top)), "the empty panel is the channel's");
        assert!(root.read_with(cx, |r, _| r.panels.pickers.is_empty()), "and no picker's left over");
    }

    /// VEL-144: Next started again on a layout with no thread panel (a terminal alone, as James's last thread panel closed,
    /// then quit, left it): a thread clicked in the list opens in a new thread panel beside it.
    #[gpui::test]
    fn started_on_a_lone_terminal_a_thread_clicked_opens_in_a_new_panel(cx: &mut TestAppContext) {
        const ID: &str = "1B76CB40-A106-4AAA-B3D7-B33999DB2764";
        let (root, cx) = open(cx);
        inbox(&root, cx);
        let kept = serde_json::json!({
            "tree": {"leaf": {"_0": {"id": ID, "content": {"kind": "terminal"}}}},
            "focused": ID,
            "layouts": [],
            "current": 0
        });
        let file = temp("lone-terminal");
        std::fs::write(&file, serde_json::to_vec(&kept).unwrap()).unwrap();
        let f = file.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        draw(cx);
        root.read_with(cx, |r, _| {
            assert!(matches!(r.panels.focused_panel(), Some(Panel::Terminal(..))), "the terminal came back");
            assert_eq!((r.panels.count(), r.panels.active_tile()), (1, None), "alone, no thread panel");
        });
        let row = thread_row(&root, cx, 1);
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        draw(cx);
        let second = root.read_with(cx, |r, _| r.items[1].thread.clone());
        assert_eq!(shows(&root, cx), (2, true, second), "the clicked thread in a new thread panel");
        let _ = std::fs::remove_file(&file);
    }

    /// VEL-144: the window going back to its panels from a screen (Traces) comes back as it was: a terminal alone stays
    /// alone, no thread panel made for it, while a thread opened after makes one.
    #[gpui::test]
    fn back_from_a_screen_a_window_with_no_thread_panel_stays_so(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let first = root.read_with(cx, |r, _| r.panels.tiles.focused);
        act(&root, cx, "panels.split_right");
        cx.update(|window, cx| root.update(cx, |r, cx| r.pick(Kind::Terminal, window, cx)));
        draw(cx);
        cx.update(|window, cx| assert!(root.update(cx, |r, cx| r.close_panel(Some(first), window, cx))));
        draw(cx);
        let open = thread(&root, cx);
        assert_eq!(shows(&root, cx), (1, false, open.clone()), "the terminal alone, the window's thread with no panel");
        root.update(cx, |r, _| r.open_place(Place::Traces));
        draw(cx);
        root.update(cx, |r, _| r.back_to_panels());
        draw(cx);
        assert_eq!(shows(&root, cx), (1, false, open), "back from Traces: the terminal alone still");
        root.update(cx, |r, _| r.open_place(Place::Channel("ch_31002".into())));
        draw(cx);
        assert_eq!(shows(&root, cx), (2, true, Some("ch_31002".into())), "a channel opened after: in a new thread panel");
    }

    /// A Project panel kept on VEL, opened while the projects are still loading: it waits for VEL (Loading…, not "Which
    /// project?", so nothing can be picked there to be replaced), and the sync opens VEL's board once the board has it.
    #[gpui::test]
    fn a_kept_project_panel_waits_for_its_project_then_opens_it(cx: &mut TestAppContext) {
        const SWIFT: &[u8] = include_bytes!("../tests/fixtures/swift_panels.json");
        const ID: &str = "22222222-2222-4222-8222-222222222222";
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (root, cx) = open_on(cx, fixture.clone());
        // the Mac app's window with only its Project panel on VEL, kept
        let mut kept = json(SWIFT);
        kept["tree"] = serde_json::json!({"leaf": {"_0": {"id": ID, "content": {"project": "VEL", "kind": "project"}}}});
        kept["focused"] = ID.into();
        kept.as_object_mut().unwrap().remove("sides");
        let file = temp("wants");
        std::fs::write(&file, serde_json::to_vec(&kept).unwrap()).unwrap();
        // at launch: no projects yet, core hasn't answered
        *fixture.borrow_mut() = next_board::FixtureBoard::new().with_mode(next_board::FixtureMode::Empty);
        fixture.borrow_mut().loads.insert("projects".into(), next_board::ListLoad::Loading);
        let f = file.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        draw(cx);
        let (key, v) = root.read_with(cx, |r, _| {
            let key = r.panels.key_of(r.panels.tiles.focused).expect("the Project panel's key");
            match r.panels.held.get(&key) {
                Some(Panel::Project(v)) => (key, v.clone()),
                _ => panic!("the kept panel is a Project panel"),
            }
        });
        root.read_with(cx, |r, cx| {
            assert_eq!(r.panels.wants.get(&key).map(String::as_str), Some("VEL"), "the panel waits for VEL");
            let v = v.read(cx);
            assert_eq!((v.open_key(), v.wants()), (None, Some("VEL")));
            assert!(!v.choosing(), "it says it's loading, not Which project?");
        });
        // the projects come: the next sync opens VEL's board, and the panel wants nothing more
        *fixture.borrow_mut() = next_board::FixtureBoard::new();
        root.update(cx, |r, cx| r.open_wanted_projects(cx));
        draw(cx);
        root.update(cx, |r, cx| {
            assert_eq!(v.read(cx).open_key(), Some("VEL"), "VEL's board, as it was kept");
            assert!(r.panels.wants.is_empty());
            assert_eq!(r.saved_panels(cx).tree.leaves()[0].content.as_ref().and_then(|c| c.get("project")).and_then(Value::as_str), Some("VEL"));
        });
        std::fs::remove_file(file).ok();
    }

    /// VEL-108: your keys as core last gave them on this Mac are in force from the first key, with core unreachable: a
    /// launch starts from them, so your ⌥H moves the keys to the panel on the left before core has said anything.
    #[gpui::test]
    fn your_kept_keys_are_in_force_at_launch_with_core_unreachable(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("next-panels-kept-keys-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("panels.json");
        Store::File(file.clone()).set_your_keys(&HashMap::from([("app.keys.panels.focus_left".to_string(), vec!["opt+h".to_string()])]));
        // nobody at core's address
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(next_live::LiveBoard::open("http://127.0.0.1:9", "tok")));
        cx.update(|cx| next_theme::install(cx, "day"));
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board.clone(), Settings::default(), window, cx)
        });
        let f = file.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        draw(cx);
        assert_eq!(board.borrow().config_load(), next_board::ListLoad::Loading, "core hasn't said");
        assert_eq!(root.read_with(cx, |r, _| r.keys.label("panels.focus_left")), "⌥H", "this Mac's kept keys");
        act(&root, cx, "panels.split_right");
        let (left, right) = root.read_with(cx, |r, _| {
            let leaves = r.panels.tiles.leaves();
            (leaves[0].id, leaves[1].id)
        });
        assert_eq!(root.read_with(cx, |r, _| r.panels.tiles.focused), right, "the new panel has the keys");
        let opt_h = Keystroke::parse("alt-h").unwrap();
        cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&opt_h, window, cx)));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.panels.tiles.focused), left, "⌥H moved the keys to the panel on the left");
        // and nothing was kept over them while core hasn't said
        assert_eq!(Store::File(file).your_keys().map(|k| k.len()), Some(1));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// VEL-108: your keys are kept on this Mac once core has said them, for the next launch to start from, and not
    /// before (a launch that hasn't heard from core keeps what it had).
    #[gpui::test]
    fn your_keys_are_kept_on_this_mac_once_core_has_said(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("next-panels-keeps-keys-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("panels.json");
        let _ = std::fs::remove_file(file.with_file_name("your_keys.json"));
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        fixture.borrow_mut().loads.insert("config".into(), next_board::ListLoad::Loading);
        let (root, cx) = open_on(cx, fixture.clone());
        let f = file.clone();
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f), window, cx)));
        // a change on the board while core hasn't said: nothing kept
        let key = |k: &str, list: &[&str]| vec![(format!("{}{k}", next_board::KEYS_PREFIX), serde_json::json!(list))];
        next_board::Board::set_config(&mut *fixture.borrow_mut(), key("go.search", &["opt+cmd+8"])).unwrap();
        root.update(cx, |r, cx| r.sync_board(cx));
        assert_eq!(Store::File(file.clone()).your_keys(), None, "core hasn't said");
        // core says
        fixture.borrow_mut().loads.remove("config");
        next_board::Board::set_config(&mut *fixture.borrow_mut(), key("go.inbox", &["opt+cmd+9"])).unwrap();
        root.update(cx, |r, cx| r.sync_board(cx));
        let kept = Store::File(file).your_keys().expect("kept");
        assert_eq!(kept, fixture.borrow().your_keys, "core's, kept");
        assert_eq!(kept["app.keys.go.inbox"], ["opt+cmd+9"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Several panels go up into the window's header, with no band over them (each names itself on its strip), and a
    /// Project panel left alone brings the band back, with the window's thread still the open one. The band names no
    /// thread: the Mac app's window title is the list's, over the middle column (its stills of the main window and
    /// Today show nothing over the thread but its menu).
    #[gpui::test]
    fn several_panels_go_up_into_the_header_and_one_brings_the_band_back(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let first = thread(&root, cx);
        assert!(first.is_some(), "a thread is open");
        cx.update(|window, cx| assert!(!root.read(cx).panels_reach_top(window), "one panel: under the band"));
        act(&root, cx, "panels.split_right");
        cx.update(|window, cx| root.update(cx, |r, cx| assert!(r.pick(Kind::Project, window, cx))));
        draw(cx);
        cx.update(|window, cx| assert!(root.read(cx).panels_reach_top(window), "two panels: no band, they go up into the header"));
        act(&root, cx, "panels.focus_left");
        act(&root, cx, "panels.close");
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), 1);
            assert!(matches!(r.panels.focused_panel(), Some(Panel::Project(_))), "the Project panel, alone");
            assert_eq!(r.current_thread(), first, "the window's thread is still the open one");
        });
        cx.update(|window, cx| assert!(!root.read(cx).panels_reach_top(window), "one panel: the band's back, empty"));
    }

    /// VEL-75's panel headers (a: one bar): a thread panel's bar carries its thread's title and where-line, and the thread
    /// draws no header of its own. Side by side, the narrow panel's long title keeps to one line, cut with "…" (VEL-89),
    /// and both bars have one height, so their posts start on one line. VoiceOver hears the where-line on the panel.
    /// Alone again, the thread's own header is back.
    #[gpui::test]
    fn thread_panels_side_by_side_have_one_bar_each_and_one_height(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(900.)));
        root.update(cx, |r, _| r.open_place(Place::Channel("ch_28818".into())));
        draw(cx);
        act(&root, cx, "panels.split_right");
        let shell = root.read_with(cx, |r, _| r.rows.iter().position(|row| row.place() == Some(&Place::Channel("ch_30001".into())))).expect("in the sidebar");
        let row = root.read_with(cx, |r, _| r.rects.borrow().get(&(crate::root::A_SIDE_ROW + shell as u64)).copied()).expect("its row");
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        // the long title's panel the narrow one
        root.update(cx, |r, _| r.panels.tiles.set_ratio(&[], 0.8));
        draw(cx);
        draw(cx);
        let (one, two) = root.read_with(cx, |r, _| {
            let l = r.panels.tiles.leaves();
            (l[0].id, l[1].id)
        });
        // the narrow bar's Split Right and Split Down are in its ⋯ menu, so its title has the room
        let width = |cx: &mut VisualTestContext, id: TileId| root.read_with(cx, |r, _| r.panels.bars.borrow().get(&id).map(|b| b.width)).expect("measured");
        assert!(width(cx, two) < NARROW_BAR && width(cx, one) >= NARROW_BAR, "{} and {}", width(cx, one), width(cx, two));
        let drawn = |cx: &mut VisualTestContext, id: TileId, part: u64| root.read_with(cx, |r, _| r.rects.borrow().contains_key(&panel_node(id, part)));
        assert!(drawn(cx, one, P_SPLIT_RIGHT) && drawn(cx, one, P_SPLIT_DOWN), "the wide bar has its buttons");
        assert!(!drawn(cx, two, P_SPLIT_RIGHT) && !drawn(cx, two, P_SPLIT_DOWN) && drawn(cx, two, P_MENU), "the narrow one its ⋯");
        root.update(cx, |r, _| r.panels.panel_menu = Some(two));
        draw(cx);
        assert!(drawn(cx, two, P_SPLIT_RIGHT) && drawn(cx, two, P_SPLIT_DOWN) && drawn(cx, two, P_MENU_ZOOM), "in its menu");
        root.update(cx, |r, _| r.panels.panel_menu = None);
        draw(cx);
        let bar = |cx: &mut VisualTestContext, id: TileId| root.read_with(cx, |r, _| r.rects.borrow().get(&panel_node(id, P_BAR)).copied()).expect("its bar");
        let words = |cx: &mut VisualTestContext, id: TileId| root.read_with(cx, |r, _| r.panels.bars.borrow().get(&id).map(|b| b.words)).expect("measured");
        // the narrow one's title would take two lines at its width (it did before VEL-89): one line now, as the wide one's
        assert!((words(cx, two) - words(cx, one)).abs() < 0.5, "the narrow one's title keeps to one line: {} against {}", words(cx, two), words(cx, one));
        // cut, the whole title is still in reach: its bar has a tip with it on hover (drawn while the title isn't whole)
        let full = root.read_with(cx, |r, _| r.thread_title("ch_30001")).expect("its title");
        assert_eq!(full, "VEL-29 shell: window and sidebar");
        assert_eq!(root.read_with(cx, |r, cx| r.bar_title(two, &full, palette(cx), cx)), Title::Clamped, "cut with \"…\", so its bar has the tip");
        let (b1, b2) = (bar(cx, one), bar(cx, two));
        assert_eq!(b1.top(), b2.top(), "side by side");
        assert!((f32::from(b1.size.height) - f32::from(b2.size.height)).abs() < 0.5, "one height: {b1:?} {b2:?}");
        root.read_with(cx, |r, cx| {
            assert_eq!(r.current_thread().as_deref(), Some("ch_30001"));
            assert!(!r.posts_view.as_ref().expect("the window's posts").read(cx).header(), "panel 2's thread draws no header");
            match r.panels.key_of(one).and_then(|k| r.panels.held.get(&k)) {
                Some(Panel::Thread(Some(s))) => assert!(!s.posts_view.as_ref().expect("its posts").read(cx).header(), "nor panel 1's"),
                _ => panic!("panel 1 keeps its thread"),
            }
        });
        let (label, said) = root.read_with(cx, |r, cx| {
            let mut nodes = vec![];
            r.panel_nodes(&mut nodes, cx);
            let n = nodes.into_iter().find(|(id, _)| id.0 == panel_node(two, P_PANEL)).map(|(_, n)| n);
            (n.as_ref().and_then(|n| n.label().map(str::to_string)), n.as_ref().and_then(|n| n.description().map(str::to_string)))
        });
        // and VoiceOver hears it whole, though the bar shows it cut
        assert_eq!(label.as_deref(), Some("Panel: Channel: VEL-29 shell: window and sidebar"));
        assert!(said.as_deref().is_some_and(|s| s.contains("Channel 30001") && s.contains("post")), "{said:?}");
        // alone again: no bar, so the thread's own header names it
        act(&root, cx, "panels.close");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 1);
        assert!(root.read_with(cx, |r, cx| r.posts_view.as_ref().expect("the window's posts").read(cx).header()), "the header's back");
    }

    /// Your `app.panes.bar` (PanelFrame): hidden (James's), no bar on any panel, the waiting one's either, and a thread
    /// panel's thread draws its own header; on hover, a panel's bar over its top only while the pointer's in the band
    /// there, what's under it keeping its place; always, on top, the thread's header in it (VEL-75).
    #[gpui::test]
    fn the_pane_bar_is_hidden_on_hover_or_always_as_you_set_it(cx: &mut TestAppContext) {
        let board = next_board::fixture_with(|f| f.look_config.bar = PaneBar::Hidden);
        let (root, cx) = open_on(cx, board.clone());
        cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
        root.update(cx, |r, _| r.open_item(0));
        draw(cx);
        act(&root, cx, "panels.split_right");
        let (one, two) = root.read_with(cx, |r, _| {
            let l = r.panels.tiles.leaves();
            (l[0].id, l[1].id)
        });
        let drawn = |cx: &mut VisualTestContext, id: TileId, part: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&panel_node(id, part)).copied());
        let header = |cx: &mut VisualTestContext| root.read_with(cx, |r, cx| r.posts_view.as_ref().expect("the window's posts").read(cx).header());
        // hidden: no bar, nor a band to show one; the thread names itself, as alone
        for id in [one, two] {
            assert!(drawn(cx, id, P_BAR).is_none() && drawn(cx, id, P_TOP).is_none() && drawn(cx, id, P_CLOSE).is_none(), "hidden: {id}");
        }
        assert!(header(cx), "the thread's own header");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 2, "still two panels: the keys split and close them");
        // on hover: a band at each panel's top, and the bar only once the pointer's in it
        board.borrow_mut().set_config(vec![(next_board::PANES_BAR_KEY.into(), serde_json::json!("hover"))]).unwrap();
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        let panel = drawn(cx, one, P_PANEL).expect("panel 1");
        let band = drawn(cx, one, P_TOP).expect("its band");
        assert_eq!((band.top(), band.left()), (panel.top(), panel.left()), "over the panel's top");
        assert!(drawn(cx, one, P_BAR).is_none() && header(cx), "no bar until the pointer's there");
        assert!(drawn(cx, two, P_BAR).is_some(), "a panel waiting for what goes in it shows its bar, so the mouse can move it");
        let posts_top = |cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.rects.borrow().get(&panel_node(one, P_PANEL)).map(|b| b.top()));
        let before = posts_top(cx);
        cx.simulate_mouse_move(gpui::point(band.center().x, band.top() + gpui::px(6.)), None, gpui::Modifiers::none());
        draw(cx);
        let bar = drawn(cx, one, P_BAR).expect("the bar, with the pointer in the band");
        assert_eq!(bar.top(), panel.top(), "over the top, not above it");
        assert!(drawn(cx, one, P_CLOSE).is_some() && posts_top(cx) == before, "its buttons; what's under it stays");
        // the thread's own header under it is covered whole, to where its posts start: no line of it shows cut. The cover's
        // node sits inside its 1 pt divider (an absolute child starts inside its parent's border), so the divider is the
        // last point between it and the posts
        draw(cx);
        let cover = drawn(cx, one, P_COVER).expect("the header covered");
        let posts = root.read_with(cx, |r, cx| {
            r.posts_view.as_ref().expect("the window's posts").read(cx).ctx().rects.borrow().get(&next_posts::post::A_ROOT).copied()
        });
        let posts = posts.expect("the posts' list");
        let divider = 1.;
        assert!((f32::from(posts.top() - cover.bottom()) - divider).abs() < 0.5 && cover.top() == panel.top(), "{cover:?} to {posts:?}");
        cx.simulate_mouse_move(panel.center(), None, gpui::Modifiers::none());
        draw(cx);
        assert!(drawn(cx, one, P_BAR).is_none(), "gone once the pointer's below the band");
        // always: on top of each, and the thread's title is in it
        board.borrow_mut().set_config(vec![(next_board::PANES_BAR_KEY.into(), serde_json::json!("always"))]).unwrap();
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        assert!(drawn(cx, one, P_BAR).is_some() && drawn(cx, two, P_BAR).is_some() && drawn(cx, one, P_TOP).is_none());
        assert!(!header(cx), "the bar has the thread's title, so the thread draws none");
    }

    /// A narrow thread panel's bar (VEL-75): at 150 pt it keeps its number, ⋯ and Close at their spacing; at ~72 pt (the
    /// largest text, three panels) its title and where-line are gone, its spaces close up and its number goes, but ⋯ and
    /// Close stay whole inside it, 24 pt each. VoiceOver still names the panel and its thread, and so does its help tag.
    #[gpui::test]
    fn a_narrow_bar_keeps_its_menu_and_close_whole_and_its_name_findable(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        cx.simulate_resize(gpui::size(gpui::px(880.), gpui::px(900.)));
        root.update(cx, |r, _| r.open_place(Place::Channel("ch_28818".into())));
        draw(cx);
        act(&root, cx, "panels.split_right");
        let shell = root.read_with(cx, |r, _| r.rows.iter().position(|row| row.place() == Some(&Place::Channel("ch_30001".into())))).expect("in the sidebar");
        let row = root.read_with(cx, |r, _| r.rects.borrow().get(&(crate::root::A_SIDE_ROW + shell as u64)).copied()).expect("its row");
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        draw(cx);
        let (one, two) = root.read_with(cx, |r, _| {
            let l = r.panels.tiles.leaves();
            (l[0].id, l[1].id)
        });
        let width = |cx: &mut VisualTestContext, id: TileId| root.read_with(cx, |r, _| r.panels.bars.borrow().get(&id).map(|b| b.width)).expect("measured");
        // panel 2's bar `points` wide: the split's share from both bars' widths as painted
        let narrow_to = |cx: &mut VisualTestContext, points: f32| {
            let all = width(cx, one) + width(cx, two);
            let mut ratio = 1. - points / all;
            for _ in 0..4 {
                assert!((0.15..=0.85).contains(&ratio), "{points} of {all}");
                root.update(cx, |r, _| r.panels.tiles.set_ratio(&[], ratio));
                draw(cx);
                draw(cx);
                // the gap between them isn't in the bars: move by what's left over
                ratio += (width(cx, two) - points) / all;
            }
            let w = width(cx, two);
            assert!((w - points).abs() < 3., "{w} for {points}");
        };
        let rect = |cx: &mut VisualTestContext, part: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&panel_node(two, part)).copied());
        let whole_inside = |cx: &mut VisualTestContext| {
            let bar = rect(cx, P_BAR).expect("its bar");
            for part in [P_MENU, P_CLOSE] {
                let b = rect(cx, part).expect("drawn");
                assert!(b.left() >= bar.left() && b.right() <= bar.right(), "{part} whole inside {bar:?}: {b:?}");
                let rem = root.read_with(cx, |r, _| r.panels.bars.borrow().get(&two).map(|b| b.rem)).expect("measured");
                assert!(f32::from(b.size.width) * 16. / rem >= Parts::HOVER_TARGET - 0.5, "a 24 pt target: {b:?}");
            }
        };
        let title = root.read_with(cx, |r, _| r.thread_title("ch_30001")).expect("its title");
        let look = |cx: &mut VisualTestContext| root.read_with(cx, |r, cx| r.bar_title(two, &title, &palette(cx).clone(), cx));
        let fits = |cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.bar_fits(two, false, false, false));
        narrow_to(cx, 150.);
        assert_eq!(fits(cx), Fit { icon: false, tight: false, number: true }, "150 pt: its number, ⋯ and Close at their spacing");
        whole_inside(cx);
        // ~72 pt, as the largest text gives three panels in a 1668 pt window beside a list; two here, with none
        cx.simulate_resize(gpui::size(gpui::px(1028.), gpui::px(900.)));
        root.update_in(cx, |r, window, _| r.set_zoom(2.0, window, false));
        draw(cx);
        draw(cx);
        narrow_to(cx, 71.);
        assert_eq!(fits(cx), Fit { icon: false, tight: true, number: false }, "~72 pt: the spaces close up and the number goes");
        assert_eq!(look(cx), Title::Gone, "no sliver of its title");
        assert!(!root.read_with(cx, |r, cx| r.bar_where_shows(two, "pm-velocity", &palette(cx).clone(), cx)), "nor of its where-line");
        whole_inside(cx);
        let label = root.read_with(cx, |r, cx| {
            let mut nodes = vec![];
            r.panel_nodes(&mut nodes, cx);
            nodes.into_iter().find(|(id, _)| id.0 == panel_node(two, P_PANEL)).and_then(|(_, n)| n.label().map(str::to_string))
        });
        assert_eq!(label, Some(format!("Panel: Channel: {title}")), "VoiceOver still names it");
    }

    /// A bar's where-line (VEL-75): each piece after the first carries its "·", so pieces that don't fit go with their
    /// dots and what shows never ends on a bare "·"; VoiceOver hears it all, then the loading word and Archived.
    #[test]
    fn a_bars_where_line_drops_whole_pieces_and_says_loading_and_archived() {
        let pieces: Vec<String> = ["pm-velocity", "Thread 30001", "1 reply", "6 files"].map(String::from).to_vec();
        let items = where_items(&pieces);
        assert_eq!(items, ["pm-velocity", "· Thread 30001", "· 1 reply", "· 6 files"]);
        for n in 1..=items.len() {
            assert!(!items[..n].join(" ").ends_with('·'), "{:?}", &items[..n]);
        }
        let a = About { pieces: pieces.clone(), loading: Some("loading older…"), archived: true };
        assert_eq!(a.said(), "pm-velocity · Thread 30001 · 1 reply · 6 files, loading older…, Archived");
        assert_eq!(About { pieces, loading: None, archived: false }.said(), "pm-velocity · Thread 30001 · 1 reply · 6 files");
    }

    /// each letter one unit wide, as gpui's wrapper adds them up: a line ends before the word that won't fit
    struct Units(usize);

    impl Lines for Units {
        fn first_break(&mut self, s: &str) -> Option<usize> {
            if s.chars().count() <= self.0 {
                return None;
            }
            let start = s.char_indices().rfind(|(i, c)| *i > 0 && *i <= self.0 && *c != ' ' && s[..*i].ends_with(' '));
            Some(start.map_or(self.0, |(i, _)| i))
        }
        fn cut(&mut self, s: &str) -> String {
            format!("{}…", s.chars().take(self.0 - 1).collect::<String>())
        }
    }

    /// A narrow bar (VEL-75, the largest text): fewer than 3 letters of its title, or of its where-line's first piece,
    /// don't show at all ("…" over "#…" says nothing); else gpui's clamp, or the bar's cut of a long first word.
    #[test]
    fn a_bars_title_and_where_line_drop_whole_rather_than_show_a_sliver() {
        assert!(!shows_some("Planning", &mut Units(3)), "\"Pla…\" doesn't fit: none of it");
        assert!(shows_some("Planning", &mut Units(4)), "\"Pla…\"");
        assert!(shows_some("Go to market", &mut Units(3)), "\"Go…\": its space doesn't count");
        assert!(shows_some("#p", &mut Units(2)) && !shows_some("#pm", &mut Units(2)), "short: whole or none");
        assert!(!shows_some("#pm-velocity", &mut Units(2)));
        assert_eq!(Title::of("Planning", &mut Units(20), 2), Title::Whole);
        assert_eq!(Title::of("Planning", &mut Units(5), 2), Title::Cut("Plan…".into()));
        assert_eq!(Title::of("Planning", &mut Units(3), 2), Title::Gone);
        assert_eq!(Title::of("VEL-29 shell: window and sidebar", &mut Units(14), 2), Title::Clamped, "three lines: gpui cuts the second");
        assert_eq!(Title::of("VEL-29 shell: window", &mut Units(14), 2), Title::Whole, "two lines");
        // a narrow bar: one line (VEL-89, "Release / 18")
        assert_eq!(Title::of("Release 18", &mut Units(8), 1), Title::Clamped, "two lines' worth: cut on the first with \"…\"");
        assert_eq!(Title::of("Release 18", &mut Units(12), 1), Title::Whole);
    }

    /// What gives way in a narrow bar (VEL-75), in order: the words (they take what's left), then the kind's icon, then
    /// its spaces close up, then its number; ⋯ and Close, 24 pt each, always stay.
    #[test]
    fn a_narrow_bar_gives_up_its_words_then_its_icon_then_its_spaces_then_its_number() {
        let fit = |icon, tight, number| Fit { icon, tight, number };
        assert_eq!(bar_fit(f32::NAN, true, 0., true), fit(true, false, true), "before its first paint: everything");
        assert_eq!(bar_fit(400., true, 0., true), fit(true, false, true));
        // 150 pt: a thread's bar (no icon) and a project's keep their spacing and number
        assert_eq!(bar_fit(150., false, 0., false), fit(false, false, true));
        assert_eq!(bar_fit(150., true, 0., false), fit(true, false, true));
        // the icon goes before the spaces close up
        assert_eq!(bar_fit(120., true, 0., false), fit(false, false, true));
        assert_eq!(bar_fit(104., false, 0., false), fit(false, false, true), "its edges, number, ⋯ and Close at their spacing");
        assert_eq!(bar_fit(100., false, 0., false), fit(false, true, true), "the spaces close up");
        assert_eq!(bar_fit(72., false, 0., false), fit(false, true, true), "tight: 2 + 16 + 2 + 2 + 24 + 24 + 2");
        assert_eq!(bar_fit(71.5, false, 0., false), fit(false, true, false), "~72 pt: the number goes, ⋯ and Close stay");
        // a terminal's keys button counts beside them
        assert_eq!(bar_fit(150., true, 70., false), fit(false, true, true));
    }

    /// A bar's title (VEL-75): gpui's clamp wraps it at its words and ends its last line in "…" (VEL-65); only a first
    /// word too long for its line is cut by the bar, on that line, rather than broken across two ("Termin / al").
    #[test]
    fn a_bars_title_cuts_a_first_word_too_long_for_its_line() {
        assert_eq!(long_word_cut("Planning", &mut Units(14)), None, "fits");
        assert_eq!(long_word_cut("VEL-29 shell: window and sidebar", &mut Units(14)), None, "breaks at a word: gpui's clamp");
        assert_eq!(long_word_cut("Go to market", &mut Units(5)), None, "breaks at a word: gpui's clamp");
        assert_eq!(long_word_cut("Terminal", &mut Units(5)).as_deref(), Some("Term…"), "a word too long for its line is cut");
        assert_eq!(long_word_cut("Termination of all", &mut Units(5)).as_deref(), Some("Term…"));
    }

    /// What goes here?'s Terminal row (4): Open a terminal, and a number opens one of the board's terminals in the panel
    /// with the keys. A terminal is in one place at a time: a second terminal panel taking it, the first lets it go, and
    /// Show Terminal gives its panel the keys rather than opening it again beside the thread. Two terminals' panes are in
    /// the window's tree at once, each in its panel's scope. Kept as the Mac app keeps a terminal panel. Its program
    /// ending closes its panel (on_exit close); Esc in Open a terminal puts the panel back to What goes here?.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_terminal_row_opens_the_boards_terminals_in_panels_one_place_each(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let window = root.read_with(cx, |r, _| r.window_id);
        let key = |k: &str| Keystroke::parse(k).unwrap();
        let terminal_panel = |root: &Entity<Root>, cx: &mut VisualTestContext| {
            root.read_with(cx, |r, _| match r.panels.focused_panel() {
                Some(Panel::Terminal(v, _)) => v.clone(),
                _ => panic!("a terminal panel"),
            })
        };
        let labels = |cx: &mut VisualTestContext| -> Vec<String> {
            cx.update(|_, cx| next_ui::a11y::nodes(cx, window).into_iter().filter_map(|(_, n)| n.label().map(str::to_string)).collect())
        };
        // ⌘D's empty panel, then Terminal
        act(&root, cx, "panels.split_right");
        cx.update(|window, cx| root.update(cx, |r, cx| r.pick(Kind::Terminal, window, cx)));
        draw(cx);
        let a = terminal_panel(&root, cx);
        cx.update(|window, cx| assert!(a.focus_handle(cx).is_focused(window), "Open a terminal has the keys"));
        assert!(labels(cx).iter().any(|l| l == "Panel: Terminal"), "{:?}", labels(cx));
        // 1: the shell on mac-m4, with the keys
        cx.simulate_keystrokes("1");
        draw(cx);
        let shell = a.read_with(cx, |v, _| v.pane().cloned()).expect("the shell shows");
        cx.update(|window, cx| assert!(shell.focus_handle(cx).is_focused(window) && crate::terminals::Terminals::focused(window, cx), "the terminal has the keys"));
        assert!(labels(cx).iter().any(|l| l == "Panel: Terminal: ~/vel29 on mac-m4"), "{:?}", labels(cx));

        // a second terminal panel opens the same shell: the first lets it go, and offers it again
        act(&root, cx, "panels.split_right");
        cx.update(|window, cx| root.update(cx, |r, cx| r.pick(Kind::Terminal, window, cx)));
        draw(cx);
        let b = terminal_panel(&root, cx);
        assert_ne!(a, b);
        cx.simulate_keystrokes("1");
        draw(cx);
        assert_eq!(b.read_with(cx, |v, cx| v.shows(cx)).as_deref(), Some("term_12"));
        a.read_with(cx, |v, _| {
            assert!(v.pane().is_none(), "one place at a time");
            assert_eq!(v.rows().last().map(|r| r.title.clone()).as_deref(), Some("Open ~/vel29 on mac-m4 again"));
        });
        // the first opens velocity's session instead: both in the window's tree at once
        a.update_in(cx, |v, window, cx| v.pick(1, window, cx));
        draw(cx);
        let names = labels(cx);
        for n in ["Terminal: ~/vel29 on mac-m4", "Terminal: @velocity's session on jamess-macbook-air"] {
            assert!(names.iter().any(|l| l == n), "{n} in the tree: {names:?}");
        }
        // kept as the Mac app keeps a terminal panel: what it opened, as PanelLayoutBridge.terminalSpec has it
        let contents: Vec<Value> = root.update(cx, |r, cx| {
            let s = r.saved_panels(cx);
            s.tree.leaves().iter().filter_map(|p| p.content.clone().map(Value::Object)).filter(|c| c["kind"] == "terminal").collect()
        });
        assert_eq!(
            contents,
            [
                serde_json::json!({"kind": "terminal", "pane": {"kind": "terminal", "terminal": {"kind": "session", "machine": "machine_2", "agent": {"name": "velocity", "id": "mem_20805"}}}}),
                serde_json::json!({"kind": "terminal", "pane": {"kind": "terminal", "terminal": {"kind": "shell", "machine": "machine_4", "folder": "~/vel29"}}}),
            ]
        );

        // Show Terminal from the thread panel: the terminal it would open is in a panel, so that panel takes the keys
        root.update_in(cx, |r, window, cx| {
            let thread = r.panels.active_tile().expect("the thread panel");
            r.panels.tiles.focus(thread);
            r.enter_panel(false, window, cx);
        });
        act(&root, cx, "view.terminal");
        root.read_with(cx, |r, _| assert!(r.terminals.beside_pane().is_none(), "not beside the thread as well"));
        cx.update(|window, cx| assert!(crate::terminals::Terminals::focused(window, cx), "a terminal panel has the keys"));
        let focused = root.read_with(cx, |r, _| r.panels.tiles.focused);
        let has = root.read_with(cx, |r, cx| match r.panels.focused_panel() {
            Some(Panel::Terminal(v, _)) => v.read(cx).shows(cx),
            _ => None,
        });
        assert!(has.is_some(), "the focused panel ({focused}) is a terminal's");

        // the shell's program ends: its panel closes (on_exit close, app.toml's default)
        let n = root.read_with(cx, |r, _| r.panels.count());
        let shell = b.read_with(cx, |v, _| v.pane().cloned()).unwrap();
        shell.update(cx, |p, cx| p.ended(0, cx));
        draw(cx);
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), n - 1, "its panel closed");
            let shown = |r: &Root, v: &Entity<TerminalPanel>| {
                r.panels.tiles.leaves().iter().any(|t| matches!(t.content.key().and_then(|k| r.panels.held.get(&k)), Some(Panel::Terminal(o, _)) if o == v))
            };
            assert!(!shown(r, &b) && shown(r, &a));
        });

        // Done in the session's bar, then Esc in Open a terminal: the panel asks What goes here? again
        let session = a.read_with(cx, |v, _| v.pane().cloned()).unwrap();
        session.update_in(cx, |p, window, cx| p.run("terminal.done", window, cx));
        draw(cx);
        cx.update(|window, cx| a.update(cx, |v, cx| v.key(&key("escape"), window, cx)));
        draw(cx);
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.count(), n - 1);
            assert!(r.panels.picking(), "the panel is empty, asking what goes in it");
            assert!(!r.panels.tiles.leaves().iter().any(|t| matches!(t.content.key().and_then(|k| r.panels.held.get(&k)), Some(Panel::Terminal(..)))));
        });
    }

    /// Your terminal panes' settings from the board are the terminals' look from launch: the theme's colours and the
    /// opacity (Ghostty's background-opacity).
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_boards_terminal_settings_are_the_terminals_look(cx: &mut TestAppContext) {
        let board = next_board::fixture_with(|f| {
            f.terminal_config.opacity = 0.6;
            f.terminal_config.theme = "amber".into();
        });
        let (_root, cx) = open_on(cx, board);
        let look = cx.update(|_, cx| next_terminal::look(cx));
        assert_eq!(look.opacity, 0.6);
        assert_eq!(look.background, "#0a0600", "amber's terminal, not the day theme's");
        assert!(next_terminal::engine::config_text(&look).contains("background-opacity = 0.6"), "{}", next_terminal::engine::config_text(&look));
    }

    /// A right-click on a saved layout's button opens its menu (Swift's contextMenu): Save the Window Here makes it the
    /// window as it is now, under its own name and number; Delete takes it off, while there's another. Esc or a click
    /// elsewhere closes it; the accessibility tree opens it too (its button's ShowMenu) and clicks its items.
    #[gpui::test]
    fn a_layouts_menu_saves_the_window_there_or_deletes_it(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton};
        use next_ui::accesskit::{ActionRequest, TreeId};
        let (root, cx) = open(cx);
        let none = Modifiers::default();
        let rect = |cx: &mut VisualTestContext, id: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&id).copied());
        act(&root, cx, "panels.split_right");
        root.update(cx, |r, cx| assert!(r.save_layout("Review", None, cx)));
        act(&root, cx, "panels.split_down");
        draw(cx);
        let shape = |root: &Entity<Root>, cx: &mut VisualTestContext| root.update(cx, |r, cx| r.saved_panels(cx).tree.shape());
        let now = shape(&root, cx);
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.layouts.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Chat", "Review"]);
            assert_ne!(r.panels.layouts[0].tree.shape(), now);
        });

        // right-click Chat: its menu, with Delete as there's another
        let chat = rect(cx, A_LAYOUT0).expect("Chat's button").center();
        cx.simulate_mouse_down(chat, MouseButton::Right, none);
        cx.simulate_mouse_up(chat, MouseButton::Right, none);
        draw(cx);
        root.read_with(cx, |r, _| assert_eq!(r.panels.layout_menu, Some(0)));
        assert!(rect(cx, A_LAYOUT_MENU_DELETE).is_some(), "Delete, with two layouts");
        // Save the Window Here: Chat is the window now, still Chat and ⌃1
        let save = rect(cx, A_LAYOUT_MENU_SAVE).expect("Save the Window Here").center();
        cx.simulate_click(save, none);
        draw(cx);
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.layout_menu, None, "the menu closed");
            assert_eq!((r.panels.layouts[0].name.as_str(), r.panels.layouts[0].tree.shape()), ("Chat", now.clone()));
            assert_eq!(r.panels.current, Some(0));
            assert_eq!(r.panels.layouts.len(), 2);
        });
        assert!(rect(cx, A_LAYOUT_MENU_SAVE).is_none(), "and isn't drawn");

        // Esc closes it, and so does a click elsewhere
        cx.simulate_mouse_down(chat, MouseButton::Right, none);
        draw(cx);
        assert!(cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&Keystroke::parse("escape").unwrap(), window, cx))));
        root.read_with(cx, |r, _| assert_eq!(r.panels.layout_menu, None));
        cx.simulate_mouse_down(chat, MouseButton::Right, none);
        draw(cx);
        let away = rect(cx, A_PANELS).unwrap().center();
        cx.simulate_click(away, none);
        draw(cx);
        root.read_with(cx, |r, _| assert_eq!(r.panels.layout_menu, None));

        // from the accessibility tree: Review's menu, then Delete
        let req = |action, n: u64| ActionRequest { action, target_tree: TreeId::ROOT, target_node: NodeId(n), data: None };
        root.update(cx, |r, cx| assert!(next_ui::a11y::Screen::act(r, &req(A11yAction::ShowContextMenu, A_LAYOUT0 + 1), cx)));
        draw(cx);
        root.read_with(cx, |r, _| assert_eq!(r.panels.layout_menu, Some(1)));
        root.update(cx, |r, cx| assert!(next_ui::a11y::Screen::act(r, &req(A11yAction::Click, A_LAYOUT_MENU_DELETE), cx)));
        draw(cx);
        root.read_with(cx, |r, _| {
            assert_eq!(r.panels.layouts.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Chat"]);
            assert_eq!(r.panels.layout_menu, None);
        });
        // the last one: no Delete
        cx.simulate_mouse_down(chat, MouseButton::Right, none);
        draw(cx);
        assert!(rect(cx, A_LAYOUT_MENU_SAVE).is_some() && rect(cx, A_LAYOUT_MENU_DELETE).is_none(), "the last layout stays");
    }

    /// What goes here?'s Machines (the Mac app's Inbox panel on its Machines list): what's wrong first, with the keys;
    /// ↓ ↩ on a failed run opens its thread in the window's thread panel; ← gives the keys to the sidebar; kept as the
    /// Mac app keeps it.
    #[gpui::test]
    fn the_machines_row_shows_whats_wrong_and_opens_a_runs_thread(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        // somewhere other than the run's thread first
        root.update(cx, |r, _| {
            let other = r.board.borrow().channels().into_iter().map(|c| c.id).find(|c| c != "ch_28818");
            if let Some(t) = other {
                assert!(r.open_thread_found(&t));
            }
            r.area = Area::Thread;
        });
        assert_ne!(thread(&root, cx).as_deref(), Some("ch_28818"));
        act(&root, cx, "panels.split_right");
        for k in ["m", "a", "c", "h", "enter"] {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&Keystroke::parse(k).unwrap(), window, cx)));
        }
        draw(cx);
        let machines = root.read_with(cx, |r, _| match r.panels.focused_panel() {
            Some(Panel::Machines(v)) => v.clone(),
            _ => panic!("a Machines panel"),
        });
        cx.update(|window, cx| assert!(machines.read(cx).has_keys(window, cx), "the panel has the keys"));
        let window = root.read_with(cx, |r, _| r.window_id);
        let named = cx.update(|_, cx| next_ui::a11y::nodes(cx, window).iter().any(|(_, n)| n.label() == Some("Panel: Machines")));
        assert!(named, "the panel is named in the window's tree");
        // the first row is nixos offline; the next, a failed run in Planning
        cx.simulate_keystrokes("down enter");
        draw(cx);
        assert_eq!(thread(&root, cx).as_deref(), Some("ch_28818"), "the run's thread, in the window's thread panel");
        cx.update(|window, cx| machines.update(cx, |v, cx| v.take_keys(window, cx)));
        cx.simulate_keystrokes("left");
        draw(cx);
        root.read_with(cx, |r, _| assert_eq!(r.area, Area::Sidebar, "← to the sidebar"));
        let kept = root.read_with(cx, |r, cx| r.panels.tiles.leaves().iter().find_map(|t| r.panel_content(t, cx).filter(|c| c.get("list").is_some())));
        assert_eq!(kept.map(serde_json::Value::Object), Some(serde_json::json!({"kind": "inbox", "list": "machines"})));
    }

    /// What goes here?'s Pinned (the Mac app's Inbox panel on its Pinned list): your pins, newest first, with the keys;
    /// ↩ opens a pin's post in its thread (a side pin's side thread too, inside the thread's panel); j and ↩ the
    /// next; the panel is kept as the Mac app keeps it.
    #[gpui::test]
    fn the_pinned_row_lists_your_pins_and_opens_them_by_keys(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        act(&root, cx, "panels.split_right");
        for k in ["p", "i", "n", "n", "e", "d", "enter"] {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&Keystroke::parse(k).unwrap(), window, cx)));
        }
        draw(cx);
        let pinned = root.read_with(cx, |r, _| match r.panels.focused_panel() {
            Some(Panel::Pinned(v)) => v.clone(),
            _ => panic!("a Pinned panel"),
        });
        cx.update(|window, cx| assert!(pinned.focus_handle(cx).is_focused(window), "the panel has the keys"));
        let window = root.read_with(cx, |r, _| r.window_id);
        let named = cx.update(|_, cx| next_ui::a11y::nodes(cx, window).iter().any(|(_, n)| n.label() == Some("Panel: Pinned")));
        assert!(named, "the panel is named in the window's tree");
        assert_eq!(pinned.read_with(cx, |v, _| v.pins().first().map(|p| p.post.clone())).as_deref(), Some("post_37436"), "the newest pin first");
        cx.simulate_keystrokes("enter");
        draw(cx);
        root.read_with(cx, |r, _| {
            assert_eq!(r.current_thread().as_deref(), Some("ch_28818"));
            let at = r.post_ix.and_then(|i| r.board.borrow().posts("ch_28818").get(i).map(|p| p.id.clone()));
            assert_eq!(at.as_deref(), Some("post_37436"), "its post, selected");
            let inside: Vec<(String, String)> = r.panels.inside.values().map(|s| (s.thread.clone(), s.root.clone())).collect();
            assert_eq!(inside, [("ch_28818".to_string(), "post_37436".to_string())], "a side pin: its side thread, inside the thread's panel");
        });
        // back to the panel: j, ↩ opens the next, not a side pin
        cx.update(|window, cx| pinned.update(cx, |v, cx| v.take_keys(window, cx)));
        cx.simulate_keystrokes("j enter");
        draw(cx);
        root.read_with(cx, |r, _| {
            let at = r.post_ix.and_then(|i| r.board.borrow().posts("ch_28818").get(i).map(|p| p.id.clone()));
            assert_eq!(at.as_deref(), Some("post_30065"));
            assert!(r.status.is_empty(), "{}", r.status);
        });
        // kept as the Mac app keeps it
        let kept = root.read_with(cx, |r, cx| r.panels.tiles.leaves().iter().find_map(|t| r.panel_content(t, cx).filter(|c| c.get("list").is_some())));
        assert_eq!(kept.map(serde_json::Value::Object), Some(serde_json::json!({"kind": "inbox", "list": "pinned"})));
    }

    /// What goes here?'s Inbox, and Needs you from Today's ring (VEL-212: not a row of What goes here? now; the Mac
    /// app's Inbox panel on its own list and on Needs you): each opens its panel, named in the window's tree, kept as the
    /// Mac app keeps it, and comes back so from a layout.
    #[gpui::test]
    fn the_inbox_and_needs_you_rows_open_their_panels_kept_as_the_mac_app_keeps_them(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let pick = |word: &str, cx: &mut VisualTestContext| {
            act(&root, cx, "panels.split_right");
            for k in word.chars().map(|c| c.to_string()).chain(["enter".to_string()]) {
                cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&Keystroke::parse(&k).unwrap(), window, cx)));
            }
            draw(cx);
        };
        pick("inbox", cx);
        root.read_with(cx, |r, _| assert!(matches!(r.panels.focused_panel(), Some(Panel::Inbox)), "an Inbox panel: {}", r.status));
        root.read_with(cx, |r, _| assert!(!r.picker_rows("needs").iter().any(|row| row.kind == Kind::NeedsYou), "no Needs you row"));
        cx.update(|window, cx| root.update(cx, |r, cx| r.open_side_panel(sidebar::SidePanel::NeedsYou, window, cx)));
        draw(cx);
        root.read_with(cx, |r, _| assert!(matches!(r.panels.focused_panel(), Some(Panel::NeedsYou)), "a Needs you panel: {}", r.status));
        let window = root.read_with(cx, |r, _| r.window_id);
        for name in ["Panel: Inbox", "Panel: Needs you"] {
            let named = cx.update(|_, cx| next_ui::a11y::nodes(cx, window).iter().any(|(_, n)| n.label() == Some(name)));
            assert!(named, "{name}, in the window's tree");
        }
        let kept = |cx: &mut VisualTestContext| {
            root.read_with(cx, |r, cx| {
                r.panels.tiles.leaves().iter().filter_map(|t| r.panel_content(t, cx)).filter(|c| c.get("kind").and_then(Value::as_str) == Some("inbox")).map(Value::Object).collect::<Vec<_>>()
            })
        };
        let swift = [serde_json::json!({"kind": "inbox"}), serde_json::json!({"kind": "inbox", "list": "needs_you"})];
        assert_eq!(kept(cx), swift, "as PanelContent.list(.inbox) and .list(.needsYou)");
        // the window's panels put back from what was kept: the same two panels
        cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                let saved = r.saved_panels(cx);
                r.show_tree(&saved.tree, &saved.focused, None, window, cx);
            })
        });
        draw(cx);
        root.read_with(cx, |r, _| {
            let held: Vec<&Panel> = r.panels.tiles.leaves().iter().filter_map(|t| t.content.key().and_then(|k| r.panels.held.get(&k))).collect();
            assert_eq!(held.iter().filter(|p| matches!(p, Panel::Inbox)).count(), 1, "the Inbox, back");
            assert_eq!(held.iter().filter(|p| matches!(p, Panel::NeedsYou)).count(), 1, "Needs you, back");
        });
        assert_eq!(kept(cx), swift);
    }

    /// MB-1252: ⇧⌘K opens your todos alone beside what's there, with the keys on the first, and goes to that panel the next
    /// time; New Todo in it types there; ticked in it, Today open beside it shows it done, each with its own nodes; kept as
    /// the Mac app keeps a list.
    #[gpui::test]
    fn the_todos_panel_opens_by_its_key_and_shares_todays_todos(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        cx.update(|window, cx| root.update(cx, |r, cx| r.open_side_panel(sidebar::SidePanel::Today, window, cx)));
        let key = |k: &str, cx: &mut VisualTestContext| {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&Keystroke::parse(k).unwrap(), window, cx)));
            draw(cx);
        };
        key("cmd-shift-k", cx);
        let v = root.read_with(cx, |r, _| match r.panels.focused_panel() {
            Some(Panel::Todos(v)) => v.clone(),
            _ => panic!("no Todos panel: {}", r.status),
        });
        assert!(cx.update(|window, cx| v.read(cx).has_keys(window, cx)), "the keys on it");
        let panels = root.read_with(cx, |r, _| r.panels.count());
        key("cmd-shift-k", cx);
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), panels, "the one open");

        let first = v.read_with(cx, |v, _| v.todos()[0].id.clone());
        v.update(cx, |v, cx| v.tick(&first, cx));
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        let done = |v: &Entity<next_today::TodayView>, cx: &mut VisualTestContext| v.read_with(cx, |v, _| v.todos().iter().any(|i| i.id == first && i.done));
        let today = root.read_with(cx, |r, _| r.today.clone());
        assert!(done(&v, cx) && done(&today, cx), "one list");

        let window = root.read_with(cx, |r, _| r.window_id);
        let boxes = cx.update(|_, cx| next_ui::a11y::nodes(cx, window).iter().filter(|(_, n)| n.author_id() == Some(&format!("pane-check-todos-{first}"))).count());
        assert_eq!(boxes, 2, "its row in both panels, in the window's tree");

        act(&root, cx, "today.add_todo");
        assert!(cx.update(|window, cx| v.read(cx).typing(window, cx)), "New Todo types here, not in Today");
        let kept = root.read_with(cx, |r, cx| r.panels.tiles.leaves().iter().find_map(|t| r.panel_content(t, cx).filter(|c| c.get("list").is_some())));
        assert_eq!(kept.map(serde_json::Value::Object), Some(serde_json::json!({"kind": "inbox", "list": "todos"})));
    }

    /// The sidebar's Pinned and Machines rows (the Mac app's panel rows): clicked in the accessibility tree, the panel
    /// opens on the next draw; from a screen (Traces) the window first goes back to its panels; a click on the row again
    /// brings that panel forward. Looking at Machines is kept beside the panels, so its failed runs stay seen next launch.
    #[gpui::test]
    fn the_sidebars_panel_rows_open_by_clicks_from_a_screen_and_machines_seen_is_kept(cx: &mut TestAppContext) {
        use next_ui::accesskit::{ActionRequest, TreeId};
        let f = temp("seen");
        let seen = f.with_file_name("machines_seen_at");
        let _ = std::fs::remove_file(&seen);
        let (root, cx) = open(cx);
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f.clone()), window, cx)));
        root.update(cx, |r, _| r.open_place(Place::Traces));
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.shows_view()), "on the Traces screen");
        let row = |root: &Entity<Root>, cx: &mut VisualTestContext, t: &str| root.read_with(cx, |r, _| r.rows.iter().position(|x| x.title() == t)).unwrap();
        let click = |n: usize| ActionRequest { action: A11yAction::Click, target_tree: TreeId::ROOT, target_node: NodeId(super::super::A_SIDE_ROW + n as u64), data: None };
        let pinned = row(&root, cx, "Pinned");
        root.update(cx, |r, cx| assert!(next_ui::a11y::Screen::act(r, &click(pinned), cx)));
        draw(cx);
        root.read_with(cx, |r, _| {
            assert!(!r.shows_view(), "back to the panels");
            assert!(matches!(r.panels.focused_panel(), Some(Panel::Pinned(_))), "a Pinned panel, focused");
            assert_eq!(r.panels.count(), 2);
        });
        // Machines by a click on its row, then Pinned's again: brought forward, not another
        let machines = row(&root, cx, "Machines");
        let at = root.read_with(cx, |r, _| r.rows[machines].clone());
        assert!(matches!(at, sidebar::Row::Panel { badge: Some(3), .. }), "{at:?}");
        root.update(cx, |r, cx| assert!(next_ui::a11y::Screen::act(r, &click(machines), cx)));
        draw(cx);
        root.read_with(cx, |r, _| assert!(matches!(r.panels.focused_panel(), Some(Panel::Machines(_)))));
        root.update(cx, |r, cx| assert!(next_ui::a11y::Screen::act(r, &click(pinned), cx)));
        draw(cx);
        root.read_with(cx, |r, _| {
            assert!(matches!(r.panels.focused_panel(), Some(Panel::Pinned(_))));
            assert_eq!(r.panels.count(), 3, "Pinned, Machines and the thread");
        });
        // looked at: kept beside the panels, and read back by the next launch
        root.update(cx, |r, cx| r.sync_board(cx));
        let at = root.read_with(cx, |r, _| r.machines_seen_at);
        assert!(at > 0);
        assert_eq!(std::fs::read_to_string(&seen).ok().as_deref(), Some(at.to_string().as_str()));
        assert!(matches!(root.read_with(cx, |r, _| r.rows[machines].clone()), sidebar::Row::Panel { badge: Some(2), .. }));
        assert_eq!(Store::File(f.clone()).seen_at(), at);
        let _ = std::fs::remove_file(&seen);
    }

    /// The sidebar's Inbox and Needs you rows open their lists in panels, as the Mac app's (`panelRow(.list(.inbox))`):
    /// clicked, each opens beside the thread with the keys; ↩ on Inbox's row again brings that panel forward, not
    /// another; the middle column stays where it was.
    #[gpui::test]
    fn the_sidebars_inbox_and_needs_you_rows_open_their_panels(cx: &mut TestAppContext) {
        use next_ui::accesskit::{ActionRequest, TreeId};
        let f = temp("inbox-rows");
        let (root, cx) = open(cx);
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f.clone()), window, cx)));
        draw(cx);
        let place = root.read_with(cx, |r, _| r.place.clone());
        let row = |root: &Entity<Root>, cx: &mut VisualTestContext, t: &str| root.read_with(cx, |r, _| r.rows.iter().position(|x| x.title() == t)).unwrap();
        let click = |n: usize| ActionRequest { action: A11yAction::Click, target_tree: TreeId::ROOT, target_node: NodeId(super::super::A_SIDE_ROW + n as u64), data: None };
        let inbox = row(&root, cx, "Inbox");
        root.update(cx, |r, cx| assert!(next_ui::a11y::Screen::act(r, &click(inbox), cx)));
        draw(cx);
        root.read_with(cx, |r, _| {
            assert!(matches!(r.panels.focused_panel(), Some(Panel::Inbox)), "an Inbox panel, focused");
            assert_eq!(r.panels.count(), 2, "beside the thread");
            assert_eq!(r.area, Area::Thread, "with the keys");
        });
        let needs = row(&root, cx, "Needs you");
        root.update(cx, |r, cx| assert!(next_ui::a11y::Screen::act(r, &click(needs), cx)));
        draw(cx);
        root.read_with(cx, |r, _| {
            assert!(matches!(r.panels.focused_panel(), Some(Panel::NeedsYou)), "a Needs you panel, focused");
            assert_eq!(r.panels.count(), 3);
        });
        // ↩ on Inbox's row: the Inbox panel there comes forward
        root.update_in(cx, |r, window, cx| {
            r.area = Area::Sidebar;
            r.cursor = inbox;
            assert!(r.run("sidebar.open", window, cx), "↩ on the row");
        });
        draw(cx);
        root.read_with(cx, |r, _| {
            assert!(matches!(r.panels.focused_panel(), Some(Panel::Inbox)), "↩: the Inbox panel, brought forward");
            assert_eq!(r.panels.count(), 3, "not another");
            assert_eq!(r.place, place, "the middle column stays");
        });
        let _ = std::fs::remove_file(&f);
    }

    /// A launch opens its sidebar on the items the last one read from your settings, while the board hasn't read them
    /// yet; once it has, yours show and are kept for the next launch.
    #[gpui::test]
    fn the_sidebar_opens_on_its_kept_items_until_your_settings_are_read(cx: &mut TestAppContext) {
        // a folder of its own: other tests keep their sidebar beside their panels in the temp folder
        let dir = std::env::temp_dir().join(format!("next-panels-sidebar-kept-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("panels.json");
        let kept = ["today", "needs_you", "inbox", "pinned", "machines", "board"].map(String::from);
        Store::File(f.clone()).set_sidebar_items(&kept);
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        fixture.borrow_mut().loads.insert("config".into(), next_board::ListLoad::Loading);
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = open_on(cx, board);
        cx.update(|window, cx| root.update(cx, |r, cx| r.restore_panels(Store::File(f.clone()), window, cx)));
        let top = |root: &Entity<Root>, cx: &mut VisualTestContext| {
            let rows = root.read_with(cx, |r, _| r.rows.clone());
            rows.iter().take_while(|x| !matches!(x, sidebar::Row::Heading { .. })).map(|x| x.title().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(top(&root, cx), ["Today", "Needs you", "Inbox", "Pinned", "Machines"], "the kept items before GetConfig");
        // GetConfig answers: the board's own (the fixture's every row), shown and kept
        fixture.borrow_mut().loads.remove("config");
        root.update(cx, |r, _| r.refresh_rows());
        assert_eq!(top(&root, cx).len(), 11, "{:?}", top(&root, cx));
        assert_eq!(Store::File(f.clone()).sidebar_items(), Some(fixture.borrow().sidebar_items.clone()), "kept for the next launch");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The sidebar's footer (the Mac app's MacStatusFooter): Mac online while this Mac's node is, its name a button to
    /// Machines; with no node set up here, Mac offline and nothing to open.
    #[gpui::test]
    fn the_sidebars_footer_says_whether_this_mac_is_online_and_opens_machines(cx: &mut TestAppContext) {
        use next_ui::accesskit::{ActionRequest, TreeId};
        let (root, cx) = open(cx);
        let window = root.read_with(cx, |r, _| r.window_id);
        let label = |cx: &mut VisualTestContext, id: u64| {
            cx.update(|_, cx| next_ui::a11y::nodes(cx, window).iter().find(|(n, _)| n.0 == id).and_then(|(_, n)| n.label().map(str::to_string)))
        };
        draw(cx);
        assert_eq!(label(cx, super::super::A_SIDE_MAC).as_deref(), Some("Mac offline"), "no node set up here");
        root.update(cx, |r, _| {
            r.machine_here = Some("mac-m4".into());
            r.refresh_rows();
        });
        draw(cx);
        assert_eq!(label(cx, super::super::A_SIDE_MAC).as_deref(), Some("Mac online: mac-m4 in Machines"));
        assert_eq!(label(cx, super::super::A_SIDE_LIVE), None, "the fixture's live");
        let click = ActionRequest { action: A11yAction::Click, target_tree: TreeId::ROOT, target_node: NodeId(super::super::A_SIDE_MAC), data: None };
        root.update(cx, |r, cx| assert!(next_ui::a11y::Screen::act(r, &click, cx)));
        draw(cx);
        root.read_with(cx, |r, _| assert!(matches!(r.panels.focused_panel(), Some(Panel::Machines(_))), "Machines, with the keys"));
        // nixos's name: its node is offline in the fixture
        root.update(cx, |r, _| {
            r.machine_here = Some("nixos".into());
            r.refresh_rows();
        });
        draw(cx);
        assert_eq!(label(cx, super::super::A_SIDE_MAC).as_deref(), Some("Mac offline: nixos in Machines"));
        // your avatar (the fixture's you, @james): Settings, on Account. A test window can't open Settings (no platform
        // view for its accessibility), so this reads the ask; keys-smoke's g_settings_from_your_avatar opens the window
        assert_eq!(label(cx, super::super::A_SIDE_ME).as_deref(), Some("Signed in as James (@james): Settings \u{203a} Account"));
        assert_eq!(root.read_with(cx, |r, _| r.settings_asked), None);
        let click = ActionRequest { action: A11yAction::Click, target_tree: TreeId::ROOT, target_node: NodeId(super::super::A_SIDE_ME), data: None };
        root.update(cx, |r, cx| assert!(next_ui::a11y::Screen::act(r, &click, cx)));
        assert_eq!(root.read_with(cx, |r, _| r.settings_asked), Some(next_settings::pages::Page::Account), "Settings, on Account");
        // and a click on the face, as the mouse's: the same ask
        root.update(cx, |r, _| r.settings_asked = None);
        let face = root.read_with(cx, |r, _| r.rects.borrow().get(&super::super::A_SIDE_ME).copied()).expect("the avatar is drawn");
        cx.simulate_click(face.center(), gpui::Modifiers::none());
        assert_eq!(root.read_with(cx, |r, _| r.settings_asked), Some(next_settings::pages::Page::Account), "a click: Settings, on Account");
    }

    #[gpui::test]
    fn a_panes_controls_work_by_keys_and_clicks_in_a_panel_of_its_own(cx: &mut TestAppContext) {
        use next_board::PaneInput;
        use next_ui::accesskit::{ActionRequest, TreeId};
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (root, cx) = open_on(cx, fx.clone());
        let window = root.read_with(cx, |r, _| r.window_id);
        let by_id = |cx: &mut VisualTestContext, id: &str| {
            cx.update(|_, cx| next_ui::a11y::nodes(cx, window).into_iter().find(|(_, n)| n.author_id() == Some(id)).map(|(i, _)| i))
        };
        let focused_id = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                let f = next_ui::a11y::focused(cx, window);
                next_ui::a11y::nodes(cx, window.window_handle().window_id())
                    .into_iter()
                    .find(|(i, _)| *i == f)
                    .and_then(|(_, n)| n.author_id().map(str::to_string))
                    .unwrap_or_default()
            })
        };
        let tab_to = |cx: &mut VisualTestContext, id: &str| {
            for _ in 0..12 {
                if focused_id(cx) == id {
                    return;
                }
                cx.simulate_keystrokes("tab");
                draw(cx);
            }
            panic!("Tab never reached {id}");
        };
        // ⌘D's empty panel, then "release" and ↩ in its picker: the fixture's Release 18
        act(&root, cx, "panels.split_right");
        let key = |k: &str| Keystroke::parse(k).unwrap();
        for k in ["r", "e", "l", "e", "a", "s", "e", "enter"] {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&key(k), window, cx)));
        }
        draw(cx);
        let panes = root.read_with(cx, |r, _| match r.panels.focused_panel() {
            Some(Panel::Pane(v, _)) => v.clone(),
            _ => panic!("a pane panel"),
        });
        cx.update(|window, cx| assert!(panes.focus_handle(cx).is_focused(window), "the panel has the keys"));
        let click = |n: NodeId| ActionRequest { action: A11yAction::Click, target_tree: TreeId::ROOT, target_node: n, data: None };
        assert!(by_id(cx, "pane-button-go-ship").is_some(), "Release 18's controls are in the tree");
        // Tab goes round its 11 controls (the checklist's add field and the two tabs among them), never stopping on the
        // credential
        let mut stops = vec![];
        for _ in 0..12 {
            cx.simulate_keystrokes("tab");
            draw(cx);
            stops.push(focused_id(cx));
        }
        assert!(stops.iter().all(|s| s.starts_with("pane-") && s != "pane-credential-token"), "{stops:?}");
        assert_eq!(stops[..11].iter().collect::<std::collections::HashSet<_>>().len(), 11, "{stops:?}");
        assert_eq!(stops[0], stops[11], "and round again: {stops:?}");
        // an action: Tab to Ship, ↩ taps it
        tab_to(cx, "pane-button-go-ship");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::Tap { block: "go".into(), value: "ship".into() })]);
        // a form: Tab to its note, type, ↩ in the box sends it
        tab_to(cx, "pane-field-form-note");
        cx.simulate_input("ship it");
        cx.simulate_keystrokes("enter");
        draw(cx);
        let sent = fx.borrow().pane_inputs.last().cloned();
        let Some((pane, PaneInput::Submit { block, values })) = sent else { panic!("a submit: {sent:?}") };
        assert_eq!((pane.as_str(), block.as_str(), values["note"].as_str()), ("pane_6", "form", Some("ship it")));
        // a click on the credential, through the tree, does nothing
        let cred = by_id(cx, "pane-credential-token").expect("the credential's node");
        let before = fx.borrow().pane_inputs.len();
        cx.update(|window, cx| next_ui::a11y::perform(cx, window, click(cred)));
        assert_eq!(fx.borrow().pane_inputs.len(), before);
    }

    /// VEL-189: the sidebar's Extensions, ⇧⌘X, an extension's link and What goes here? open the manager, one panel of it,
    /// with the keys; it's kept on its page; a pane it opens is a panel of its own.
    #[gpui::test]
    fn the_extensions_row_opens_the_manager(cx: &mut TestAppContext) {
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (root, cx) = open_on(cx, fx.clone());
        let manager = |cx: &mut VisualTestContext| {
            root.read_with(cx, |r, _| match r.panels.focused_panel() {
                Some(Panel::Extensions(v)) => v.clone(),
                _ => panic!("the extensions manager"),
            })
        };
        let before = root.read_with(cx, |r, _| r.panels.count());
        act(&root, cx, "go.extensions");
        let v = manager(cx);
        cx.update(|window, cx| assert!(v.read(cx).field.focus_handle(cx).is_focused(window), "typing into its search"));
        let window = root.read_with(cx, |r, _| r.window_id);
        let has = |cx: &mut VisualTestContext, id: &str| cx.update(|_, cx| next_ui::a11y::nodes(cx, window).iter().any(|(_, n)| n.author_id() == Some(id)));
        assert!(has(cx, "extension-resolve"), "its rows are in the window's tree");
        act(&root, cx, "go.extensions");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), before + 1, "the one open comes forward");
        // a link to one: its page, kept for the next launch
        root.update(cx, |r, cx| assert!(r.open_link("pointman://extensions/pointman-ai/desktop", cx)));
        draw(cx);
        draw(cx);
        let v = manager(cx);
        assert!(v.read_with(cx, |v, _| v.zone == next_extensions::Zone::Page && v.at.as_deref() == Some("desktop")));
        let kept = root.update(cx, |r, cx| r.saved_panels(cx).tree.leaves()[1].content.clone().map(serde_json::Value::Object));
        assert_eq!(kept, Some(serde_json::json!({"kind": "extensions", "listing": "pointman-ai/desktop"})), "as Swift keeps it");
        root.update(cx, |r, cx| assert!(r.open_link("pm:extension:not-here", cx)));
        draw(cx);
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "not-here isn't in this workspace");
        // its pane, in a panel of its own
        let spec = serde_json::json!({"extension": "release", "open": "release", "target": {}, "id": "pane_6"});
        v.update(cx, |_, cx| cx.emit(next_extensions::ManagerEvent::OpenPane(spec.as_object().unwrap().clone())));
        draw(cx);
        root.read_with(cx, |r, _| assert!(matches!(r.panels.focused_panel(), Some(Panel::Pane(..))), "a panel of its own, with the keys"));
        // ← from its list: the sidebar has the keys
        v.update(cx, |_, cx| cx.emit(next_extensions::ManagerEvent::Left));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.area), Area::Sidebar);
    }

    #[test]
    fn the_picker_finds_by_what_is_typed_and_keeps_each_row_s_number() {
        let found = |q: &str| Panels::rows(q).iter().map(|r| (r.0, r.2)).collect::<Vec<_>>();
        // best first, as KeyPicker.score: a title that starts with it before one with it inside (Telemetry, "tr")
        assert_eq!(found("tr"), [(4, "Traces"), (8, "Telemetry")]);
        assert_eq!(found("ne"), [(1, "Channel"), (6, "Pinned"), (9, "Machines")], "equals in the list's order; no Needs you (VEL-212)");
        assert_eq!(found("work"), [(7, "Workflows")], "a row keeps its number");
        assert_eq!(found("term"), [(10, "Terminal")], "past the nine, found by typing");
        assert_eq!(found("chan"), [(1, "Channel")]);
        assert_eq!(Panels::rows("").len(), ROWS.len());
        assert_eq!(roomy_axis(800., 400.), Axis::H);
        assert_eq!(roomy_axis(300., 700.), Axis::V);
    }
}

/// A panel picked up by its bar.
pub struct PanelDrag(pub TileId);

/// What a divider's drag carries: its split's path from the root.
pub struct PanelDivider(pub Vec<bool>);

/// a divider's width (the gap between panels, PanelsView.swift's 6 pt), in rems: what you grab
pub const DIVIDER_REMS: f32 = 0.375;

/// What follows the pointer while a panel is dragged (PanelMoveOverlay): its strip, its title on the surface, in the
/// accent's ring, with a shadow.
pub struct PanelDragView(String, &'static str);

impl gpui::Render for PanelDragView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        div()
            .relative()
            // a file's Mac view it's dragged over comes off while it's there (VEL-147)
            .children(crate::terminals::Terminals::cover())
            .flex()
            .items_center()
            .w(pt(300.))
            .h(pt(Parts::PANEL_STRIP))
            .px(pt(Space::S))
            .rounded(pt(Radius::CARD))
            .border(gpui::px(Parts::KEYS_EDGE))
            .border_color(p.accent)
            .bg(p.surface)
            .shadow_lg()
            .gap(pt(Space::S))
            .typed(TypeStyle::Callout, &p)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(p.text)
            .child(icon(self.1).color(p.dim))
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(self.0.clone()))
    }
}
