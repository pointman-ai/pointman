//! The Swift app's sizes, by their Swift names: Tokens.swift's `Space`, `Radius` and `Fill`, Type.swift's text styles
//! (the Mac's sizes), and the window's own sizes from MainWindow.swift. Values are Swift's points; `pt()` makes one a
//! rem (16 px at 100%), so the whole-app zoom still scales it. Add a token here, with the Swift file it comes from,
//! before using a new size in a view.
//!
//! ```ignore
//! use next_theme::tokens::{Radius, Space, TypeStyle, Typed, pt};
//! div().px(pt(Space::M)).rounded(pt(Radius::CONTROL)).typed(TypeStyle::Caption, p)
//! ```

use std::borrow::Cow;

use gpui::{AbsoluteLength, Background, FontWeight, Rems, Rgba, Styled, linear_color_stop, linear_gradient, px, relative, rems};

use crate::theme::{Font, Palette};

/// One of Swift's points as a rem: at 100% zoom a rem is 16 px, and the zoom is the rem size (zoom.rs).
pub fn pt(points: f32) -> Rems {
    rems(points / 16.)
}

/// Spacing steps (Tokens.swift `Space`): 4, 8, 12, 16, 24, and 32 between sections.
pub struct Space;
impl Space {
    /// the tightest: a panel's bar too narrow for its buttons at their spacing closes its edges and gaps to this
    pub const XXS: f32 = 2.;
    pub const XS: f32 = 4.;
    pub const S: f32 = 8.;
    pub const M: f32 = 12.;
    pub const L: f32 = 16.;
    pub const XL: f32 = 24.;
    /// the gap between sections
    pub const XXL: f32 = 32.;
}

/// Corner radii (Tokens.swift `Radius`).
pub struct Radius;
impl Radius {
    /// small labels and key caps
    pub const CHIP: f32 = 6.;
    /// buttons, option rows, thumbnails, a list's picked row
    pub const CONTROL: f32 = 8.;
    /// cards: Needs you, results, decisions, working, sync; the keys' edge round a column
    pub const CARD: f32 = 12.;
    /// the reply box
    pub const PANEL: f32 = 16.;
}

/// An opacity that's one value by day and another by night (Tokens.swift `Lit`, brand v2's lit fills).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lit {
    pub day: f32,
    pub night: f32,
}

impl Lit {
    /// its value in the palette's scheme
    pub fn of(self, p: &Palette) -> f32 {
        if p.dark { self.night } else { self.day }
    }
}

/// A colour at an opacity, as Swift's `.opacity(_:)`: `alpha(p.accent, Fill::CHIP)`.
pub fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a: c.a * a, ..c }
}

