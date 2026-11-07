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
    pub background: String,
    pub foreground: String,
    pub cursor: String,
}

impl Default for Look {
    fn default() -> Self {
        // today's dark terminal, for a theme with no [terminal] of its own (MB-380)
        Look { font_size: 13.0, background: "#0e1015".into(), foreground: "#e6e6e6".into(), cursor: "#f5a623".into() }
    }
}

/// Ghostty's config: the SwiftUI app's (TerminalEngine.base), and only the keys a pane wants Ghostty to keep. Every
/// other key goes on to the pty; ⌘ keys the app binds never reach here (GPUI takes them first, see host.rs).
pub fn config_text(look: &Look) -> String {
    format!(
        "font-size = {}\nbackground = {}\nforeground = {}\ncursor-color = {}\ncursor-style = block\n\
         window-padding-x = 0\nwindow-padding-y = 0\nwindow-padding-balance = false\n\
         macos-option-as-alt = true\nconfirm-close-surface = false\nshell-integration = none\n\
         term = xterm-256color\nwindow-inherit-working-directory = false\n\
         keybind = clear\n\
         keybind = super+c=copy_to_clipboard\nkeybind = super+v=paste_from_clipboard\n\
         keybind = super+a=select_all\n\
         keybind = shift+page_up=scroll_page_up\nkeybind = shift+page_down=scroll_page_down\n\
         keybind = super+home=scroll_to_top\nkeybind = super+end=scroll_to_bottom\n",
        look.font_size, look.background, look.foreground, look.cursor
    )
}

/// The app, made once (on the main thread).
pub fn app() -> g::App {
    let app = APP.load(Ordering::Acquire);
    if !app.is_null() {
        return app;
    }
    unsafe {
        g::ghostty_init(0, null_mut());
        let config = config(&Look::default());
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

pub fn cstr(p: *const c_char) -> String {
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
    }
}
