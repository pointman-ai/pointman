//! Themes from themes/*.toml (the same files the SwiftUI app reads; schema in themes/schema.toml), built in.
//! A theme gives the window's colours; `palette(cx)` is the one in force. Sizes are in rems everywhere, so the
//! whole-app zoom (`zoom.rs`) is the window's rem size and nothing else.

use gpui::{App, Global, Rgba, rgba};

include!(concat!(env!("OUT_DIR"), "/themes.rs"));

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub font: Font,
    /// the background, top to bottom
    pub top: Rgba,
    pub bottom: Rgba,
    /// cards and grouped rows, and their edge
    pub surface: Rgba,
    pub edge: Rgba,
    /// a ring's or a bar's empty track (Sky.track)
    pub track: Rgba,
    pub accent: Rgba,
    pub highlight: Rgba,
    pub chrome: Rgba,
    pub alert: Rgba,
    pub warm: Rgba,
    pub done: Rgba,
    pub ink: Rgba,
    pub alert_ink: Rgba,
    /// a post you pinned: its tint, its edge and its pin (Hues.pinned; a theme that doesn't say, its warm)
    pub pinned: Rgba,
    /// a chart's series, in order (Hues.series)
    pub series: Vec<Rgba>,
    /// text, quieter text (SwiftUI's `.secondary`), and quietest (`.tertiary`: chevrons, Direct messages)
    pub text: Rgba,
    pub dim: Rgba,
    pub faint: Rgba,
    /// SwiftUI's `.quaternary`: the text at 10%, for control fills, icon tiles and note cards
    pub quaternary: Rgba,
    /// the theme's terminal colours (`[terminal]`); None: today's dark terminal
    pub terminal: Option<TerminalColors>,
}

/// A theme's terminals: Ghostty's background, text, cursor, selection and the 16 ANSI colours (none: Ghostty's own).
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalColors {
    pub background: Rgba,
    pub foreground: Rgba,
    pub cursor: Rgba,
    /// may be see-through: it's drawn over `background`
    pub selection: Rgba,
    pub palette: Vec<Rgba>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Font {
    Default,
    Monospaced,
    Rounded,
    Serif,
}

impl Font {
    pub fn family(self) -> &'static str {
        match self {
            // brand v2's type (Type.swift): Geist, and Geist Mono in every style for a monospaced theme (Hackerman)
            Font::Default => crate::tokens::SANS,
            Font::Monospaced => crate::tokens::MONO,
            Font::Rounded => "Arial Rounded MT Bold",
            Font::Serif => "Times New Roman",
        }
    }
}

/// The colours the theme files name, "system.<name>": Apple's (light, dark).
pub(crate) fn system(name: &str, dark: bool) -> Option<Rgba> {
    let (l, d): (u32, u32) = match name {
        "red" => (0xFF3B30, 0xFF453A),
        "orange" => (0xFF9500, 0xFF9F0A),
        "yellow" => (0xFFCC00, 0xFFD60A),
        "green" => (0x34C759, 0x30D158),
        "mint" => (0x00C7BE, 0x63E6E2),
        "teal" => (0x30B0C7, 0x40C8E0),
        "cyan" => (0x32ADE6, 0x64D2FF),
        "blue" => (0x007AFF, 0x0A84FF),
        "indigo" => (0x5856D6, 0x5E5CE6),
        "purple" => (0xAF52DE, 0xBF5AF2),
        "pink" => (0xFF2D55, 0xFF375F),
        "brown" => (0xA2845E, 0xAC8E68),
        "gray" => (0x8E8E93, 0x8E8E93),
        _ => return None,
    };
    Some(rgba(((if dark { d } else { l }) << 8) | 0xFF))
}

/// "#RRGGBB", "#RRGGBBAA" or "system.<name>".
pub fn color(text: &str, dark: bool) -> Result<Rgba, String> {
    if let Some(name) = text.strip_prefix("system.") {
        return system(name, dark).ok_or_else(|| format!("no system colour {name}"));
    }
    let hex = text.strip_prefix('#').ok_or_else(|| format!("{text}: not a colour"))?;
    let v = u32::from_str_radix(hex, 16).map_err(|_| format!("{text}: not a colour"))?;
    match hex.len() {
        6 => Ok(rgba((v << 8) | 0xFF)),
        8 => Ok(rgba(v)),
        _ => Err(format!("{text}: not a colour")),
    }
}

/// `over` drawn on `under`, as the theme's translucent surfaces are meant to be seen.
fn over(under: Rgba, top: Rgba) -> Rgba {
    let a = top.a;
    Rgba { r: top.r * a + under.r * (1. - a), g: top.g * a + under.g * (1. - a), b: top.b * a + under.b * (1. - a), a: 1. }
}