/// Opacities for tints (Tokens.swift `Fill`): `alpha(p.accent, Fill::CHIP)`.
pub struct Fill;
impl Fill {
    /// a card's background
    pub const CARD: f32 = 0.07;
    /// a card's border
    pub const EDGE: f32 = 0.3;
    /// a label's or a chip's background; a list's picked row
    pub const CHIP: f32 = 0.15;
    /// a post you pinned, behind it in threads and side threads
    pub const PINNED: f32 = 0.10;
    /// lit: the Needs you card and rows, in the alert
    pub const NEEDS_CARD: Lit = Lit { day: 0.06, night: 0.11 };
    /// lit: their edge, in the alert
    pub const NEEDS_EDGE: Lit = Lit { day: 0.30, night: 0.42 };
    /// lit: @you in a post, a chip in the alert (its edge at EDGE)
    pub const MENTION: Lit = Lit { day: 0.12, night: 0.20 };
    /// Asked of you's rows in the Inbox, in warm
    pub const ASKED_CARD: f32 = 0.12;
    /// and their edge
    pub const ASKED_EDGE: f32 = 0.45;
    /// the post a jump landed on, as it lands: a flash of the highlight
    pub const PULSE: f32 = 0.28;
    /// a chart's grid lines
    pub const GRID: f32 = 0.06;
    /// a row under the pointer, or picked out, in a chart
    pub const HOVER: f32 = 0.05;
    /// what's done, in a chart
    pub const MUTED: f32 = 0.22;
    /// how far along it is, filled in a bar of its colour
    pub const PROGRESS: f32 = 0.4;
    /// an icon button under the pointer (Tokens.swift HoverTarget: the text colour at 0.08)
    pub const HOVER_TARGET: f32 = 0.08;
    /// lit: the sidebar's card, the highlight over the sky (the Mac app's stills: FBFBFB on white by day, 121212 on
    /// black by night, as Next's stills measure them: a window's midtones come out a little lighter than drawn)
    pub const SIDEBAR: Lit = Lit { day: 0.02, night: 0.055 };
    /// lit: its rim, in white over the card (by day white, by night 424242 fading to 303030)
    pub const SIDEBAR_RIM: Lit = Lit { day: 1.0, night: 0.125 };
    /// lit: its shadow, in black (by day 3% darker at its sides, more under it)
    pub const SIDEBAR_SHADOW: Lit = Lit { day: 0.1, night: 0.24 };
    /// lit: a toolbar item's glass (macOS 26 draws it; nothing in Tokens.swift), an opaque grey this light (the Mac
    /// app's stills: FFFFFF by day, 1C1C1C by night)
    pub const GLASS: Lit = Lit { day: 1., night: 28. / 255. };
    /// lit: its hairline, in the text colour
    pub const GLASS_EDGE: Lit = Lit { day: 0.05, night: 0.14 };
    /// lit: its soft shadow, in black: by day only
    pub const GLASS_SHADOW: Lit = Lit { day: 0.08, night: 0. };
    /// lit: the sidebar's search field, the highlight over the card (EDEDED by day, 3B3B3B by night)
    pub const SEARCH_FIELD: Lit = Lit { day: 0.06, night: 0.14 };
    /// lit: `.bar`, the material behind the search's toolbar and chips (SearchResultsView's top inset), the highlight
    /// over the sky (the Mac app's stills: 1E1E1E on black by night; by day F8F8F8 on F7F7F7, a level lighter than the
    /// sky where the day's highlight darkens, so none)
    pub const BAR: Lit = Lit { day: 0., night: 0.09 };
    /// the ⌘K bar's hairline, in the edge colour, and its keycap's fill, in the highlight (VEL-75 b)
    pub const SEARCH_BAR_EDGE: f32 = 0.6;
    pub const KEYCAP: f32 = 0.08;
    /// lit: a keyboard hint's keycap, in the text colour (MB-1242)
    pub const HINT_CAP: Lit = Lit { day: 0.08, night: 0.12 };
    /// the selected post's band, in the mark's colour: at the words' leading edge, and at their end (MB-1242)
    pub const ROW_LIGHT: (f32, f32) = (0.34, 0.14);
    /// and while the keys are elsewhere: half as strong
    pub const ROW_AWAY: (f32, f32) = (0.18, 0.07);
    /// a field's focus ring while it has the keys in a key window, in the accent (AppKit's keyboard focus indicator)
    pub const FOCUS_RING: f32 = 0.45;
}

/// The one status card's fill and edge (Tokens.swift `statusCard`): a light tint of what it's about and a border, at
/// `Radius::CARD`; half as strong once it's settled (`quiet`), Needs you's stronger tint and edge while it waits on you
/// (`lit`).
pub fn status_card(tone: Rgba, quiet: bool, lit: bool, p: &Palette) -> (Rgba, Rgba) {
    if lit {
        (alpha(tone, Fill::NEEDS_CARD.of(p)), alpha(tone, Fill::NEEDS_EDGE.of(p)))
    } else if quiet {
        (alpha(tone, Fill::CARD / 2.), alpha(tone, Fill::EDGE / 2.))
    } else {
        (alpha(tone, Fill::CARD), alpha(tone, Fill::EDGE))
    }
}

/// A workflow graph's port types (Tokens.swift `PortHue`), in their fixed order.
pub const PORT_TYPES: [&str; 9] = ["text", "number", "record", "list", "handle", "post", "time", "bool", "any"];

/// A port type's hue, the same on every node, wire and key, by day and by night (Tokens.swift `PortHue.of`); `any` and
/// a type it doesn't know: the secondary text's.
pub fn port_hue(kind: &str, p: &Palette) -> Rgba {
    let (day, night): (u32, u32) = match kind {
        "text" => (0x2A78D6, 0x3987E5),
        "number" => (0xEB6834, 0xD95926),
        "record" => (0x1BAF7A, 0x199E70),
        "list" => (0xEDA100, 0xC98500),
        "handle" => (0xE87BA4, 0xD55181),
        "post" => (0x008300, 0x008300),
        "time" => (0x6250D6, 0x9085E9),
        "bool" => (0xE34948, 0xE66767),
        _ => return p.dim,
    };
    gpui::rgba(((if p.dark { night } else { day }) << 8) | 0xFF)
}

