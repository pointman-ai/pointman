//! A video behind the window (EXT-182's trial): a looping, muted movie in a layer under GPUI's view, the window made
//! see-through, and the theme's sky drawn over it at your Pane opacity (`app.panes.opacity`, the one transparency
//! setting, as each panel's), so the picture shows behind every column and panel alike.
//!
//! The movie is the environment's (`POINTMAN_NEXT_BACKDROP=<movie>`), else your `app.ext.ambient.movie` (the ambient
//! extension's own setting, set on its page in Settings: EXT-190), else the settings file's `[backdrop] movie`; none of
//! them, or empty, and the window is as it always was. Your setting and the file's count only while the ambient extension
//! is installed: removing it takes the movie away (`set_ambient`). A movie with no `/` is a file in Pointman Next's backdrop folder
//! (`~/Library/Application Support/Pointman Next/backdrop/`), a leading `~` is your home, and a path is itself. The
//! environment and the file are read once at launch; your setting is followed as it changes (`set_movie`, then `follow`
//! swaps the movie under the window).
//!
//! How much it blurs is your Pane blur (`app.panes.blur`, built in beside Pane opacity), changed live: a Gaussian blur
//! by Core Image, up to `MOST_BLUR` points.
//!
//! Its sound is your `app.ext.ambient.volume` (0 to 1; unset or 0: muted), followed live, and nothing while you're in a
//! call here. It pauses, never stops, while nobody can see it: the window minimised or covered (its occlusion state),
//! the screen locked or asleep, or the Mac on battery; it goes on from the same frame when that ends (`plays`).
//!
//! The player's layer sits in GPUI's own content view, below GPUI's Metal view, as GPUI puts its blur view
//! (vendor/gpui window.rs `set_background_appearance`): AppKit composites the two, so GPUI draws as before.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The blur's radius at Pane blur 100%, in points.
pub const MOST_BLUR: f64 = 40.;

/// The trial's settings, from the environment.
#[derive(Clone, Debug, PartialEq)]
pub struct Backdrop {
    pub movie: PathBuf,
}

/// Where a movie named by its file's name alone is, in your home.
pub const FOLDER: &str = "Library/Application Support/Pointman Next/backdrop";

/// What `POINTMAN_NEXT_BACKDROP` says: None when there's no movie.
pub fn from(movie: Option<&str>) -> Option<Backdrop> {
    let movie = movie.map(str::trim).filter(|m| !m.is_empty())?;
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    Some(Backdrop { movie: movie_path(movie, &home) })
}

/// A movie's file: a name with no `/` is one in the backdrop folder (`FOLDER`), `~/…` is in your home, else as written.
pub fn movie_path(movie: &str, home: &Path) -> PathBuf {
    match movie.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if !movie.contains('/') => home.join(FOLDER).join(movie),
        None => PathBuf::from(movie),
    }
}

/// Pane blur (0 to 1) as the blur's radius in points.
pub fn radius(blur: f64) -> f64 {
    blur.clamp(0., 1.) * MOST_BLUR
}

thread_local! {
    /// the radius your Pane blur asks for, and the one the layer has (None: not yet set on it)
    static WANT: Cell<f64> = const { Cell::new(0.) };
    static HAS: Cell<Option<f64>> = const { Cell::new(None) };
}

/// Your Pane blur, now or as it changes: the movie's layer takes it at once, or when it's made.
pub fn set_blur(blur: f64) {
    WANT.with(|w| w.set(radius(blur)));
    apply_blur();
}

/// The ambient extension's movie among your settings (EXT-190: its page in Settings writes it).
pub const MOVIE_KEY: &str = "app.ext.ambient.movie";

/// The ambient extension's volume among your settings: 0 to 1, unset or 0 muted.
pub const VOLUME_KEY: &str = "app.ext.ambient.volume";

/// The movie's volume: your setting kept to 0–1 (not set, or not a number: 0, muted), and 0 while you're in a call.
pub fn volume(setting: Option<&serde_json::Value>, in_call: bool) -> f32 {
    if in_call {
        return 0.;
    }
    setting.and_then(serde_json::Value::as_f64).filter(|v| v.is_finite()).map_or(0., |v| v.clamp(0., 1.) as f32)
}

/// What the Mac says about who could see the movie now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    /// some of the window is on screen: not minimised, not covered, on this Space
    pub visible: bool,
    /// the display (or the whole Mac) is asleep
    pub asleep: bool,
    pub locked: bool,
    pub on_battery: bool,
}

