//! A video behind the window (EXT-182's trial): a looping, muted movie in a layer under GPUI's view, the window made
//! see-through, and the theme's sky drawn over it at your Pane opacity (`app.panes.opacity`, the one transparency
//! setting, as each panel's), so the picture shows behind every column and panel alike.
//!
//! Read once at launch (the board's `app.backdrop.*` replaces them once the trial is kept), from the settings file's
//! `[backdrop]` table, or from the environment, which wins:
//! - `movie` / `POINTMAN_NEXT_BACKDROP=<movie>`: the file; unset or empty, the window is as it always was.
//!
//! How much it blurs is your Pane blur (`app.panes.blur`, built in beside Pane opacity), changed live: a Gaussian blur
//! by Core Image, up to `MOST_BLUR` points.
//!
//! The player's layer sits in GPUI's own content view, below GPUI's Metal view, as GPUI puts its blur view
//! (vendor/gpui window.rs `set_background_appearance`): AppKit composites the two, so GPUI draws as before.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::OnceLock;

/// The blur's radius at Pane blur 100%, in points.
pub const MOST_BLUR: f64 = 40.;

/// The trial's settings, from the environment.
#[derive(Clone, Debug, PartialEq)]
pub struct Backdrop {
    pub movie: PathBuf,
}

/// What `POINTMAN_NEXT_BACKDROP` says: None when there's no movie.
pub fn from(movie: Option<&str>) -> Option<Backdrop> {
    let movie = movie.map(str::trim).filter(|m| !m.is_empty())?;
    Some(Backdrop { movie: PathBuf::from(movie) })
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

/// This launch's backdrop, if it has one.
pub fn current() -> Option<&'static Backdrop> {
    static B: OnceLock<Option<Backdrop>> = OnceLock::new();
    B.get_or_init(|| {
        let file: Option<toml::Table> = std::fs::read_to_string(next_theme::settings::path())
            .ok()
            .and_then(|t| t.parse::<toml::Table>().ok())
            .and_then(|t| t.get("backdrop")?.as_table().cloned());
        let v = |env: &str, key: &str| {
            std::env::var(env).ok().or_else(|| file.as_ref()?.get(key).map(|v| v.as_str().map_or(v.to_string(), str::to_string)))
        };
        from(v("POINTMAN_NEXT_BACKDROP", "movie").as_deref())
    })
    .as_ref()
}

/// How much of the sky the root draws: all of it with no backdrop, else your Pane opacity, as each panel draws.
pub fn sky_opacity(panes: f64) -> f32 {
    current().map_or(1., |_| panes as f32)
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
    use std::cell::RefCell;

    thread_local! {
        /// the player, its looper and its view, kept for the window's life
        static KEPT: RefCell<Option<(Retained<AVQueuePlayer>, Retained<AVPlayerLooper>, Retained<NSView>)>> =
            const { RefCell::new(None) };
    }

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
        player.play();
        KEPT.with(|k| *k.borrow_mut() = Some((player, looper, view)));
    }
    apply_blur();
}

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
    fn pane_blur_is_a_radius_up_to_the_most() {
        assert_eq!((radius(0.), radius(0.5), radius(1.)), (0., 20., MOST_BLUR));
        assert_eq!((radius(-1.), radius(3.)), (0., MOST_BLUR), "kept to 0–1");
    }
}