/// A reference's pill colour by what it is (Format.swift PillText.color): the system hue by night, a deeper step of it by
/// day so its label reads on its tint. A kind it doesn't know (and a workflow that's off): grey.
pub fn pill_color(kind: &str, p: &Palette) -> Rgba {
    let (night, day): (&str, u32) = match kind {
        "pr" | "merged" => ("purple", 0x893CB4),
        "issue" | "open" => ("green", 0x1A7F37),
        "commit" => ("orange", 0xBC4C00),
        "file" | "folder" | "ref" => ("blue", 0x0969DA),
        "branch" | "release" | "run" | "workflow" => ("teal", 0x0E7682),
        "closed" => ("red", 0xCF222E),
        "pending" => ("yellow", 0x9A6700),
        "extension" => ("indigo", 0x5856D6),
        _ => ("gray", 0x57606A),
    };
    if p.dark { crate::theme::system(night, true).unwrap_or(p.dim) } else { gpui::rgba((day << 8) | 0xFF) }
}

/// Fixed sizes of the parts every screen shares (Tokens.swift's views, MainWindow.swift).
pub struct Parts;
impl Parts {
    /// the one unread dot (UnreadDot) and a status dot (StatusDot)
    pub const DOT: f32 = 8.;
    /// a count badge's padding (CountBadge): across, and up and down
    pub const BADGE_X: f32 = 6.;
    pub const BADGE_Y: f32 = 2.;
    /// an icon button's least target (HoverTarget)
    pub const HOVER_TARGET: f32 = 24.;
    /// the keys' edge round the column that has them (KeysEdge): its line, and how far in from the column's edge
    pub const KEYS_EDGE: f32 = 1.5;
    pub const KEYS_EDGE_INSET: f32 = 2.;
    /// the gap round and between panels (PanelsView.swift `gap`)
    pub const PANEL_GAP: f32 = 6.;
    /// a panel's strip, a picker's field and rows, the panels' status line (PanelsView.swift: height 30)
    pub const PANEL_STRIP: f32 = 30.;
    /// a panel's number in its bar: its badge's least width and height
    pub const PANEL_BADGE: f32 = 16.;
    /// the most a panel kind's symbol takes in its bar (a symbol at Body size)
    pub const BAR_ICON: f32 = 24.;
}

