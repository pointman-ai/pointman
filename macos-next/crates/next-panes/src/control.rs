//! A screen pane's Control (EXT-60; Swift's Panes/PaneControlView.swift, next-board's pane_control.rs): what the
//! switch and the surface over the picture need that isn't drawing. Where a point over the tile falls on the picture
//! (aspect-fit, as the view draws it), a scroll in the picture's own pixels, GPUI's key names as macOS key codes (the
//! screen extension types by code alone), and what's held down on the Mac, so giving the keys back lets it all go.
//!
//! Off by default (`PANE_CONTROL`): no real control session runs until someone has watched one on a Mac its person
//! chose. `POINTMAN_NEXT_PANE_CONTROL=1` turns it on for a launch, as page panels' switch does.

use next_board::RemoteEvent;
use next_board::pane_control::{Button, Phase};

/// Whether a screen pane shows its Control switch at all, unless `POINTMAN_NEXT_PANE_CONTROL` says (`1`/`on`: yes;
/// `0`/`off`: no). Off until a live session has been checked on a Mac its person chose.
pub const PANE_CONTROL: bool = false;

thread_local! {
    /// a test's own choice, whatever the launch's (`force`)
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The switch on or off on this thread, whatever the launch says (tests).
pub fn force(on: Option<bool>) {
    FORCED.with(|f| f.set(on));
}

/// `PANE_CONTROL`, unless the variable's value says otherwise.
pub fn on_from(value: Option<&str>) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if ["0", "off", "false", "no"].contains(&v.as_str()) => false,
        Some(v) if ["1", "on", "true", "yes"].contains(&v.as_str()) => true,
        _ => PANE_CONTROL,
    }
}

/// Whether this launch shows screen panes' Control (read once).
pub fn switched_on() -> bool {
    if let Some(on) = FORCED.with(|f| f.get()) {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on_from(std::env::var("POINTMAN_NEXT_PANE_CONTROL").ok().as_deref()))
}

/// The picture's rect in a view `size` big, for a frame `picture` big: aspect-fit, centred (Swift's
/// `RemotePicture.rect`). (x, y, width, height); all 0 when either has no size.
pub fn picture_rect(size: (f32, f32), picture: (f32, f32)) -> (f32, f32, f32, f32) {
    let ((w, h), (pw, ph)) = (size, picture);
    if w <= 0. || h <= 0. || pw <= 0. || ph <= 0. {
        return (0., 0., 0., 0.);
    }
    let scale = (w / pw).min(h / ph);
    let (fw, fh) = (pw * scale, ph * scale);
    ((w - fw) / 2., (h - fh) / 2., fw, fh)
}

/// x and y from 0 to 1 of the picture, from its top left, for a point `p` from the view's top left; None off it (in
/// the black beside it), unless `clamped` (a drag that leaves the picture keeps going at its edge).
pub fn point(p: (f32, f32), size: (f32, f32), picture: (f32, f32), clamped: bool) -> Option<(f64, f64)> {
    let (rx, ry, rw, rh) = picture_rect(size, picture);
    if rw <= 0. || rh <= 0. {
        return None;
    }
    let (x, y) = (((p.0 - rx) / rw) as f64, ((p.1 - ry) / rh) as f64);
    if clamped {
        return Some((x.clamp(0., 1.), y.clamp(0., 1.)));
    }
    ((0. ..=1.).contains(&x) && (0. ..=1.).contains(&y)).then_some((x, y))
}

/// A scroll of `delta` points over the view, in the picture's own pixels.
pub fn pixels(delta: f32, size: (f32, f32), picture: (f32, f32)) -> f64 {
    let (_, _, rw, _) = picture_rect(size, picture);
    if rw <= 0. { delta as f64 } else { (delta * picture.0 / rw) as f64 }
}

/// Escape's code, and V's (⌘V pastes this Mac's text there).
pub const ESCAPE: u16 = 0x35;
pub const V: u16 = 0x09;