impl Default for Seen {
    fn default() -> Seen {
        Seen { visible: true, asleep: false, locked: false, on_battery: false }
    }
}

/// Whether the movie plays: only while someone could see it, and not on battery.
pub fn plays(s: Seen) -> bool {
    s.visible && !s.asleep && !s.locked && !s.on_battery
}

thread_local! {
    /// what the Mac says now (`watch` keeps it), your volume setting, whether you're in a call
    static SEEN: Cell<Seen> = Cell::new(Seen::default());
    static VOLUME: std::cell::RefCell<Option<serde_json::Value>> = const { std::cell::RefCell::new(None) };
    static IN_CALL: Cell<bool> = const { Cell::new(false) };
    /// what the player has: playing, and its volume (None: not yet set on it)
    static PLAYING: Cell<Option<bool>> = const { Cell::new(None) };
    static LOUD: Cell<Option<f32>> = const { Cell::new(None) };
}

/// Your `app.ext.ambient.volume` as the board has it now: the player takes it at once, or when it's made.
pub fn set_volume(setting: Option<&serde_json::Value>) {
    VOLUME.with(|v| *v.borrow_mut() = setting.cloned());
    apply_sound();
}

/// Whether you're in a call in this app (each draw says): the movie is quiet while you are.
pub fn set_in_call(in_call: bool) {
    IN_CALL.with(|c| c.set(in_call));
    apply_sound();
}

/// One of the Mac's states changed: the player plays or pauses to match.
fn seen(change: impl FnOnce(&mut Seen)) {
    let mut s = SEEN.with(Cell::get);
    change(&mut s);
    SEEN.with(|c| c.set(s));
    apply_play();
}

/// This launch's environment's movie and the settings file's, read once: (environment, file).
fn launch() -> &'static (Option<Backdrop>, Option<Backdrop>) {
    static B: OnceLock<(Option<Backdrop>, Option<Backdrop>)> = OnceLock::new();
    B.get_or_init(|| {
        let file: Option<toml::Table> = std::fs::read_to_string(next_theme::settings::path())
            .ok()
            .and_then(|t| t.parse::<toml::Table>().ok())
            .and_then(|t| t.get("backdrop")?.as_table().cloned());
        let in_file = file.as_ref().and_then(|f| f.get("movie")).map(|v| v.as_str().map_or(v.to_string(), str::to_string));
        (from(std::env::var("POINTMAN_NEXT_BACKDROP").ok().as_deref()), from(in_file.as_deref()))
    })
}

/// Which movie: the environment's, else (while the ambient extension is installed) your setting's, else the file's.
pub fn chosen(env: Option<&Backdrop>, setting: Option<&Backdrop>, file: Option<&Backdrop>, ambient: bool) -> Option<Backdrop> {
    env.or(setting.or(file).filter(|_| ambient)).cloned()
}

/// Whether the ambient extension is installed, from the board's extensions: an empty list (not read yet) keeps what
/// it was, so the movie doesn't go while the list loads.
pub fn set_ambient(extensions: &[next_board::Extension]) {
    if !extensions.is_empty() {
        let on = extensions.iter().any(|e| e.id == "ambient" && next_board::extensions::installed(e));
        AMBIENT.with(|a| a.set(on));
    }
}

/// Your `app.ext.ambient.movie` as the board has it now (None: not set, or not words): the window follows it.
pub fn set_movie(setting: Option<&serde_json::Value>) {
    let b = from(setting.and_then(serde_json::Value::as_str));
    SETTING.with(|s| *s.borrow_mut() = b);
}

/// The movie the window should show now.
pub fn current() -> Option<Backdrop> {
    let (env, file) = launch();
    SETTING.with(|s| chosen(env.as_ref(), s.borrow().as_ref(), file.as_ref(), AMBIENT.with(Cell::get)))
}

thread_local! {
    /// whether the ambient extension is installed (`set_ambient`): none until the board's extensions are read
    static AMBIENT: Cell<bool> = const { Cell::new(false) };
    /// your setting's movie (`set_movie`)
    static SETTING: std::cell::RefCell<Option<Backdrop>> = const { std::cell::RefCell::new(None) };
    /// the movie under the window now (`attach`), None: none
    static SHOWN: std::cell::RefCell<Option<Backdrop>> = const { std::cell::RefCell::new(None) };
}

