//! The part of ghostty.h (GhosttyKit's C API, libghostty-spm 2.2.2026102101) the pane uses, by hand. The tests check
//! every struct here against C's own sizes and offsets (src/layout.c), and the action numbers against the header.
#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_void};

pub type App = *mut c_void;
pub type Config = *mut c_void;
pub type Surface = *mut c_void;

pub const PLATFORM_MACOS: u32 = 1;

pub const BACKEND_EXEC: u32 = 0;
pub const BACKEND_HOST_MANAGED: u32 = 1;

pub const CONTEXT_WINDOW: u32 = 0;

pub const MODS_SHIFT: u32 = 1 << 0;
pub const MODS_CTRL: u32 = 1 << 1;
pub const MODS_ALT: u32 = 1 << 2;
pub const MODS_SUPER: u32 = 1 << 3;
pub const MODS_CAPS: u32 = 1 << 4;
pub const MODS_SHIFT_RIGHT: u32 = 1 << 6;
pub const MODS_CTRL_RIGHT: u32 = 1 << 7;
pub const MODS_ALT_RIGHT: u32 = 1 << 8;
pub const MODS_SUPER_RIGHT: u32 = 1 << 9;

pub const KEY_RELEASE: u32 = 0;
pub const KEY_PRESS: u32 = 1;
pub const KEY_REPEAT: u32 = 2;

pub const MOUSE_RELEASE: u32 = 0;
pub const MOUSE_PRESS: u32 = 1;
pub const MOUSE_LEFT: u32 = 1;
pub const MOUSE_RIGHT: u32 = 2;
pub const MOUSE_MIDDLE: u32 = 3;

pub const COLOR_SCHEME_LIGHT: u32 = 0;
pub const COLOR_SCHEME_DARK: u32 = 1;

pub const CLIPBOARD_STANDARD: u32 = 0;
pub const CLIPBOARD_READ_STARTED: u32 = 0;
pub const CLIPBOARD_READ_UNAVAILABLE: u32 = 1;
pub const CLIPBOARD_READ_UNSUPPORTED: u32 = 2;

pub const TARGET_APP: u32 = 0;
pub const TARGET_SURFACE: u32 = 1;