/// The window's shell: its toolbar, columns, sidebar and foot (MainWindow.swift's BoardSplitView and Sidebar).
pub struct Shell;
impl Shell {
    /// the title bar and toolbar over the columns: "52 pt of sky" (MainWindow.swift, panelsReachTop)
    pub const TOOLBAR: f32 = 52.;
    /// the traffic lights: where GPUI puts the close button, from the window's top left (TitlebarOptions). The Mac app's
    /// are in its sidebar's card, the first centred 25.75 pt across and down, in line with the toolbar's buttons (its
    /// stills: 10 pt right of and below AppKit's place for them in a window with no toolbar)
    pub const LIGHTS: (f32, f32) = (19., 19.);
    /// the room the leftmost column's band leaves at its start for the traffic lights: past the third, and 10 pt more
    pub const LIGHTS_ROOM: f32 = 90.;
    /// the sidebar's width: least, ideal, most. Its card's width: the card is in from the window's top, left and bottom
    /// by `SIDEBAR_INSET` (macOS 26's sidebar, a card of glass on the window; the Mac app's stills), and the list starts
    /// at its right edge
    pub const SIDEBAR_MIN: f32 = 180.;
    pub const SIDEBAR: f32 = 220.;
    pub const SIDEBAR_MAX: f32 = 280.;
    pub const SIDEBAR_INSET: f32 = 8.;
    /// the sidebar card's corners
    pub const SIDEBAR_RADIUS: f32 = 16.;
    /// the list's width: least, ideal, most
    pub const LIST_MIN: f32 = 260.;
    pub const LIST: f32 = 320.;
    pub const LIST_MAX: f32 = 420.;
    /// the thread's least width
    pub const DETAIL_MIN: f32 = 400.;
    /// a sidebar row's height: on the spacing steps, near the Extensions pane's rail rather than AppKit's 32 pt
    pub const SIDEBAR_ROW: f32 = Space::XL + Space::XS;
    /// a sidebar row's icon column (SidebarChannelRow's 18 pt symbol or avatar) and the gap after it
    pub const SIDEBAR_ICON: f32 = 18.;
    pub const SIDEBAR_GAP: f32 = 8.;
    /// a heading's gap (SidebarHeadingRow), and a channel's indent in a group
    pub const HEADING_GAP: f32 = 6.;
    pub const GROUP_INDENT: f32 = 14.;
    /// a list's picked row, in from the list's sides (PickedRowBackground: where AppKit drew its own)
    pub const ROW_INSET: f32 = 10.;
    /// a sidebar row's content, in from its picked row's edges (the Mac app's stills, measured): a `Label` row's (a
    /// place, a panel, a project) icon column; a channel's or DM's (SidebarChannelRow), a heading's and Direct
    /// messages'; and the badge's or chevron's end
    pub const LABEL_LEAD: f32 = 10.5;
    pub const CHANNEL_LEAD: f32 = 6.;
    pub const ROW_TRAIL: f32 = 6.;
    /// the sidebar's search field (the Mac app's stills): its height, the room over and under it, its icon in from its
    /// start and the gap to its words
    pub const SEARCH_FIELD: f32 = 28.;
    pub const SEARCH_FIELD_Y: f32 = 9.;
    pub const SEARCH_FIELD_X: f32 = 9.;
    pub const SEARCH_FIELD_GAP: f32 = 7.;
    /// the ⌘K bar that jumps and searches (VEL-75 b): its height, its width at most and at least (its icon, a few words
    /// and ⌘K's keycap at the text size: a band that can't give it that and the room at its ends sends it to the list
    /// column's top), and the room it leaves at each end of the band it's centred in (the thread's More, 58 pt with its
    /// glass, is in the right end's); at the top of the list column, in from the column's sides and its room over and
    /// under it
    pub const SEARCH_BAR: f32 = 30.;
    pub const SEARCH_BAR_W: f32 = 380.;
    pub const SEARCH_BAR_MIN: f32 = 160.;
    pub const SEARCH_BAR_ROOM: f32 = 72.;
    pub const SEARCH_BAR_X: f32 = 12.;
    pub const SEARCH_BAR_Y: f32 = 6.;
    /// a field's focus ring: how far it reaches out from the field's edge
    pub const FOCUS_RING: f32 = 3.;
    /// the sidebar's foot (MacStatusFooter): across, and up and down; its avatar
    pub const FOOTER_X: f32 = 12.;
    pub const FOOTER_Y: f32 = 8.;
    pub const FOOTER_AVATAR: f32 = 18.;
}

/// Type.swift's text styles at the Mac's sizes (AppZoom scales them; here the rem does).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypeStyle {
    LargeTitle,
    Title,
    Title2,
    Title3,
    Headline,
    Body,
    Callout,
    Subheadline,
    Footnote,
    Caption,
    Caption2,
    /// section labels: NEEDS YOU, AGENTS, MACHINES (capitals: the caller's, `label()`)
    Label,
}

impl TypeStyle {
    /// its size in points (the Mac's)
    pub fn size(self) -> f32 {
        match self {
            TypeStyle::LargeTitle => 28.,
            TypeStyle::Title => 22.,
            TypeStyle::Title2 => 17.,
            TypeStyle::Title3 => 15.,
            TypeStyle::Headline => 13.5,
            TypeStyle::Body => 14.,
            TypeStyle::Callout | TypeStyle::Subheadline => 13.,
            TypeStyle::Footnote => 11.5,
            TypeStyle::Caption => 11.,
            TypeStyle::Caption2 | TypeStyle::Label => 10.5,
        }
    }

    pub fn weight(self) -> FontWeight {
        match self {
            TypeStyle::LargeTitle
            | TypeStyle::Title
            | TypeStyle::Title2
            | TypeStyle::Title3
            | TypeStyle::Headline
            | TypeStyle::Caption2 => FontWeight::SEMIBOLD,
            TypeStyle::Callout | TypeStyle::Footnote | TypeStyle::Caption | TypeStyle::Label => FontWeight::MEDIUM,
            TypeStyle::Body | TypeStyle::Subheadline => FontWeight::NORMAL,
        }
    }