/// How much of the sky the root draws: all of it with no backdrop, else your Pane opacity, as each panel draws.
pub fn sky_opacity(panes: f64) -> f32 {
    SHOWN.with(|s| s.borrow().as_ref().map_or(1., |_| panes as f32))
}

/// The window shows the movie `current` says, as it changes: the old one goes, the new one comes (each draw asks;
/// nothing's done while it's the same).
pub fn follow(window: &mut gpui::Window) {
    let want = current();
    if SHOWN.with(|s| *s.borrow() == want) {
        return;
    }
    detach(window);
    attach(window);
}

#[cfg(target_os = "macos")]
pub fn attach(window: &mut gpui::Window) {
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSAutoresizingMaskOptions, NSView, NSWindowOrderingMode};
    use objc2_av_foundation::{
        AVLayerVideoGravityResizeAspectFill, AVPlayerItem, AVPlayerLayer, AVPlayerLooper, AVQueuePlayer,
    };
    use objc2_foundation::{NSArray, NSString, NSURL};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Some(b) = current() else { return };
    let Some(m) = MainThreadMarker::new() else { return };
    if KEPT.with(|k| k.borrow().is_some()) {
        return;
    }
    let Ok(h) = HasWindowHandle::window_handle(&*window) else { return };
    let RawWindowHandle::AppKit(a) = h.as_raw() else { return };
    // SAFETY: GPUI's window handle is its Metal NSView, alive as long as the window
    let Some(gpui_view) = (unsafe { Retained::retain(a.ns_view.as_ptr() as *mut NSView) }) else { return };
    let Some(content) = (unsafe { gpui_view.superview() }) else { return };
    window.set_background_appearance(gpui::WindowBackgroundAppearance::Transparent);
    unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&b.movie.to_string_lossy()));
        let item = AVPlayerItem::playerItemWithURL(&url, m);
        let player = AVQueuePlayer::queuePlayerWithItems(&NSArray::new(), m);
        player.setMuted(true);
        // a background shouldn't keep the Mac from sleeping its display
        player.setPreventsDisplaySleepDuringVideoPlayback(false);
        let looper = AVPlayerLooper::playerLooperWithPlayer_templateItem(&player, &item);
        let layer = AVPlayerLayer::playerLayerWithPlayer(Some(&player));
        if let Some(g) = AVLayerVideoGravityResizeAspectFill {
            layer.setVideoGravity(g);
        }
        let view = NSView::initWithFrame(m.alloc(), content.bounds());
        view.setLayer(Some(&layer));
        view.setWantsLayer(true);
        view.setLayerUsesCoreImageFilters(true);
        LAYER.with(|l| *l.borrow_mut() = Some(layer.clone()));
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        content.addSubview_positioned_relativeTo(&view, NSWindowOrderingMode::Below, Some(&gpui_view));
        if let Some(w) = content.window() {
            watch(&w);
        }
        KEPT.with(|k| *k.borrow_mut() = Some((player, looper, view)));
    }
    SHOWN.with(|s| *s.borrow_mut() = Some(b));
    apply_blur();
    apply_sound();
    apply_play();
}

/// The player plays while `plays` says so, else pauses where it is (a pause keeps its place, so it goes on from there).
#[cfg(target_os = "macos")]
fn apply_play() {
    let want = plays(SEEN.with(Cell::get));
    if PLAYING.with(Cell::get) == Some(want) {
        return;
    }
    let Some(player) = KEPT.with(|k| k.borrow().as_ref().map(|(p, _, _)| p.clone())) else { return };
    // SAFETY: on the main thread, as every draw and every observer here is
    unsafe {
        if want {
            player.play();
        } else {
            player.pause();
        }
    }
    PLAYING.with(|p| p.set(Some(want)));
}

#[cfg(not(target_os = "macos"))]
fn apply_play() {}

/// The player's volume is `volume`'s, muted at 0.
#[cfg(target_os = "macos")]
fn apply_sound() {
    let want = volume(VOLUME.with(|v| v.borrow().clone()).as_ref(), IN_CALL.with(Cell::get));
    if LOUD.with(Cell::get) == Some(want) {
        return;
    }
    let Some(player) = KEPT.with(|k| k.borrow().as_ref().map(|(p, _, _)| p.clone())) else { return };
    // SAFETY: on the main thread
    unsafe {
        player.setVolume(want);
        player.setMuted(want <= 0.);
    }
    LOUD.with(|l| l.set(Some(want)));
}

#[cfg(not(target_os = "macos"))]
fn apply_sound() {}