impl Palette {
    pub fn parse(src: &str) -> Result<Palette, String> {
        let v: toml::Value = toml::from_str(src).map_err(|e| e.to_string())?;
        let get = |sec: &str, key: &str| v.get(sec).and_then(|s| s.get(key)).and_then(|x| x.as_str());
        let id = get("theme", "id").ok_or("theme.id")?.to_string();
        let name = get("theme", "name").ok_or("theme.name")?.to_string();
        let dark = get("theme", "scheme").ok_or("theme.scheme")? == "dark";
        let font = match get("theme", "font") {
            Some("monospaced") => Font::Monospaced,
            Some("rounded") => Font::Rounded,
            Some("serif") => Font::Serif,
            _ => Font::Default,
        };
        let c = |sec: &str, key: &str| -> Result<Rgba, String> {
            color(get(sec, key).ok_or_else(|| format!("{sec}.{key}"))?, dark)
        };
        let stops = v.get("sky").and_then(|s| s.get("stops")).and_then(|s| s.as_array()).ok_or("sky.stops")?;
        let stop = |i: usize| -> Result<Rgba, String> {
            color(stops.get(i).and_then(|s| s.get("color")).and_then(|c| c.as_str()).ok_or("sky.stops color")?, dark)
        };
        let top = stop(0)?;
        let bottom = stop(stops.len().saturating_sub(1))?;
        let text = if dark { rgba(0xFFFFFFF2) } else { rgba(0x000000E6) };
        let accent = c("hues", "accent")?;
        let terminal = match v.get("terminal") {
            None => None,
            Some(t) => Some(TerminalColors {
                background: c("terminal", "background")?,
                foreground: c("terminal", "foreground")?,
                cursor: c("terminal", "cursor")?,
                selection: c("terminal", "selection")?,
                palette: t
                    .get("palette")
                    .and_then(|p| p.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| color(x, dark)).collect::<Result<Vec<_>, _>>())
                    .transpose()?
                    .unwrap_or_default(),
            }),
        };
        Ok(Palette {
            id,
            name,
            dark,
            font,
            top,
            bottom,
            surface: over(top, c("sky", "surface")?),
            edge: over(top, c("sky", "edge")?),
            track: over(top, c("sky", "track")?),
            highlight: c("hues", "highlight")?,
            chrome: get("hues", "chrome").map_or(Ok(accent), |t| color(t, dark))?,
            accent,
            alert: get("hues", "alert").map_or_else(|| system("red", dark).ok_or(String::new()), |t| color(t, dark))?,
            warm: get("hues", "warm").map_or_else(|| system("orange", dark).ok_or(String::new()), |t| color(t, dark))?,
            done: get("hues", "done").map_or_else(|| system("green", dark).ok_or(String::new()), |t| color(t, dark))?,
            ink: get("hues", "ink").map_or(Ok(rgba(0xFFFFFFFF)), |t| color(t, dark))?,
            alert_ink: get("hues", "alert_ink").map_or(Ok(rgba(0xFFFFFFFF)), |t| color(t, dark))?,
            pinned: get("hues", "pinned").map_or_else(
                || get("hues", "warm").map_or_else(|| system("orange", dark).ok_or(String::new()), |t| color(t, dark)),
                |t| color(t, dark),
            )?,
            series: v
                .get("hues")
                .and_then(|h| h.get("series"))
                .and_then(|s| s.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| color(x, dark)).collect::<Result<Vec<_>, _>>())
                .transpose()?
                .unwrap_or_default(),
            dim: Rgba { a: 0.6, ..over(top, text) },
            faint: Rgba { a: 0.26, ..over(top, text) },
            quaternary: Rgba { a: 0.1, ..over(top, text) },
            text,
            terminal,
        })
    }
}

/// Every built-in theme, by its `order` then name.
pub fn all() -> Vec<Palette> {
    let mut v: Vec<(i64, Palette)> = THEMES
        .iter()
        .filter_map(|(_, src)| {
            let order = toml::from_str::<toml::Value>(src).ok()?.get("theme")?.get("order")?.as_integer().unwrap_or(100);
            Some((order, Palette::parse(src).ok()?))
        })
        .collect();
    v.sort_by(|a, b| (a.0, &a.1.name).cmp(&(b.0, &b.1.name)));
    v.into_iter().map(|x| x.1).collect()
}

pub fn named(id: &str) -> Option<Palette> {
    all().into_iter().find(|p| p.id == id)
}

/// The theme in force, an app global.
pub struct ThemeState(pub Palette);
impl Global for ThemeState {}

pub fn palette(cx: &App) -> &Palette {
    &cx.global::<ThemeState>().0
}

/// "automatic" (Settings › Theme's own): Day by day, Night by night, by the Mac's appearance.
pub fn resolve(setting: &str, cx: &App) -> Palette {
    let id = if setting == "automatic" {
        match cx.window_appearance() {
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => "night",
            _ => "day",
        }
    } else {
        setting
    };
    named(id).or_else(|| named("night")).expect("themes/night.toml is built in")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_file_parses() {
        assert!(THEMES.len() >= 20);
        for (stem, src) in THEMES {
            let p = Palette::parse(src).unwrap_or_else(|e| panic!("{stem}: {e}"));
            assert_eq!(&p.id, stem, "a theme's id is its file's name");
        }
        assert_eq!(all().len(), THEMES.len());
    }

    #[test]
    fn colours() {
        assert_eq!(color("#0A72EF", true).unwrap(), rgba(0x0A72EFFF));
        assert_eq!(color("#FFFFFF0F", true).unwrap(), rgba(0xFFFFFF0F));
        assert!(color("system.mint", false).is_ok());
        assert!(color("nope", false).is_err());
    }

    #[test]
    fn a_themes_terminal_colours() {
        let amber = named("amber").unwrap().terminal.expect("amber has a [terminal]");
        assert_eq!(amber.background, rgba(0x0A0600FF));
        assert_eq!(amber.selection, rgba(0xFFB00040));
        assert_eq!(amber.palette.len(), 16);
        assert!(named("night").unwrap().terminal.is_none(), "night has today's dark terminal");
    }

    #[test]
    fn light_and_dark() {
        assert!(named("night").unwrap().dark);
        assert!(!named("day").unwrap().dark);
    }
}