    /// Geist Mono in every theme (else the theme's type)
    pub fn mono(self) -> bool {
        self == TypeStyle::Label
    }

    /// line height over the size; None: the face's own (`natural`)
    pub fn line_height(self) -> Option<f32> {
        (self == TypeStyle::Body).then_some(1.55)
    }

    /// the line height it's drawn at: its own, else its face's (GPUI's default of 1.618 would make every line about a
    /// quarter taller than Swift's)
    pub fn leading(self, p: &Palette) -> f32 {
        self.line_height().unwrap_or_else(|| natural(p))
    }

    /// letter spacing in em (Type.swift's tracking). GPUI's text draws none: `tracked` lays a mono style's out with it.
    pub fn tracking(self) -> f32 {
        match self {
            TypeStyle::LargeTitle => -0.045,
            TypeStyle::Title => -0.04,
            TypeStyle::Title2 => -0.03,
            TypeStyle::Title3 => -0.02,
            TypeStyle::Headline => -0.015,
            TypeStyle::Body | TypeStyle::Callout => -0.01,
            TypeStyle::Subheadline => -0.006,
            TypeStyle::Footnote | TypeStyle::Caption | TypeStyle::Caption2 => 0.,
            TypeStyle::Label => 0.14,
        }
    }

    /// its size as a rem
    pub fn rems(self) -> Rems {
        pt(self.size())
    }

    /// its face: Geist Mono for a mono style or a monospaced theme, else the theme's (Geist)
    pub fn family(self, p: &Palette) -> &'static str {
        if self.mono() { MONO } else { p.font.family() }
    }
}

/// The theme's type's own line height over its size (Type.swift TypeLook.natural): Geist's and Geist Mono's (hhea:
/// 1005 up, 295 down, no gap, on 1000), or about the system font's.
pub fn natural(p: &Palette) -> f32 {
    if p.font.is_geist() { 1.3 } else { 1.2 }
}

/// A section label's words as Swift draws them (`.typeStyle(.label)`: capitals)
pub fn label(text: &str) -> String {
    text.to_uppercase()
}

/// Brand v2's typefaces (Type.swift `Typeface`), built in from fonts/.
pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";

/// Geist Mono's advance, every character's, in em
pub const MONO_ADVANCE: f32 = 0.6;

/// Words in a mono style with its tracking (Type.swift's `tracking`: a label's capitals spaced out, CHANNELS, PROJECTS),
/// which GPUI's text doesn't draw: each character in a cell of the face's advance plus the tracking, the gap after it, as
/// Core Text's kern puts it. Only for a mono style (every character the same width), so the cells are exact.
pub fn tracked(text: &str, style: TypeStyle, p: &Palette) -> gpui::Div {
    use gpui::{ParentElement, div};
    let cell = (MONO_ADVANCE + style.tracking()) * style.size();
    div()
        .flex()
        .flex_none()
        .overflow_hidden()
        .typed(style, p)
        .whitespace_nowrap()
        .children(text.chars().map(|c| div().flex_none().w(pt(cell)).child(c.to_string())))
}

/// The theme's sky behind everything, top to bottom (Looks.swift SkyBackground: its first stop to its last).
pub fn sky(p: &Palette) -> Background {
    linear_gradient(180., linear_color_stop(p.top, 0.), linear_color_stop(p.bottom, 1.))
}

/// A panel's own sky, `opacity` of it (Looks.swift PaneSky, `app.panes.opacity`): what's behind the panel shows through.
pub fn sky_at(p: &Palette, opacity: f32) -> Background {
    let a = opacity.clamp(0., 1.);
    let (top, bottom) = (Rgba { a: p.top.a * a, ..p.top }, Rgba { a: p.bottom.a * a, ..p.bottom });
    linear_gradient(180., linear_color_stop(top, 0.), linear_color_stop(bottom, 1.))
}

/// `c` at `a` over `under`, as one opaque colour
pub fn over(under: Rgba, c: Rgba, a: f32) -> Rgba {
    let a = c.a * a;
    let mix = |u: f32, v: f32| u * (1. - a) + v * a;
    Rgba { r: mix(under.r, c.r), g: mix(under.g, c.g), b: mix(under.b, c.b), a: 1. }
}