/// Follows, for the app's life, whether the window is on screen, the screen locked or asleep, and the Mac on battery
/// (once: the first window with a movie).
#[cfg(target_os = "macos")]
fn watch(window: &objc2_app_kit::NSWindow) {
    use std::ffi::c_void;
    use std::ptr::NonNull;

    use objc2_app_kit::{
        NSWindowDidChangeOcclusionStateNotification, NSWindowOcclusionState, NSWorkspace, NSWorkspaceDidWakeNotification,
        NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification, NSWorkspaceWillSleepNotification,
    };
    use objc2_foundation::{NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSOperationQueue, NSString};

    if WATCHING.with(|w| w.replace(true)) {
        return;
    }
    let shown = |w: &objc2_app_kit::NSWindow| w.occlusionState().contains(NSWindowOcclusionState::Visible);
    let on_screen = shown(window);
    seen(|s| {
        s.visible = on_screen;
        s.on_battery = on_battery();
    });
    let main = NSOperationQueue::mainQueue();
    let mut kept = Vec::new();
    let mut on = |center: &NSNotificationCenter, name: &NSString, object: Option<&objc2::runtime::AnyObject>, f: fn(&NSNotification)| {
        let block = block2::RcBlock::new(move |n: NonNull<NSNotification>| f(unsafe { n.as_ref() }));
        // SAFETY: AppKit's names; the block runs on the main queue, where the player and these states live
        kept.push(unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), object, Some(&main), &block) });
    };
    let window_object: &objc2::runtime::AnyObject = window.as_ref();
    on(&NSNotificationCenter::defaultCenter(), unsafe { NSWindowDidChangeOcclusionStateNotification }, Some(window_object), |n| {
        let Some(w) = n.object().and_then(|o| o.downcast::<objc2_app_kit::NSWindow>().ok()) else { return };
        let visible = w.occlusionState().contains(NSWindowOcclusionState::Visible);
        seen(|s| s.visible = visible);
    });
    let ws = NSWorkspace::sharedWorkspace().notificationCenter();
    for name in unsafe { [NSWorkspaceScreensDidSleepNotification, NSWorkspaceWillSleepNotification] } {
        on(&ws, name, None, |_| seen(|s| s.asleep = true));
    }
    for name in unsafe { [NSWorkspaceScreensDidWakeNotification, NSWorkspaceDidWakeNotification] } {
        on(&ws, name, None, |_| seen(|s| s.asleep = false));
    }
    let dist = NSDistributedNotificationCenter::defaultCenter();
    on(&dist, &NSString::from_str("com.apple.screenIsLocked"), None, |_| seen(|s| s.locked = true));
    on(&dist, &NSString::from_str("com.apple.screenIsUnlocked"), None, |_| seen(|s| s.locked = false));
    WATCHERS.with(|w| *w.borrow_mut() = kept);

    // the power source: IOKit tells the main run loop each time it changes
    extern "C" fn power_changed(_: *mut c_void) {
        let b = on_battery();
        seen(|s| s.on_battery = b);
    }
    // SAFETY: IOKit's and CoreFoundation's calls as documented; the source is added once and kept for the app's life
    unsafe {
        let source = IOPSNotificationCreateRunLoopSource(power_changed, std::ptr::null_mut());
        if !source.is_null() {
            CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
        }
    }
}

/// Whether the Mac runs on its battery now (IOKit's providing power source).
#[cfg(target_os = "macos")]
fn on_battery() -> bool {
    use objc2_foundation::NSString;
    // SAFETY: the snapshot is ours to release; the type is a CFString inside it (toll-free an NSString), read before
    unsafe {
        let info = IOPSCopyPowerSourcesInfo();
        if info.is_null() {
            return false;
        }
        let kind = IOPSGetProvidingPowerSourceType(info);
        let battery = !kind.is_null() && (*(kind as *const NSString)).to_string() == "Battery Power";
        CFRelease(info);
        battery
    }
}

#[cfg(target_os = "macos")]
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> *const std::ffi::c_void;
    fn IOPSGetProvidingPowerSourceType(snapshot: *const std::ffi::c_void) -> *const std::ffi::c_void;
    fn IOPSNotificationCreateRunLoopSource(
        callback: extern "C" fn(*mut std::ffi::c_void),
        context: *mut std::ffi::c_void,
    ) -> *mut std::ffi::c_void;
}

