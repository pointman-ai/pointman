//! One Ghostty app for the process, as the SwiftUI app's TerminalEngine: made the first time a terminal needs it, its
//! config written from the look (font, colours, keys), ticked on the main queue whenever Ghostty wakes it.
//! Ghostty's callbacks land here and go on to the surface they name (`host::Callbacks`, the surface's userdata).

use std::ffi::{CString, c_char, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use crate::ghostty as g;
use crate::host;

static APP: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static TICK_QUEUED: AtomicBool = AtomicBool::new(false);

/// The terminal's look and keys, as Ghostty's config file says them.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// in Ghostty's points: 72 dpi on the Mac, so 13 is the SwiftUI app's
    pub font_size: f32,
    /// a family; none: Ghostty's own (JetBrains Mono, built in)
    pub font_family: Option<String>,
    pub background: String,
    pub foreground: String,
    pub cursor: String,
    /// none: Ghostty's own
    pub selection: Option<String>,
    /// the 16 ANSI colours; none: Ghostty's own
    pub palette: Vec<String>,
    /// Ghostty's macos-option-as-alt: "true" (⌥ is Meta: ⌥e is Esc e, the SwiftUI app's), "left", "right" or
    /// "false" (⌥ composes: ⌥e e is é)
    pub option_as_alt: String,
    /// how solid its background is, 0.1 to 1: below 1 the backdrop shows through (`app.panes.terminal.opacity`)
    pub opacity: f64,
}

impl Default for Look {
    fn default() -> Self {
        // today's dark terminal, for a theme with no [terminal] of its own (MB-380)
        Look {
            font_size: next_theme::settings::TERMINAL_FONT_SIZE,
            font_family: None,
            background: "#0e1015".into(),
            foreground: "#e6e6e6".into(),
            cursor: "#f5a623".into(),
            selection: None,
            palette: vec![],
            option_as_alt: option_as_alt(next_theme::settings::TERMINAL_OPTION_AS_META).into(),
            opacity: 1.,
        }
    }
}

/// The theme whose terminal colours `app.panes.terminal.theme` names (Looks.swift's `terminal(_:in:auto:)`): none for
/// "auto" or an id this app doesn't know, which take the theme showing's. A theme it knows with no [terminal] of its
/// own is still that theme: today's dark terminal, as Swift draws it.
pub fn terminal_theme(id: &str) -> Option<next_theme::Palette> {
    if id == next_board::TERMINAL_THEME_AUTO {
        return None;
    }
    next_theme::theme::named(id)
}

impl Look {
    /// The theme's terminal colours (its `[terminal]`, else today's dark terminal) with your font, size and ⌥ key.
    pub fn of(p: &next_theme::Palette, s: &next_theme::settings::Settings) -> Look {
        let mut look = Look {
            font_size: s.terminal_font_size,
            font_family: s.terminal_font.clone(),
            option_as_alt: option_as_alt(&s.terminal_option_as_meta).into(),
            ..Look::default()
        };
        if let Some(t) = &p.terminal {
            look.background = hex(t.background);
            look.foreground = hex(t.foreground);
            look.cursor = hex(t.cursor);
            look.selection = Some(hex(over(t.selection, t.background)));
            look.palette = t.palette.iter().take(16).map(|c| hex(*c)).collect();
        }
        look
    }

    /// With your terminal panes' settings (TerminalLook.of): the colours of `theme` (`terminal_theme`'s; none: the
    /// theme showing's, `showing`) and the opacity.
    pub fn with(showing: &next_theme::Palette, theme: Option<&next_theme::Palette>, s: &next_theme::settings::Settings, opacity: f64) -> Look {
        Look { opacity: opacity.clamp(next_board::LEAST_OPACITY, 1.), ..Look::of(theme.unwrap_or(showing), s) }
    }

    /// the background as GPUI draws it: the slot round the terminal (its inset) is the terminal's own colour
    pub fn background_rgba(&self) -> gpui::Rgba {
        let v = u32::from_str_radix(self.background.trim_start_matches('#'), 16).unwrap_or(0x0e1015);
        gpui::rgba((v << 8) | 0xff)
    }

    /// whether the backdrop shows through it (TerminalLook.seeThrough): then GPUI fills only the slot round the
    /// terminal, at the opacity, and Ghostty its own frame at the same, so the two don't add up to a darker one
    pub fn see_through(&self) -> bool {
        self.opacity < 1.
    }