/// A key as GPUI names it (`a`, `1`, `enter`, `f5`, or a shifted symbol, `!`), as a macOS virtual key code on a US
/// layout (Carbon's kVK_), and whether it needs ⇧ (GPUI names ⇧1 `!` and leaves ⇧ out of its modifiers). None: a key
/// the Mac has no code for here. A layout other than US can put a letter on another key (VEL-103's left over).
pub fn mac_code(key: &str) -> Option<(u16, bool)> {
    const LETTERS: [u16; 26] = [
        0x00, 0x0B, 0x08, 0x02, 0x0E, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2E, 0x2D, 0x1F, 0x23, 0x0C, 0x0F,
        0x01, 0x11, 0x20, 0x09, 0x0D, 0x07, 0x10, 0x06,
    ];
    // 1 to 9, then 0
    const DIGITS: [u16; 10] = [0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19, 0x1D];
    const F: [u16; 20] = [
        0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71, 0x6A, 0x40, 0x4F,
        0x50, 0x5A,
    ];
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let lower = c.to_ascii_lowercase();
        if lower.is_ascii_lowercase() {
            return Some((LETTERS[(lower as u8 - b'a') as usize], c.is_ascii_uppercase()));
        }
        if let Some(d) = c.to_digit(10) {
            return Some((DIGITS[(d as usize + 9) % 10], false));
        }
        let (code, shift) = match c {
            '-' => (0x1B, false),
            '_' => (0x1B, true),
            '=' => (0x18, false),
            '+' => (0x18, true),
            '[' => (0x21, false),
            '{' => (0x21, true),
            ']' => (0x1E, false),
            '}' => (0x1E, true),
            '\\' => (0x2A, false),
            '|' => (0x2A, true),
            ';' => (0x29, false),
            ':' => (0x29, true),
            '\'' => (0x27, false),
            '"' => (0x27, true),
            ',' => (0x2B, false),
            '<' => (0x2B, true),
            '.' => (0x2F, false),
            '>' => (0x2F, true),
            '/' => (0x2C, false),
            '?' => (0x2C, true),
            '`' => (0x32, false),
            '~' => (0x32, true),
            '§' | '±' => (0x0A, c == '±'),
            '!' => (0x12, true),
            '@' => (0x13, true),
            '#' => (0x14, true),
            '$' => (0x15, true),
            '%' => (0x17, true),
            '^' => (0x16, true),
            '&' => (0x1A, true),
            '*' => (0x1C, true),
            '(' => (0x19, true),
            ')' => (0x1D, true),
            ' ' => (0x31, false),
            _ => return None,
        };
        return Some((code, shift));
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=20).contains(n)) {
        return Some((F[n - 1], false));
    }
    let code = match key {
        "enter" => 0x24,
        "escape" => ESCAPE,
        "backspace" => 0x33,
        "tab" => 0x30,
        "space" => 0x31,
        "insert" => 0x72,
        "home" => 0x73,
        "pageup" => 0x74,
        "delete" => 0x75,
        "end" => 0x77,
        "pagedown" => 0x79,
        "right" => 0x7C,
        "left" => 0x7B,
        "down" => 0x7D,
        "up" => 0x7E,
        _ => return None,
    };
    Some((code, false))
}

/// The modifier keys' own codes, left ones (a modifier pressed on its own goes as its key, so a ⇧-click or a ⌘-drag
/// holds it on the Mac too): ⌘, ⇧, ⌥, ⌃.
pub const CMD: u16 = 0x37;
pub const SHIFT: u16 = 0x38;
pub const OPT: u16 = 0x3A;
pub const CTRL: u16 = 0x3B;

/// What's held down on the Mac (keys, a button), so giving the keys back lets them all go first (Swift's
/// `RemoteHeld`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held {
    keys: Vec<u16>,
    button: Option<(Button, (f64, f64))>,
}

impl Held {
    pub fn key(&mut self, code: u16, down: bool) {
        self.keys.retain(|k| *k != code);
        if down {
            self.keys.push(code);
        }
    }

    pub fn press(&mut self, b: Button, at: (f64, f64)) {
        self.button = Some((b, at));
    }

    pub fn release(&mut self) {
        self.button = None;
    }

    /// the button held, and where it last was
    pub fn button(&self) -> Option<(Button, (f64, f64))> {
        self.button
    }

    pub fn holds_key(&self, code: u16) -> bool {
        self.keys.contains(&code)
    }

    /// Ups for everything still down, the button first, then the keys newest first.
    pub fn let_go(&mut self) -> Vec<RemoteEvent> {
        let mut out = vec![];
        if let Some((button, (x, y))) = self.button.take() {
            out.push(RemoteEvent::Pointer { x, y, phase: Phase::Up, button, clicks: 1, mods: vec![] });
        }
        out.extend(self.keys.drain(..).rev().map(|code| RemoteEvent::Key {
            code,
            chars: String::new(),
            mods: vec![],
            down: false,
        }));
        out
    }
}

/// What the picture says for a moment after control starts: how to give the keys back (Swift's `hint`).
pub fn hint(machine: &str, key: &str) -> String {
    let machine = if machine.is_empty() { "the Mac" } else { machine };
    let key = if key.is_empty() { String::new() } else { format!("{key} or ") };
    format!("Controlling {machine} · {key}Esc twice gives the keys back")
}