#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const std::ffi::c_void);
    fn CFRunLoopGetMain() -> *mut std::ffi::c_void;
    fn CFRunLoopAddSource(rl: *mut std::ffi::c_void, source: *mut std::ffi::c_void, mode: *const std::ffi::c_void);
    static kCFRunLoopCommonModes: *const std::ffi::c_void;
}

/// The movie under the window goes, and the window is solid again.
#[cfg(target_os = "macos")]
fn detach(window: &mut gpui::Window) {
    let Some((player, _looper, view)) = KEPT.with(|k| k.borrow_mut().take()) else {
        SHOWN.with(|s| *s.borrow_mut() = None);
        return;
    };
    // SAFETY: on the main thread, as every draw is
    unsafe { player.pause() };
    view.removeFromSuperview();
    LAYER.with(|l| *l.borrow_mut() = None);
    HAS.with(|h| h.set(None));
    PLAYING.with(|p| p.set(None));
    LOUD.with(|l| l.set(None));
    SHOWN.with(|s| *s.borrow_mut() = None);
    window.set_background_appearance(gpui::WindowBackgroundAppearance::Opaque);
}

#[cfg(not(target_os = "macos"))]
fn detach(_: &mut gpui::Window) {}

/// The movie's layer gets the radius your Pane blur asks for, when it differs from the one it has.
#[cfg(target_os = "macos")]
fn apply_blur() {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::msg_send;
    use objc2_foundation::{NSArray, NSNumber, NSString};

    let want = WANT.with(Cell::get);
    if HAS.with(Cell::get) == Some(want) {
        return;
    }
    let Some(layer) = LAYER.with(|l| l.borrow().clone()) else { return };
    unsafe {
        if want <= 0. {
            layer.setFilters(None);
        } else {
            let Some(cls) = AnyClass::get(c"CIFilter") else { return };
            let f: Option<Retained<AnyObject>> = msg_send![cls, filterWithName: &*NSString::from_str("CIGaussianBlur")];
            let Some(f) = f else { return };
            let _: () = msg_send![&*f, setValue: &*NSNumber::new_f64(want), forKey: &*NSString::from_str("inputRadius")];
            layer.setFilters(Some(&NSArray::from_retained_slice(&[f])));
        }
    }
    HAS.with(|h| h.set(Some(want)));
}

#[cfg(not(target_os = "macos"))]
fn apply_blur() {}

#[cfg(not(target_os = "macos"))]
pub fn attach(_: &mut gpui::Window) {}