/// The sidebar's card: the highlight over the sky, top to bottom (Fill::SIDEBAR), opaque, so its own shadow doesn't show
/// through it
pub fn sidebar_card(p: &Palette) -> Background {
    let a = Fill::SIDEBAR.of(p);
    linear_gradient(180., linear_color_stop(over(p.top, p.highlight, a), 0.), linear_color_stop(over(p.bottom, p.highlight, a), 1.))
}

/// A text style on anything that takes text styles: its face, size, weight and (for body) line height.
pub trait Typed: Styled + Sized {
    fn typed(self, style: TypeStyle, p: &Palette) -> Self {
        self.font_family(style.family(p)).text_size(style.rems()).font_weight(style.weight()).line_height(relative(style.leading(p)))
    }

    /// Geist Mono at a style's size and weight in every theme: times, counts, refs, keys, ids (`.mono(.caption)`)
    fn mono(self, style: TypeStyle) -> Self {
        self.font_family(MONO).text_size(style.rems()).font_weight(style.weight()).line_height(relative(1.3))
    }

    /// A border `points` wide all round: Swift's 1.5 pt edges (KeysEdge, PanelEdge), which GPUI's whole-pixel steps
    /// don't have.
    fn border_pt(mut self, points: f32) -> Self {
        let w: AbsoluteLength = px(points).into();
        let e = &mut self.style().border_widths;
        e.top = Some(w);
        e.right = Some(w);
        e.bottom = Some(w);
        e.left = Some(w);
        self
    }
}

impl<T: Styled + Sized> Typed for T {}

/// Geist and Geist Mono, each in Regular, Medium, SemiBold and Bold (fonts/, under the OFL; the iPhone app has its own copy).
const FACES: [&[u8]; 8] = [
    include_bytes!("../fonts/Geist-Regular.ttf"),
    include_bytes!("../fonts/Geist-Medium.ttf"),
    include_bytes!("../fonts/Geist-SemiBold.ttf"),
    include_bytes!("../fonts/Geist-Bold.ttf"),
    include_bytes!("../fonts/GeistMono-Regular.ttf"),
    include_bytes!("../fonts/GeistMono-Medium.ttf"),
    include_bytes!("../fonts/GeistMono-SemiBold.ttf"),
    include_bytes!("../fonts/GeistMono-Bold.ttf"),
];

struct FontsLoaded;
impl gpui::Global for FontsLoaded {}

/// Loads Geist into the app's text system, once.
pub fn load_fonts(cx: &mut gpui::App) {
    if cx.has_global::<FontsLoaded>() {
        return;
    }
    if let Err(e) = cx.text_system().add_fonts(FACES.iter().map(|f| Cow::Borrowed(*f)).collect()) {
        eprintln!("next-theme: Geist didn't load ({e}); the system font stands in");
    }
    cx.set_global(FontsLoaded);
}

impl Font {
    /// whether this theme's type is Geist's (Default and Monospaced are)
    pub fn is_geist(self) -> bool {
        matches!(self, Font::Default | Font::Monospaced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_toolbar_glass_is_the_mac_apps_white_and_1c1c1c() {
        let (day, night) = (gpui::rgb(0xffffff), gpui::rgb(0x1c1c1c));
        assert_eq!((Fill::GLASS.day, Fill::GLASS.night), (day.r, night.r));
        assert_eq!((night.r, night.g), (night.g, night.b));
        assert_eq!((Fill::GLASS_EDGE.day, Fill::GLASS_EDGE.night), (0.05, 0.14));
        assert_eq!((Fill::GLASS_SHADOW.day, Fill::GLASS_SHADOW.night), (0.08, 0.));
    }

    #[test]
    fn the_macs_type_scale() {
        assert_eq!(TypeStyle::Body.size(), 14.);
        assert_eq!(TypeStyle::Caption.size(), 11.);
        assert_eq!(TypeStyle::Label.size(), 10.5);
        assert!(TypeStyle::Label.mono() && !TypeStyle::Body.mono());
        assert_eq!(TypeStyle::Body.line_height(), Some(1.55));
        assert_eq!(pt(16.).0, 1.);
    }

    #[test]
    fn the_fonts_are_built_in() {
        assert!(FACES.iter().all(|f| f.len() > 10_000));
    }
}