/// apprt.Action.Key: the ones the pane answers (the test reads the rest of the enum from the header)
pub const ACTION_CELL_SIZE: u32 = 25;
pub const ACTION_RENDER: u32 = 27;
pub const ACTION_SET_TITLE: u32 = 33;
pub const ACTION_PWD: u32 = 37;
pub const ACTION_MOUSE_SHAPE: u32 = 38;
pub const ACTION_RING_BELL: u32 = 52;
pub const ACTION_OPEN_URL: u32 = 57;
pub const ACTION_SHOW_CHILD_EXITED: u32 = 58;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct InputKey {
    pub action: u32,
    pub mods: u32,
    pub consumed_mods: u32,
    pub keycode: u32,
    pub text: *const c_char,
    pub unshifted_codepoint: u32,
    pub composing: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EnvVar {
    pub key: *const c_char,
    pub value: *const c_char,
}

pub type ReceiveBuffer = unsafe extern "C" fn(*mut c_void, *const u8, usize);
pub type ReceiveResize = unsafe extern "C" fn(*mut c_void, u16, u16, u32, u32);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SurfaceConfig {
    pub platform_tag: u32,
    /// ghostty_platform_u: { void* nsview } on the Mac
    pub nsview: *mut c_void,
    pub userdata: *mut c_void,
    pub backend: u32,
    pub receive_userdata: *mut c_void,
    pub receive_buffer: Option<ReceiveBuffer>,
    pub receive_resize: Option<ReceiveResize>,
    pub scale_factor: f64,
    pub font_size: f32,
    pub working_directory: *const c_char,
    pub command: *const c_char,
    pub env_vars: *mut EnvVar,
    pub env_var_count: usize,
    pub initial_input: *const c_char,
    pub wait_after_command: bool,
    pub context: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceSize {
    pub columns: u16,
    pub rows: u16,
    pub width_px: u32,
    pub height_px: u32,
    pub cell_width_px: u32,
    pub cell_height_px: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Target {
    pub tag: u32,
    pub surface: Surface,
}

/// ghostty_action_s: its tag, then a union whose biggest member is a few words (read through `payload`)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Action {
    pub tag: u32,
    pub union: ActionUnion,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union ActionUnion {
    pub words: [u64; 3],
    pub set_title: *const c_char,
    pub pwd: *const c_char,
    pub mouse_shape: u32,
    pub cell_size: [u32; 2],
    pub open_url: OpenUrl,
    pub child_exited: ChildExited,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OpenUrl {
    pub kind: u32,
    pub url: *const c_char,
    pub len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ChildExited {
    pub exit_code: u32,
    pub time_ms: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClipboardContent {
    pub mime: *const c_char,
    pub data: *const c_char,
    pub len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClipboardComplete {
    pub contents: *const ClipboardContent,
    pub contents_len: usize,
    pub available: *const *const c_char,
    pub available_len: usize,
    pub confirmed: bool,
    pub remember: bool,
}

#[repr(C)]
pub struct ClipboardConfirm {
    pub contents: *const ClipboardContent,
    pub contents_len: usize,
    pub available: *const *const c_char,
    pub available_len: usize,
    pub name: *const c_char,
    pub can_remember: bool,
}

pub type WakeupCb = unsafe extern "C" fn(*mut c_void);
pub type ActionCb = unsafe extern "C" fn(App, Target, Action) -> bool;
pub type ReadClipboardCb = unsafe extern "C" fn(*mut c_void, u32, *mut c_void, *const *const c_char, usize, bool) -> u32;
pub type ConfirmReadClipboardCb = unsafe extern "C" fn(*mut c_void, *const ClipboardConfirm, *mut c_void, u32);
pub type WriteClipboardCb = unsafe extern "C" fn(*mut c_void, u32, *const ClipboardContent, usize, bool);
pub type CloseSurfaceCb = unsafe extern "C" fn(*mut c_void, bool);

#[repr(C)]
pub struct RuntimeConfig {
    pub userdata: *mut c_void,
    pub supports_selection_clipboard: bool,
    pub wakeup_cb: Option<WakeupCb>,
    pub action_cb: Option<ActionCb>,
    pub read_clipboard_cb: Option<ReadClipboardCb>,
    pub confirm_read_clipboard_cb: Option<ConfirmReadClipboardCb>,
    pub write_clipboard_cb: Option<WriteClipboardCb>,
    pub close_surface_cb: Option<CloseSurfaceCb>,
}

#[repr(C)]
pub struct GString {
    pub ptr: *const c_char,
    pub len: usize,
    pub sentinel: bool,
}

#[repr(C)]
pub struct Text {
    pub tl_px_x: f64,
    pub tl_px_y: f64,
    pub offset_start: u32,
    pub offset_len: u32,
    pub text: *const c_char,
    pub text_len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point {
    pub tag: u32,
    pub coord: u32,
    pub x: u32,
    pub y: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Selection {
    pub top_left: Point,
    pub bottom_right: Point,
    pub rectangle: bool,
}

pub const POINT_SCREEN: u32 = 2;
pub const POINT_VIEWPORT: u32 = 1;
pub const COORD_TOP_LEFT: u32 = 1;
pub const COORD_BOTTOM_RIGHT: u32 = 2;

unsafe extern "C" {
    pub fn ghostty_init(argc: usize, argv: *mut *mut c_char) -> i32;
    pub fn ghostty_config_new() -> Config;
    pub fn ghostty_config_free(c: Config);
    pub fn ghostty_config_load_file(c: Config, path: *const c_char);
    pub fn ghostty_config_finalize(c: Config);
    pub fn ghostty_config_diagnostics_count(c: Config) -> u32;
    /// a config key's value into `out` (an enum's: its name, `*const c_char`); false when it has none
    pub fn ghostty_config_get(c: Config, out: *mut c_void, key: *const c_char, len: usize) -> bool;
    pub fn ghostty_app_new(rt: *const RuntimeConfig, c: Config) -> App;
    pub fn ghostty_app_free(a: App);
    pub fn ghostty_app_tick(a: App);
    pub fn ghostty_app_set_focus(a: App, focused: bool);
    pub fn ghostty_app_keyboard_changed(a: App);
    pub fn ghostty_app_update_config(a: App, c: Config);
    pub fn ghostty_app_set_color_scheme(a: App, scheme: u32);

    pub fn ghostty_surface_config_new() -> SurfaceConfig;
    pub fn ghostty_surface_new(a: App, c: *const SurfaceConfig) -> Surface;
    pub fn ghostty_surface_free(s: Surface);
    pub fn ghostty_surface_userdata(s: Surface) -> *mut c_void;
    pub fn ghostty_surface_update_config(s: Surface, c: Config);
    pub fn ghostty_surface_write_buffer(s: Surface, bytes: *const u8, len: usize);
    pub fn ghostty_surface_process_exit(s: Surface, code: u32, runtime_ms: u64);
    pub fn ghostty_surface_refresh(s: Surface);
    pub fn ghostty_surface_draw(s: Surface);
    pub fn ghostty_surface_set_content_scale(s: Surface, x: f64, y: f64);
    pub fn ghostty_surface_set_focus(s: Surface, focused: bool);
    pub fn ghostty_surface_set_occlusion(s: Surface, visible: bool);
    pub fn ghostty_surface_set_size(s: Surface, w: u32, h: u32);
    pub fn ghostty_surface_size(s: Surface) -> SurfaceSize;
    pub fn ghostty_surface_set_color_scheme(s: Surface, scheme: u32);
    pub fn ghostty_surface_key_translation_mods(s: Surface, mods: u32) -> u32;
    pub fn ghostty_surface_key(s: Surface, key: InputKey) -> bool;
    pub fn ghostty_surface_text(s: Surface, text: *const c_char, len: usize);
    pub fn ghostty_surface_preedit(s: Surface, text: *const c_char, len: usize);
    pub fn ghostty_surface_mouse_captured(s: Surface) -> bool;
    pub fn ghostty_surface_mouse_button(s: Surface, state: u32, button: u32, mods: u32) -> bool;
    pub fn ghostty_surface_mouse_pos(s: Surface, x: f64, y: f64, mods: u32);
    pub fn ghostty_surface_mouse_scroll(s: Surface, dx: f64, dy: f64, mods: i32);
    pub fn ghostty_surface_ime_point(s: Surface, x: *mut f64, y: *mut f64, w: *mut f64, h: *mut f64);
    pub fn ghostty_surface_binding_action(s: Surface, action: *const c_char, len: usize) -> bool;
    pub fn ghostty_surface_complete_clipboard_request(s: Surface, c: *const ClipboardComplete, state: *mut c_void);
    pub fn ghostty_surface_deny_clipboard_request(s: Surface, state: *mut c_void);
    pub fn ghostty_surface_has_selection(s: Surface) -> bool;
    pub fn ghostty_surface_read_selection(s: Surface, out: *mut Text) -> bool;
    pub fn ghostty_surface_read_text(s: Surface, sel: Selection, out: *mut Text) -> bool;
    pub fn ghostty_surface_free_text(s: Surface, t: *mut Text);
    pub fn ghostty_surface_set_display_id(s: Surface, id: u32);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    unsafe extern "C" {
        fn next_terminal_sizeof_ghostty_input_key_s() -> usize;
        fn next_terminal_offsetof_ghostty_input_key_s_keycode() -> usize;
        fn next_terminal_offsetof_ghostty_input_key_s_text() -> usize;
        fn next_terminal_offsetof_ghostty_input_key_s_unshifted_codepoint() -> usize;
        fn next_terminal_offsetof_ghostty_input_key_s_composing() -> usize;
        fn next_terminal_sizeof_ghostty_surface_config_s() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_userdata() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_backend() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_receive_userdata() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_receive_buffer() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_receive_resize() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_scale_factor() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_font_size() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_working_directory() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_command() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_env_vars() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_env_var_count() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_initial_input() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_wait_after_command() -> usize;
        fn next_terminal_offsetof_ghostty_surface_config_s_context() -> usize;
        fn next_terminal_sizeof_ghostty_runtime_config_s() -> usize;
        fn next_terminal_offsetof_ghostty_runtime_config_s_wakeup_cb() -> usize;
        fn next_terminal_offsetof_ghostty_runtime_config_s_close_surface_cb() -> usize;
        fn next_terminal_sizeof_ghostty_surface_size_s() -> usize;
        fn next_terminal_sizeof_ghostty_target_s() -> usize;
        fn next_terminal_sizeof_ghostty_action_s() -> usize;
        fn next_terminal_offsetof_ghostty_action_s_action() -> usize;
        fn next_terminal_sizeof_ghostty_text_s() -> usize;
        fn next_terminal_sizeof_ghostty_clipboard_content_s() -> usize;
        fn next_terminal_sizeof_ghostty_clipboard_complete_s() -> usize;
        fn next_terminal_offsetof_ghostty_clipboard_complete_s_confirmed() -> usize;
        fn next_terminal_offsetof_ghostty_clipboard_complete_s_remember() -> usize;
        fn next_terminal_sizeof_ghostty_string_s() -> usize;
        fn next_terminal_sizeof_ghostty_selection_s() -> usize;
    }

    #[test]
    fn the_structs_are_laid_out_as_c_has_them() {
        unsafe {
            assert_eq!(size_of::<InputKey>(), next_terminal_sizeof_ghostty_input_key_s());
            assert_eq!(offset_of!(InputKey, keycode), next_terminal_offsetof_ghostty_input_key_s_keycode());
            assert_eq!(offset_of!(InputKey, text), next_terminal_offsetof_ghostty_input_key_s_text());
            assert_eq!(offset_of!(InputKey, unshifted_codepoint), next_terminal_offsetof_ghostty_input_key_s_unshifted_codepoint());
            assert_eq!(offset_of!(InputKey, composing), next_terminal_offsetof_ghostty_input_key_s_composing());

            assert_eq!(size_of::<SurfaceConfig>(), next_terminal_sizeof_ghostty_surface_config_s());
            assert_eq!(offset_of!(SurfaceConfig, userdata), next_terminal_offsetof_ghostty_surface_config_s_userdata());
            assert_eq!(offset_of!(SurfaceConfig, backend), next_terminal_offsetof_ghostty_surface_config_s_backend());
            assert_eq!(offset_of!(SurfaceConfig, receive_userdata), next_terminal_offsetof_ghostty_surface_config_s_receive_userdata());
            assert_eq!(offset_of!(SurfaceConfig, receive_buffer), next_terminal_offsetof_ghostty_surface_config_s_receive_buffer());
            assert_eq!(offset_of!(SurfaceConfig, receive_resize), next_terminal_offsetof_ghostty_surface_config_s_receive_resize());
            assert_eq!(offset_of!(SurfaceConfig, scale_factor), next_terminal_offsetof_ghostty_surface_config_s_scale_factor());
            assert_eq!(offset_of!(SurfaceConfig, font_size), next_terminal_offsetof_ghostty_surface_config_s_font_size());
            assert_eq!(offset_of!(SurfaceConfig, working_directory), next_terminal_offsetof_ghostty_surface_config_s_working_directory());
            assert_eq!(offset_of!(SurfaceConfig, command), next_terminal_offsetof_ghostty_surface_config_s_command());
            assert_eq!(offset_of!(SurfaceConfig, env_vars), next_terminal_offsetof_ghostty_surface_config_s_env_vars());
            assert_eq!(offset_of!(SurfaceConfig, env_var_count), next_terminal_offsetof_ghostty_surface_config_s_env_var_count());
            assert_eq!(offset_of!(SurfaceConfig, initial_input), next_terminal_offsetof_ghostty_surface_config_s_initial_input());
            assert_eq!(offset_of!(SurfaceConfig, wait_after_command), next_terminal_offsetof_ghostty_surface_config_s_wait_after_command());
            assert_eq!(offset_of!(SurfaceConfig, context), next_terminal_offsetof_ghostty_surface_config_s_context());

            assert_eq!(size_of::<RuntimeConfig>(), next_terminal_sizeof_ghostty_runtime_config_s());
            assert_eq!(offset_of!(RuntimeConfig, wakeup_cb), next_terminal_offsetof_ghostty_runtime_config_s_wakeup_cb());
            assert_eq!(offset_of!(RuntimeConfig, close_surface_cb), next_terminal_offsetof_ghostty_runtime_config_s_close_surface_cb());
            assert_eq!(size_of::<SurfaceSize>(), next_terminal_sizeof_ghostty_surface_size_s());
            assert_eq!(size_of::<Target>(), next_terminal_sizeof_ghostty_target_s());
            // ours may be smaller than the whole union, never bigger, and both are passed by address (> 16 bytes)
            assert!(size_of::<Action>() <= next_terminal_sizeof_ghostty_action_s());
            assert!(size_of::<Action>() > 16);
            assert_eq!(offset_of!(Action, union), next_terminal_offsetof_ghostty_action_s_action());
            assert_eq!(size_of::<Text>(), next_terminal_sizeof_ghostty_text_s());
            assert_eq!(size_of::<ClipboardContent>(), next_terminal_sizeof_ghostty_clipboard_content_s());
            assert_eq!(size_of::<ClipboardComplete>(), next_terminal_sizeof_ghostty_clipboard_complete_s());
            assert_eq!(offset_of!(ClipboardComplete, confirmed), next_terminal_offsetof_ghostty_clipboard_complete_s_confirmed());
            assert_eq!(offset_of!(ClipboardComplete, remember), next_terminal_offsetof_ghostty_clipboard_complete_s_remember());
            assert_eq!(size_of::<GString>(), next_terminal_sizeof_ghostty_string_s());
            assert_eq!(size_of::<Selection>(), next_terminal_sizeof_ghostty_selection_s());
        }
    }

    /// The action numbers we answer, as the header's enum counts them.
    #[test]
    fn the_action_numbers_match_the_header() {
        let h = std::fs::read_to_string(env!("GHOSTTY_HEADER")).unwrap();
        let start = h.find("// apprt.Action.Key").expect("the action enum");
        let body = &h[start..];
        let body = &body[body.find('{').unwrap() + 1..body.find("} ghostty_action_tag_e").unwrap()];
        let names: Vec<&str> = body.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        let at = |n: &str| names.iter().position(|x| *x == n).unwrap_or_else(|| panic!("{n} not in the header")) as u32;
        assert_eq!(at("GHOSTTY_ACTION_CELL_SIZE"), ACTION_CELL_SIZE);
        assert_eq!(at("GHOSTTY_ACTION_RENDER"), ACTION_RENDER);
        assert_eq!(at("GHOSTTY_ACTION_SET_TITLE"), ACTION_SET_TITLE);
        assert_eq!(at("GHOSTTY_ACTION_PWD"), ACTION_PWD);
        assert_eq!(at("GHOSTTY_ACTION_MOUSE_SHAPE"), ACTION_MOUSE_SHAPE);
        assert_eq!(at("GHOSTTY_ACTION_RING_BELL"), ACTION_RING_BELL);
        assert_eq!(at("GHOSTTY_ACTION_OPEN_URL"), ACTION_OPEN_URL);
        assert_eq!(at("GHOSTTY_ACTION_SHOW_CHILD_EXITED"), ACTION_SHOW_CHILD_EXITED);
    }
}