#[cfg(target_os = "macos")]
thread_local! {
    /// the movie's layer, which the blur goes on
    static LAYER: std::cell::RefCell<Option<objc2::rc::Retained<objc2_av_foundation::AVPlayerLayer>>> = const { std::cell::RefCell::new(None) };
    /// the player, its looper and its view, while a movie shows
    #[allow(clippy::type_complexity)]
    static KEPT: std::cell::RefCell<Option<(
        objc2::rc::Retained<objc2_av_foundation::AVQueuePlayer>,
        objc2::rc::Retained<objc2_av_foundation::AVPlayerLooper>,
        objc2::rc::Retained<objc2_app_kit::NSView>,
    )>> = const { std::cell::RefCell::new(None) };
    /// `watch`'s observers, kept for the app's life, and whether it's begun
    static WATCHERS: std::cell::RefCell<Vec<objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2::runtime::NSObjectProtocol>>>> = const { std::cell::RefCell::new(Vec::new()) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_movie_is_no_backdrop() {
        assert_eq!(from(None), None);
        assert_eq!(from(Some("  ")), None);
        assert_eq!(from(Some("/m.mp4")), Some(Backdrop { movie: PathBuf::from("/m.mp4") }));
    }

    #[test]
    fn a_bare_name_is_in_the_backdrop_folder_and_a_tilde_is_your_home() {
        let home = Path::new("/Users/me");
        let folder = "/Users/me/Library/Application Support/Pointman Next/backdrop";
        assert_eq!(movie_path("loft-window-wide-7680.mp4", home), PathBuf::from(format!("{folder}/loft-window-wide-7680.mp4")));
        assert_eq!(movie_path("~/Documents/ambient/rain.mp4", home), PathBuf::from("/Users/me/Documents/ambient/rain.mp4"));
        assert_eq!(movie_path("/Volumes/m/rain.mp4", home), PathBuf::from("/Volumes/m/rain.mp4"), "a path keeps working");
        let named = from(Some(" rain.mp4 ")).map(|b| b.movie);
        assert!(named.as_ref().is_some_and(|m| m.ends_with("Pointman Next/backdrop/rain.mp4") && m.is_absolute()), "{named:?}");
    }

    #[test]
    fn the_environment_wins_then_your_setting_then_the_file() {
        let b = |m: &str| from(Some(m));
        let (env, setting, file) = (b("/env.mp4"), b("/setting.mp4"), b("/file.mp4"));
        assert_eq!(chosen(env.as_ref(), setting.as_ref(), file.as_ref(), true), env);
        assert_eq!(chosen(None, setting.as_ref(), file.as_ref(), true), setting, "app.ext.ambient.movie over the file's");
        assert_eq!(chosen(None, None, file.as_ref(), true), file, "the file's keeps working");
        assert_eq!(chosen(None, None, None, true), None);
    }

    #[test]
    fn removing_the_ambient_extension_takes_the_movie_away_but_not_the_environments() {
        let b = |m: &str| from(Some(m));
        let (env, setting, file) = (b("/env.mp4"), b("/setting.mp4"), b("/file.mp4"));
        assert_eq!(chosen(None, setting.as_ref(), file.as_ref(), false), None, "not installed: no movie");
        assert_eq!(chosen(env.as_ref(), setting.as_ref(), file.as_ref(), false), env, "the environment's is a developer's");
        let ext = |id: &str, ready: bool| {
            let mut e = next_board::Extension::default();
            e.id = id.into();
            if ready {
                e.state = next_board::pb::extension::State::STATE_READY.into();
            }
            e
        };
        set_ambient(&[ext("ambient", true), ext("cam", true)]);
        assert!(AMBIENT.with(Cell::get), "installed");
        set_ambient(&[]);
        assert!(AMBIENT.with(Cell::get), "the list not read yet: kept");
        set_ambient(&[ext("ambient", false), ext("cam", true)]);
        assert!(!AMBIENT.with(Cell::get), "removed from every machine");
    }

    #[test]
    fn your_setting_is_followed_as_it_changes() {
        set_movie(Some(&serde_json::json!("/m/rain.mp4")));
        assert_eq!(SETTING.with(|s| s.borrow().clone()), from(Some("/m/rain.mp4")));
        set_movie(Some(&serde_json::json!("  ")));
        assert_eq!(SETTING.with(|s| s.borrow().clone()), None, "empty: none");
        set_movie(Some(&serde_json::json!(3)));
        assert_eq!(SETTING.with(|s| s.borrow().clone()), None, "not words: none");
        set_movie(None);
        assert_eq!(SETTING.with(|s| s.borrow().clone()), None);
    }

    #[test]
    fn your_volume_is_kept_to_0_1_and_quiet_in_a_call() {
        let v = |j: serde_json::Value| volume(Some(&j), false);
        assert_eq!((volume(None, false), v(serde_json::json!(0))), (0., 0.), "unset or 0: muted");
        assert_eq!((v(serde_json::json!(0.4)), v(serde_json::json!(1))), (0.4, 1.));
        assert_eq!((v(serde_json::json!(-2)), v(serde_json::json!(7))), (0., 1.), "kept to 0–1");
        assert_eq!((v(serde_json::json!("0.5")), v(serde_json::Value::Null)), (0., 0.), "not a number: muted");
        assert_eq!(volume(Some(&serde_json::json!(0.8)), true), 0., "quiet while you're in a call");
    }

    #[test]
    fn it_plays_only_while_someone_could_see_it_and_not_on_battery() {
        let on = Seen::default();
        assert!(plays(on), "on screen, awake, unlocked, on power");
        assert!(!plays(Seen { visible: false, ..on }), "minimised or covered");
        assert!(!plays(Seen { asleep: true, ..on }), "the display asleep");
        assert!(!plays(Seen { locked: true, ..on }), "the screen locked");
        assert!(!plays(Seen { on_battery: true, ..on }), "on battery");
        assert!(!plays(Seen { visible: false, on_battery: true, ..on }));
    }

    #[test]
    fn a_change_is_kept_and_undone() {
        seen(|s| s.locked = true);
        assert!(!plays(SEEN.with(Cell::get)));
        seen(|s| s.locked = false);
        assert!(plays(SEEN.with(Cell::get)), "unlocked: it goes on");
    }

    #[test]
    fn pane_blur_is_a_radius_up_to_the_most() {
        assert_eq!((radius(0.), radius(0.5), radius(1.)), (0., 20., MOST_BLUR));
        assert_eq!((radius(-1.), radius(3.)), (0., MOST_BLUR), "kept to 0–1");
    }
}