    /// the slot round the terminal as GPUI fills it: the terminal's colour at its opacity (Looks.swift's
    /// terminalBackground)
    pub fn margin_rgba(&self) -> gpui::Rgba {
        gpui::Rgba { a: self.opacity as f32, ..self.background_rgba() }
    }
}

/// the settings' `[terminal] option_as_meta` as Ghostty's macos-option-as-alt says it
fn option_as_alt(meta: &str) -> &'static str {
    match meta {
        "both" => "true",
        "left" => "left",
        "right" => "right",
        _ => "false",
    }
}

/// "#rrggbb": Ghostty's config takes no alpha
fn hex(c: gpui::Rgba) -> String {
    let v = |x: f32| (x.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", v(c.r), v(c.g), v(c.b))
}

/// a see-through colour as it comes out over another (a theme's selection over its background)
fn over(top: gpui::Rgba, below: gpui::Rgba) -> gpui::Rgba {
    let a = top.a;
    gpui::Rgba { r: top.r * a + below.r * (1. - a), g: top.g * a + below.g * (1. - a), b: top.b * a + below.b * (1. - a), a: 1. }
}

/// Ghostty's config: the SwiftUI app's (TerminalEngine.base), and only the keys a pane wants Ghostty to keep. Every
/// other key goes on to the pty; ⌘ keys the app binds never reach here (GPUI takes them first, see host.rs).
pub fn config_text(look: &Look) -> String {
    let mut t = format!(
        "font-size = {}\nbackground = {}\nforeground = {}\ncursor-color = {}\ncursor-style = block\n\
         window-padding-x = 0\nwindow-padding-y = 0\nwindow-padding-balance = false\n\
         macos-option-as-alt = {}\nconfirm-close-surface = false\nshell-integration = none\n\
         term = xterm-256color\nwindow-inherit-working-directory = false\n\
         keybind = clear\n\
         keybind = super+c=copy_to_clipboard\nkeybind = super+v=paste_from_clipboard\n\
         keybind = super+a=select_all\n\
         keybind = shift+page_up=scroll_page_up\nkeybind = shift+page_down=scroll_page_down\n\
         keybind = super+home=scroll_to_top\nkeybind = super+end=scroll_to_bottom\n\
         background-opacity = {}\n",
        look.font_size, look.background, look.foreground, look.cursor, look.option_as_alt, look.opacity
    );
    if let Some(f) = look.font_family.as_ref().filter(|f| !f.contains(['\n', '"'])) {
        t.push_str(&format!("font-family = \"{f}\"\n"));
    }
    if let Some(sel) = &look.selection {
        t.push_str(&format!("selection-background = {sel}\n"));
    }
    for (i, c) in look.palette.iter().enumerate() {
        t.push_str(&format!("palette = {i}={c}\n"));
    }
    t
}

/// the look Ghostty has now (or will be made with)
static LOOK: std::sync::Mutex<Option<Look>> = std::sync::Mutex::new(None);

/// Every terminal takes this look, if it isn't the one they have: the app's config, and each surface's.
pub fn use_look(look: &Look) {
    let mut now = LOOK.lock().unwrap();
    if now.as_ref() == Some(look) {
        return;
    }
    *now = Some(look.clone());
    drop(now);
    set_look(look);
}

/// The app, made once (on the main thread).
pub fn app() -> g::App {
    let app = APP.load(Ordering::Acquire);
    if !app.is_null() {
        return app;
    }
    unsafe {
        g::ghostty_init(0, null_mut());
        let look = LOOK.lock().unwrap().clone().unwrap_or_default();
        let config = config(&look);
        let rt = g::RuntimeConfig {
            userdata: null_mut(),
            supports_selection_clipboard: false,
            wakeup_cb: Some(wakeup),
            action_cb: Some(action),
            read_clipboard_cb: Some(host::read_clipboard),
            confirm_read_clipboard_cb: Some(host::confirm_read_clipboard),
            write_clipboard_cb: Some(host::write_clipboard),
            close_surface_cb: Some(host::close_surface),
        };
        let app = g::ghostty_app_new(&rt, config);
        assert!(!app.is_null(), "ghostty_app_new failed");
        g::ghostty_app_set_focus(app, true);
        APP.store(app, Ordering::Release);
        app
    }
}

/// A config with this look (the caller frees it, or hands it to the app).
pub fn config(look: &Look) -> g::Config {
    let dir = std::env::temp_dir().join(format!("pointman-next-terminal-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("ghostty.conf");
    std::fs::write(&path, config_text(look)).expect("ghostty's config file");
    let cpath = CString::new(path.to_string_lossy().as_bytes()).unwrap();
    unsafe {
        let c = g::ghostty_config_new();
        g::ghostty_config_load_file(c, cpath.as_ptr());
        g::ghostty_config_finalize(c);
        if g::ghostty_config_diagnostics_count(c) > 0 {
            eprintln!("next-terminal: ghostty's config has {} problems", g::ghostty_config_diagnostics_count(c));
        }
        c
    }
}

/// Every terminal's look changes (the theme): the app and each surface take the new config.
pub fn set_look(look: &Look) {
    let app = APP.load(Ordering::Acquire);
    if app.is_null() {
        return;
    }
    unsafe {
        let c = config(look);
        g::ghostty_app_update_config(app, c);
        host::each_surface(|s| g::ghostty_surface_update_config(s, c));
        g::ghostty_config_free(c);
    }
}

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: unsafe extern "C" fn(*mut c_void));
}

/// Runs `f` on the main thread, soon (from any thread).
pub fn on_main(f: impl FnOnce() + Send + 'static) {
    unsafe extern "C" fn run(ctx: *mut c_void) {
        let f = unsafe { Box::from_raw(ctx as *mut Box<dyn FnOnce() + Send>) };
        f();
    }
    let boxed: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(f));
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, Box::into_raw(boxed) as *mut c_void, run) };
}