/// The switch's words: "Controlling" over the picture while on, else "Control".
pub fn switch_words(on: bool, over_picture: bool) -> &'static str {
    if on && over_picture { "Controlling" } else { "Control" }
}

/// A screen pane narrower than this (points) has no room in its tile's strip for the switch, so the switch sits over
/// the picture, as in a panel of its own. Swift calls a panel under 360 narrow too (TilesView.swift's `narrow`) and
/// shows the switch's symbol alone there; Next's tile strip keeps four buttons where Swift's has a menu, so in half a
/// 380 pt panel even the symbol would push Close off the edge.
pub const NARROW: f32 = 360.;

/// Whether a screen pane drawn `width` points wide is narrow (`NARROW`).
pub fn narrow(width: f32) -> bool {
    width < NARROW
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_lands_on_the_fitted_picture_and_off_it_beside() {
        // a 16:9 picture in a square view: bars above and below
        let (size, pic) = ((400., 400.), (1600., 900.));
        assert_eq!(picture_rect(size, pic), (0., 87.5, 400., 225.));
        assert_eq!(point((200., 200.), size, pic, false), Some((0.5, 0.5)));
        assert_eq!(point((0., 87.5), size, pic, false), Some((0., 0.)));
        assert_eq!(point((200., 40.), size, pic, false), None, "in the black above it");
        assert_eq!(point((200., 40.), size, pic, true), Some((0.5, 0.)), "a drag keeps going at its edge");
        assert_eq!(point((1., 1.), (0., 0.), pic, false), None);
        // a scroll of 10 points over a 400-point-wide picture of 1600 pixels is 40 of its pixels
        assert_eq!(pixels(10., size, pic), 40.);
    }

    #[test]
    fn keys_as_gpui_names_them_are_the_macs_codes() {
        assert_eq!(mac_code("a"), Some((0x00, false)));
        assert_eq!(mac_code("r"), Some((0x0F, false)), "⌃⌘R's R");
        assert_eq!(mac_code("A"), Some((0x00, true)));
        assert_eq!(mac_code("1"), Some((0x12, false)));
        assert_eq!(mac_code("0"), Some((0x1D, false)));
        assert_eq!(mac_code("!"), Some((0x12, true)), "⇧1, which GPUI names !");
        assert_eq!(mac_code("?"), Some((0x2C, true)));
        assert_eq!(mac_code("enter"), Some((0x24, false)));
        assert_eq!(mac_code("escape"), Some((ESCAPE, false)));
        assert_eq!(mac_code("space"), Some((0x31, false)));
        assert_eq!(mac_code("f1"), Some((0x7A, false)));
        assert_eq!(mac_code("f20"), Some((0x5A, false)));
        assert_eq!(mac_code("left"), Some((0x7B, false)));
        assert_eq!(mac_code("v"), Some((V, false)));
        assert_eq!(mac_code("é"), None);
        assert_eq!(mac_code("f21"), None);
    }

    #[test]
    fn letting_go_lifts_the_button_then_the_keys_newest_first() {
        let mut h = Held::default();
        h.key(CTRL, true);
        h.key(CMD, true);
        h.key(0x00, true);
        h.key(0x00, false);
        h.press(Button::Left, (0.2, 0.3));
        assert!(h.holds_key(CMD) && !h.holds_key(0x00));
        let ups = h.let_go();
        assert_eq!(
            ups[0],
            RemoteEvent::Pointer { x: 0.2, y: 0.3, phase: Phase::Up, button: Button::Left, clicks: 1, mods: vec![] }
        );
        let codes: Vec<u16> = ups[1..]
            .iter()
            .filter_map(|e| if let RemoteEvent::Key { code, .. } = e { Some(*code) } else { None })
            .collect();
        assert_eq!(codes, [CMD, CTRL]);
        assert_eq!(h, Held::default(), "nothing held after");
    }

    #[test]
    fn the_switch_is_off_unless_the_launch_says() {
        assert!(!PANE_CONTROL, "off until a live session has been checked (VEL-103)");
        assert!(!on_from(None));
        assert!(on_from(Some("1")) && on_from(Some(" on ")));
        assert!(!on_from(Some("0")));
        assert_eq!(hint("mac-m4", "⌃⌘R"), "Controlling mac-m4 · ⌃⌘R or Esc twice gives the keys back");
        assert_eq!(hint("", ""), "Controlling the Mac · Esc twice gives the keys back");
    }
}