/// Ghostty asks for a tick from its IO and renderer threads: one queued on the main queue at a time.
unsafe extern "C" fn wakeup(_: *mut c_void) {
    if TICK_QUEUED.swap(true, Ordering::AcqRel) {
        return;
    }
    on_main(|| {
        TICK_QUEUED.store(false, Ordering::Release);
        let app = APP.load(Ordering::Acquire);
        if !app.is_null() {
            unsafe { g::ghostty_app_tick(app) };
        }
    });
}

/// What Ghostty asks the app to do: a surface's go to that surface's callbacks; the app's (new window, quit) are
/// Ghostty.app's and not ours.
unsafe extern "C" fn action(_app: g::App, target: g::Target, action: g::Action) -> bool {
    if target.tag != g::TARGET_SURFACE || target.surface.is_null() {
        return false;
    }
    let cb = unsafe { g::ghostty_surface_userdata(target.surface) } as *const host::Callbacks;
    if cb.is_null() {
        return false;
    }
    unsafe { (*cb).action(&action) }
}

/// A C string as Rust's, lossy; empty for null.
///
/// # Safety
/// `p` is null or points to a NUL-terminated string that lives through the call (Ghostty's, in a callback).
pub unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_keeps_only_a_panes_keys() {
        let t = config_text(&Look::default());
        assert!(t.contains("keybind = clear\n"));
        assert!(t.contains("super+c=copy_to_clipboard"));
        assert!(!t.contains("new_window") && !t.contains("new_tab") && !t.contains("close_surface"));
        assert!(t.contains("font-size = 13\n"));
        assert!(t.contains("macos-option-as-alt = true\n"), "⌥ is Meta unless you say (⌥e is Esc e), as in the SwiftUI app");
        assert!(!t.contains("font-family") && !t.contains("palette ="));
        assert!(t.contains("background-opacity = 1\n"), "solid unless you say, as Swift's");
    }

    /// `app.panes.terminal.theme` and `.opacity` as Swift's TerminalLook has them (TerminalTests'
    /// testATerminalsLookIsGhosttysConfig, Looks.swift's terminal(_:in:auto:))
    #[test]
    fn your_terminal_theme_and_opacity_are_ghosttys_config() {
        use next_theme::theme::named;
        let s = next_theme::settings::Settings::default();
        let night = named("night").unwrap();
        let amber = named("amber").unwrap();
        // auto, or an id this app doesn't know: the theme showing's colours
        assert_eq!(terminal_theme("auto"), None);
        assert_eq!(terminal_theme("a-theme-from-later"), None);
        assert_eq!(Look::with(&amber, terminal_theme("auto").as_ref(), &s, 1.), Look::of(&amber, &s));
        assert_eq!(Look::with(&amber, terminal_theme("nope").as_ref(), &s, 1.), Look::of(&amber, &s));
        // a theme's id: that theme's own, whatever theme is showing
        let picked = Look::with(&night, terminal_theme("amber").as_ref(), &s, 1.);
        assert_eq!((picked.background.as_str(), picked.foreground.as_str()), ("#0a0600", "#ffb000"));
        assert_eq!(picked.palette.len(), 16);
        // one it knows with no [terminal]: today's dark terminal, not the showing theme's
        assert_eq!(Look::with(&amber, terminal_theme("night").as_ref(), &s, 1.), Look { opacity: 1., ..Look::default() });
        // the opacity: Ghostty's background-opacity, and the slot round it at the same
        let glass = Look::with(&night, terminal_theme("amber").as_ref(), &s, 0.6);
        assert_eq!(glass.opacity, 0.6);
        assert!(glass.see_through() && !picked.see_through());
        let t = config_text(&glass);
        assert!(t.contains("background-opacity = 0.6\n") && t.contains("background = #0a0600\n"), "{t}");
        assert_eq!(t.matches("background-opacity").count(), 1);
        assert_eq!(glass.margin_rgba(), gpui::Rgba { a: 0.6, ..gpui::rgb(0x0a0600) });
        assert_eq!(picked.margin_rgba(), gpui::rgb(0x0a0600), "solid: the slot as it's always been");
        // kept to 0.1–1, as AppConfig's
        assert_eq!(Look::with(&night, None, &s, 0.01).opacity, next_board::LEAST_OPACITY);
        assert_eq!(Look::with(&night, None, &s, 3.).opacity, 1.);
    }

    /// Ghostty reads the opacity from the config we write (its own parser, not only our text)
    #[test]
    fn ghostty_reads_the_background_opacity() {
        let read = |opacity: f64| unsafe {
            g::ghostty_init(0, null_mut());
            let look = Look { opacity, ..Look::default() };
            let c = config(&look);
            let mut out: f64 = -1.;
            let key = "background-opacity";
            let got = g::ghostty_config_get(c, &mut out as *mut f64 as *mut c_void, key.as_ptr() as *const c_char, key.len());
            g::ghostty_config_free(c);
            got.then_some(out)
        };
        assert_eq!(read(1.), Some(1.));
        assert_eq!(read(0.6), Some(0.6));
    }

    #[test]
    fn the_look_is_the_themes_terminal_and_your_font() {
        let s = next_theme::settings::Settings::parse("[terminal]\nfont = \"SF Mono\"\nfont_size = 15\noption_as_meta = \"left\"\n");
        let amber = Look::of(&next_theme::theme::named("amber").unwrap(), &s);
        assert_eq!((amber.background.as_str(), amber.foreground.as_str()), ("#0a0600", "#ffb000"));
        assert_eq!(amber.palette.len(), 16);
        // #FFB00040 over #0A0600, rounded as the SwiftUI app's ghosttyHex(over:) does
        assert_eq!(amber.selection.as_deref(), Some("#473100"));
        let t = config_text(&amber);
        assert!(t.contains("font-family = \"SF Mono\"\n") && t.contains("font-size = 15\n"));
        assert!(t.contains("macos-option-as-alt = left\n") && t.contains("palette = 15=#ffe2a0\n"));
        let night = Look::of(&next_theme::theme::named("night").unwrap(), &next_theme::settings::Settings::default());
        assert_eq!(night, Look::default(), "a theme with no [terminal]: today's dark terminal");
        assert_eq!(night.background_rgba(), gpui::rgb(0x0e1015));
    }

    /// ⌥ is Meta unless you say, as in the SwiftUI app: Ghostty itself reads macos-option-as-alt = true from the
    /// config we write, so ⌥e is Esc e (its key translation drops ⌥; host.rs translation_flags). With
    /// option_as_meta = "none" it reads false, and ⌥e e composes é through the input method. The keys themselves,
    /// through a window: the demo's self-test (NEXT_TERMINAL_SELFTEST=1, step 6b).
    #[test]
    fn option_is_meta_unless_you_say_and_ghostty_reads_it() {
        use next_theme::settings::Settings;
        let read = |s: &Settings| {
            let look = Look::of(&next_theme::theme::named("night").unwrap(), s);
            unsafe {
                g::ghostty_init(0, null_mut());
                let c = config(&look);
                let mut out: *const c_char = std::ptr::null();
                let key = "macos-option-as-alt";
                let got = g::ghostty_config_get(c, &mut out as *mut _ as *mut c_void, key.as_ptr() as *const c_char, key.len());
                let v = if got { cstr(out) } else { "(none)".into() };
                g::ghostty_config_free(c);
                (look.option_as_alt, v)
            }
        };
        assert_eq!(read(&Settings::default()), ("true".into(), "true".into()));
        assert_eq!(read(&Settings::parse("[terminal]\noption_as_meta = \"none\"\n")), ("false".into(), "false".into()));
        assert_eq!(read(&Settings::parse("[terminal]\noption_as_meta = \"right\"\n")), ("right".into(), "right".into()));
    }
}
