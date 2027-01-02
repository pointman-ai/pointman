//! A web page's view in its panel (VEL-85): a WKWebView, an NSView over GPUI's own, as the risk check found works
//! (spike/vel29-risks, check 1: it draws, clips and scrolls; GPUI can't draw over it; it keeps the ⌘-keys; a click on
//! GPUI doesn't take the keys back). So, as next-terminal's host does for a terminal:
//!
//!   - the panel's canvas places it at its bounds, clipped to what's visible, every frame (`Page::place`);
//!   - the window's last element (`sweep`) hides a page that frame didn't draw (its panel off screen, another screen
//!     up), and gives its keys back;
//!   - where GPUI draws over it (a menu: next-terminal's covers) it's hidden while that's there;
//!   - while it has the keys, a local event monitor sends the browser's ⌘-keys to it (⌘R reload, ⌘[ back, ⌘]
//!     forward), leaves it the editing ones (⌘C ⌘V ⌘X ⌘A ⌘Z), and gives every other ⌘-key and Esc to GPUI first
//!     (⌘W closes the panel, ⌘K the bar…), as Swift's page panel does through the responder chain; an extension's page
//!     can ask for Esc alone while it has somewhere to go back to (EXT-284, page_pane.rs's `esc_of`);
//!   - a click in it says so (`take_clicked`), so its panel takes GPUI's focus; a click anywhere else of the window's
//!     takes the keys back to GPUI.
//!
//! Its website data is the default store, kept, so a sign-in lasts (Swift's WebPageModel). Nothing here runs in a test
//! window: with no AppKit view to sit on, no web view is made.

use gpui::{Bounds, Pixels, px};

/// Where a key goes while a page has the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyGoes {
    /// ⌘R: the page again
    Reload,
    /// ⌘[: the page before (nothing when there's none)
    Back,
    /// ⌘]: the page after (nothing when there's none)
    Forward,
    /// to the page: typing, its fields' editing keys
    Page,
    /// to the app: GPUI takes the keys back first, then has this one
    App,
}

/// AppKit's key code for Esc
pub const ESC: u16 = 53;

/// What a key does while the page has the keys: `chars` as AppKit gives them ignoring modifiers; `page_esc`, the page
/// asked for Esc (with ⌘, ⌃ or ⌥ it's still the app's, so there's always a key out).
pub fn key_goes(chars: &str, key_code: u16, cmd: bool, ctrl: bool, opt: bool, page_esc: bool) -> KeyGoes {
    if key_code == ESC {
        return if page_esc && !(cmd || ctrl || opt) { KeyGoes::Page } else { KeyGoes::App };
    }
    if !cmd {
        return KeyGoes::Page;
    }
    if ctrl || opt {
        return KeyGoes::App;
    }
    let lower = chars.to_lowercase();
    match lower.as_str() {
        "r" => KeyGoes::Reload,
        "[" => KeyGoes::Back,
        "]" => KeyGoes::Forward,
        // a field's own: copy, paste, cut, select all, undo (⇧⌘Z redo)
        "c" | "v" | "x" | "a" | "z" => KeyGoes::Page,
        // ⌘ and an arrow (AppKit's function-key characters): a field's line and word moves
        s if s.chars().next().is_some_and(|c| ('\u{F700}'..='\u{F703}').contains(&c)) => KeyGoes::Page,
        _ => KeyGoes::App,
    }
}

/// Where a page sits, as AppKit wants it: GPUI's bounds and clip (window points, top-left), the height of GPUI's
/// view (AppKit counts up from its bottom unless it's flipped), and its bottom corners' radius (points), its top ones'
/// too when its top is its frame's (`top`: no bar over it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub bounds: Bounds<Pixels>,
    pub clip: Bounds<Pixels>,
    pub parent_h: f64,
    pub radius: f32,
    pub top: bool,
}

fn f(p: Pixels) -> f64 {
    f32::from(p) as f64
}

/// A panel's slot less its edge: the page sits inside the panel's border on the left, right and bottom (its bar is
/// above it), since the web view covers whatever GPUI draws where it is.
pub fn inside_edge(slot: Bounds<Pixels>, edge: f32) -> Bounds<Pixels> {
    let e = px(edge);
    Bounds::new(
        gpui::point(slot.origin.x + e, slot.origin.y),
        gpui::size((slot.size.width - e - e).max(px(0.)), (slot.size.height - e).max(px(0.))),
    )
}

impl Placed {
    /// the radius its clip rounds its corners with: none unless its bottom and both sides show, its top too when that's
    /// rounded (cut off there, a corner would round somewhere inside the page), and never more than half what shows
    pub fn corner(&self) -> f64 {
        let (v, b) = (self.visible(), self.bounds);
        let near = |a: Pixels, b: Pixels| (f(a) - f(b)).abs() < 0.01;
        let cut = !near(v.bottom(), b.bottom()) || !near(v.left(), b.left()) || !near(v.right(), b.right());
        if !self.shows() || cut || (self.top && !near(v.top(), b.top())) {
            return 0.;
        }
        (self.radius as f64).min(f(v.size.width) / 2.).min(f(v.size.height) / 2.).max(0.)
    }

    /// the part of it that shows
    pub fn visible(&self) -> Bounds<Pixels> {
        self.bounds.intersect(&self.clip)
    }

    /// whether any of it shows
    pub fn shows(&self) -> bool {
        let v = self.visible();
        v.size.width > px(0.) && v.size.height > px(0.)
    }

    /// the clipping view's frame in GPUI's view: (x, y, width, height)
    pub fn clip_frame(&self, flipped: bool) -> (f64, f64, f64, f64) {
        let v = self.visible();
        let y = if flipped { f(v.origin.y) } else { self.parent_h - f(v.bottom()) };
        (f(v.origin.x), y, f(v.size.width), f(v.size.height))
    }

    /// the web view's frame in the clipping view: the whole page, of which the clip shows part
    pub fn page_frame(&self, flipped: bool) -> (f64, f64, f64, f64) {
        let (v, b) = (self.visible(), self.bounds);
        let y = if flipped { f(b.origin.y) - f(v.origin.y) } else { f(v.bottom()) - f(b.bottom()) };
        (f(b.origin.x) - f(v.origin.x), y, f(b.size.width), f(b.size.height))
    }
}

/// Whether something GPUI drew over the page this frame (a menu) is over the part that shows.
pub fn covered(visible: Bounds<Pixels>, covers: &[Bounds<Pixels>]) -> bool {
    covers.iter().any(|c| {
        let i = c.intersect(&visible);
        i.size.width > px(0.) && i.size.height > px(0.)
    })
}

/// Where a link in a page goes, decided before WebKit's own new-window path (Swift's PageLinks): that path runs the
/// single sign-on check the page's view turns off, and stopped the Mac app when it found it off (a `target=_blank`
/// link in a page panel).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkGoes {
    /// a link for an app (pointman://, mailto:), tapped: to that app
    App,
    /// one for an app the page asked for by itself: nowhere
    Nowhere,
    /// one meant for a new tab or window: this view loads it
    Here,
    /// the rest: as WebKit goes
    Page,
}

/// `app_scheme`: WebKit doesn't load the link's scheme; `new_window`: it names no frame; `tapped`: a click on a link.
pub fn link_goes(app_scheme: bool, new_window: bool, tapped: bool) -> LinkGoes {
    match (app_scheme, new_window) {
        (true, _) if tapped => LinkGoes::App,
        (true, _) => LinkGoes::Nowhere,
        (false, true) => LinkGoes::Here,
        (false, false) => LinkGoes::Page,
    }
}

/// An element picked on a page with a right-click (Swift's PagePick): a selector that finds it alone, and what it says
/// (or the words selected in it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub selector: String,
    pub text: String,
}

impl Pick {
    /// What the picker script sends: `{"selector": …, "text": …}`, as JSON text.
    pub fn of(json: &str) -> Option<Pick> {
        let v: serde_json::Value = serde_json::from_str(json).ok()?;
        let selector = v.get("selector")?.as_str()?.to_string();
        if selector.is_empty() {
            return None;
        }
        let text = v.get("text").and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
        Some(Pick { selector, text })
    }

    /// Its line in a reply: the selector, and its words in quotes when it has any (Swift's PageRefs.line).
    pub fn line(&self) -> String {
        if self.text.is_empty() { format!("`{}`", self.selector) } else { format!("`{}` “{}”", self.selector, self.text) }
    }
}

/// A picked element added to a reply, as Swift's PageRefs.adding: the page once (without its #fragment), then a line
/// per element, each by its selector (an agent finds it with document.querySelector) and its words, then yours.
pub fn adding(pick: &Pick, page: &str, draft: &str) -> String {
    let address = page.split('#').next().unwrap_or(page);
    let mut out = draft.trim_end_matches(' ').to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !draft.contains(address) {
        out.push_str(&format!("On {address}:\n"));
    }
    out + "- " + &pick.line() + " "
}

/// Copy Element Reference's text: the page and the element's line, as Add to Chat would put them in an empty reply.
pub fn reference(pick: &Pick, page: &str) -> String {
    adding(pick, page, "").trim_matches([' ', '\t']).to_string()
}

/// The picker script (page_pick.js, Swift's PagePicker.script), its world and the name it sends picks to.
pub const PICK_SCRIPT: &str = include_str!("page_pick.js");
pub const PICK_WORLD: &str = "messageboard";
pub const PICK_HANDLER: &str = "mbPick";

/// Pages wait to be asked for after a launch that stopped responding while its pages loaded (Swift's PageLoads: on
/// 9 Oct the Mac app froze at launch, launch after launch, inside macOS's own code as its page panels loaded). A file
/// marks pages loading; it goes once a page has loaded, or once the app has gone on answering for 15 s. A launch that
/// finds it there didn't get that far: its pages wait for Load, and one that loads clears it. On AppKit's main thread
/// only, as the pages are.
pub mod loads {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    /// how long the app goes on answering before the mark goes
    pub const ANSWERING: Duration = Duration::from_secs(15);

    #[derive(Default)]
    struct State {
        /// where the mark is, once read (`use_path`)
        path: Option<Option<PathBuf>>,
        /// whether pages load by themselves, once read
        automatic: Option<bool>,
        /// this launch has marked pages loading (once a launch, as Swift's)
        marked: bool,
        /// when the mark was made, while it's there
        since: Option<Instant>,
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State::default());
    }

    /// `pages-loading` in the app's caches (`~/Library/Caches/Pointman Next` once the launch names it, next-theme's
    /// `settings::caches()`), beside its other caches (next-live's copies.rs)
    fn default_path() -> Option<PathBuf> {
        Some(next_theme::settings::caches().join("pages-loading"))
    }

    fn path(s: &mut State) -> Option<PathBuf> {
        s.path.get_or_insert_with(default_path).clone()
    }

    /// Where the mark is kept (None: nowhere), and the launch's reading of it afresh: a test's own folder.
    pub fn use_path(p: Option<PathBuf>) {
        STATE.with(|s| *s.borrow_mut() = State { path: Some(p), ..State::default() });
    }

    /// Pages load by themselves: the last launch left no mark, or this one has since got through a page.
    pub fn automatic() -> bool {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if let Some(a) = s.automatic {
                return a;
            }
            let a = path(&mut s).is_none_or(|p| !p.exists());
            s.automatic = Some(a);
            a
        })
    }

    /// A page is about to load: marked until the app shows it got through.
    pub fn starting(now: Instant) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if s.marked {
                return;
            }
            s.marked = true;
            s.since = Some(now);
            if let Some(p) = path(&mut s) {
                if let Some(d) = p.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(&p, b"");
            }
        });
    }

    /// The app got through its pages: from now on, and next launch, they load by themselves (pages already held wait
    /// for their Load).
    pub fn clear() {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.automatic = Some(true);
            s.since = None;
            if let Some(p) = path(&mut s) {
                let _ = std::fs::remove_file(p);
            }
        });
    }

    /// The app is answering (a page panel's poll, the window's frame): once it has for 15 s since the mark, the mark goes.
    pub fn tick(now: Instant) {
        let due = STATE.with(|s| s.borrow().since.is_some_and(|t| now.duration_since(t) >= ANSWERING));
        if due {
            clear();
        }
    }

    /// The app is quitting cleanly (⌘Q, Quit in the Dock): it was answering, so the mark this launch made goes, and the
    /// next launch doesn't say it stopped responding. One a frozen launch left stays: this launch made none.
    pub fn quitting() {
        if STATE.with(|s| s.borrow().since.is_some()) {
            clear();
        }
    }
}

/// Why a page's first load failed, in plain words, from WebKit's error: its domain and code. None when it isn't a failure
/// to show (it was stopped for another load, or a link went to another app); "" when WebKit's reason isn't worth
/// showing (the panel says only that it couldn't open). Swift shows WebKit's blank page either way.
pub fn failed_why(domain: &str, code: isize) -> Option<&'static str> {
    match (domain, code) {
        // NSURLErrorCancelled: stopped for the next load; WebKitErrorFrameLoadInterruptedByPolicyChange: sent elsewhere
        ("NSURLErrorDomain", -999) | ("WebKitErrorDomain", 102) => None,
        // NSURLErrorNotConnectedToInternet, NSURLErrorDataNotAllowed
        ("NSURLErrorDomain", -1009 | -1020) => Some(NO_CONNECTION),
        // NSURLErrorCannotFindHost, NSURLErrorDNSLookupFailed
        ("NSURLErrorDomain", -1003 | -1006) => Some(NOT_FOUND),
        // NSURLErrorTimedOut
        ("NSURLErrorDomain", -1001) => Some(TOO_LONG),
        _ => Some(""),
    }
}

/// The reasons a page couldn't open that are worth saying (`failed_why`).
pub const NO_CONNECTION: &str = "This Mac isn't connected to the internet.";
pub const NOT_FOUND: &str = "The address wasn't found.";
pub const TOO_LONG: &str = "It took too long to answer.";

/// What the page says of itself now: the bar shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub title: String,
    /// where it is now (after links followed); empty before it's made
    pub url: String,
    pub loading: bool,
    pub back: bool,
    pub forward: bool,
    /// a page of it has come (its first load committed): until then its view stays hidden, so the panel shows its own
    /// background and what's loading, not WebKit's white before anything paints
    pub painted: bool,
    /// its first load failed before anything came (`failed_why`): the panel says it couldn't open, and why
    pub failed: Option<&'static str>,
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::{Cell, RefCell};
    use std::ptr::NonNull;
    use std::rc::{Rc, Weak};

    use gpui::{Bounds, IntoElement, Pixels, Window, canvas, deferred, prelude::*};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Method, NSObject, NSObjectProtocol, ProtocolObject, Sel};
    use objc2::{ClassType, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{
        NSAccessibilityUnignoredChildren, NSColor, NSColorSpace, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSMenu, NSMenuItem,
        NSPasteboard, NSPasteboardTypeString, NSResponder, NSView, NSWindow, NSWorkspace,
    };
    use objc2_foundation::{
        NSArray, NSData, NSDictionary, NSError, NSHTTPURLResponse, NSMutableArray, NSNumber, NSPoint, NSRect, NSSize, NSString, NSURL, NSURLErrorDomain,
        NSURLRequest,
    };
    use objc2_web_kit::{
        WKContentWorld, WKFrameInfo, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationType,
        WKScriptMessage, WKScriptMessageHandler, WKUIDelegate, WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController, WKUserScript,
        WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore, WKWindowFeatures,
    };
    use objc2::{AnyThread, Message};
    use next_board::PageFile;
    use next_board::page_pane::Messages;
    use serde_json::Value;

    use crate::page_pane;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::{KeyGoes, LinkGoes, PICK_HANDLER, PICK_SCRIPT, PICK_WORLD, Pick, Placed, Shown, failed_why, key_goes, link_goes, loads, reference};

    thread_local! {
        /// every page made, for the frame's sweep and the key monitor
        static PAGES: RefCell<Vec<Weak<Page>>> = const { RefCell::new(vec![]) };
        /// the frame being drawn (`sweep` ends one)
        static FRAME: Cell<u64> = const { Cell::new(0) };
        /// the key and click monitor, made with the first page (kept for good)
        static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    }

    /// GPUI's own NSView in `window`. None off AppKit's main thread: GPUI's tests run elsewhere, and their windows have
    /// no platform window behind them (asking one panics), as next-terminal's `native` says.
    pub fn gpui_view(window: &Window) -> Option<&'static NSView> {
        MainThreadMarker::new()?;
        let h = HasWindowHandle::window_handle(window).ok()?;
        match h.as_raw() {
            RawWindowHandle::AppKit(a) => Some(unsafe { &*(a.ns_view.as_ptr() as *const NSView) }),
            _ => None,
        }
    }

    fn rect((x, y, w, h): (f64, f64, f64, f64)) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    /// The page's clip rounds its two bottom corners by `radius` (0: square), all four with `top`, through its layer,
    /// which clips the web view WebKit draws in its own process (Swift's PageHost.round). An unflipped view's layer
    /// counts y up, so the bottom two are the MinY ones. Left alone when it's already so.
    fn round(clip: &NSView, radius: f64, top: bool) {
        // SAFETY: an NSView's `layer` and CALayer's corner setters, on the main thread (as every frame's place is)
        unsafe {
            let layer: Option<Retained<AnyObject>> = msg_send![clip, layer];
            let Some(layer) = layer else { return };
            // kCALayerMinXMinYCorner | kCALayerMaxXMinYCorner, and the MaxY two with `top`
            let corners: usize = if top { 15 } else { 3 };
            let (now, had): (f64, usize) = (msg_send![&*layer, cornerRadius], msg_send![&*layer, maskedCorners]);
            if now == radius && had == corners {
                return;
            }
            let _: () = msg_send![&*layer, setMaskedCorners: corners];
            let _: () = msg_send![&*layer, setCornerRadius: radius];
            let _: () = msg_send![&*layer, setMasksToBounds: radius > 0.];
        }
    }

    /// whether the window's first responder is `v` or a view inside it
    fn is_responder(w: &NSWindow, v: &NSView) -> bool {
        w.firstResponder().is_some_and(|r: Retained<NSResponder>| {
            let any: &AnyObject = &r;
            any.downcast_ref::<NSView>().is_some_and(|view| std::ptr::eq(view, v) || view.isDescendantOf(v))
        })
    }

    struct Views {
        clip: Retained<NSView>,
        web: Retained<WKWebView>,
        gpui: Retained<NSView>,
        /// where its links go and when a page has loaded (the web view keeps it weakly)
        _delegate: Retained<PageDelegate>,
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this has no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "PointmanNextPageDelegate"]
        struct PageDelegate;

        unsafe impl NSObjectProtocol for PageDelegate {}

        unsafe impl WKNavigationDelegate for PageDelegate {
            /// Swift's PageLinks: a link for an app goes to it, one for a new tab or window loads here.
            #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
            fn decide(&self, web: &WKWebView, action: &WKNavigationAction, handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
                let request = unsafe { action.request() };
                let url = request.URL();
                let new_window = unsafe { action.targetFrame() }.is_none();
                let tapped = unsafe { action.navigationType() } == WKNavigationType::LinkActivated;
                let goes = match page_of(web).and_then(|p| p.sandbox.as_ref().map(|b| b.pane.clone())) {
                    // an extension's page: its own pane only (page_pane.rs)
                    Some(pane) => {
                        let to = url.as_ref().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
                        page_pane::link_goes(&to, &pane, new_window, tapped)
                    }
                    None => {
                        let scheme = url.as_ref().and_then(|u| u.scheme());
                        let app_scheme = scheme.as_ref().is_some_and(|s| !unsafe { WKWebView::handlesURLScheme(s, self.mtm()) });
                        link_goes(app_scheme, new_window, tapped)
                    }
                };
                note(|| format!("{goes:?} for {}", url.as_ref().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default()));
                match goes {
                    LinkGoes::App => {
                        handler.call((WKNavigationActionPolicy::Cancel,));
                        if let Some(u) = url {
                            NSWorkspace::sharedWorkspace().openURL(&u);
                        }
                    }
                    LinkGoes::Nowhere => handler.call((WKNavigationActionPolicy::Cancel,)),
                    LinkGoes::Here => {
                        handler.call((WKNavigationActionPolicy::Cancel,));
                        unsafe { web.loadRequest(&request) };
                    }
                    LinkGoes::Page => handler.call((WKNavigationActionPolicy::Allow,)),
                }
            }

            /// A load starts (Reload, a link): a failure before it is no longer what the panel says.
            #[unsafe(method(webView:didStartProvisionalNavigation:))]
            fn started(&self, web: &WKWebView, _navigation: Option<&WKNavigation>) {
                note(|| "load started".into());
                if let Some(p) = page_of(web) {
                    p.failed.set(None);
                    // a new document: its listeners aren't there yet, so messages wait for it; and no white of WebKit's
                    // own till it's loaded: its files come from its node, so it shows (at commit) well before it paints,
                    // and the white would show at its first 100×100 frame till then (EXT-221)
                    if let Some(b) = &p.sandbox {
                        b.loaded.set(false);
                        b.esc.set(false);
                        let _: () = unsafe { msg_send![web, setValue: &*NSNumber::new_bool(false), forKey: &*NSString::from_str("drawsBackground")] };
                    }
                }
            }

            /// The page's content has started to come: from now it draws the page, not a blank white view.
            #[unsafe(method(webView:didCommitNavigation:))]
            fn committed(&self, web: &WKWebView, _navigation: Option<&WKNavigation>) {
                note(|| format!("committed: it draws from now ({})", window_words(web)));
                if let Some(p) = page_of(web) {
                    p.painted.set(true);
                }
            }

            #[unsafe(method(webView:didFinishNavigation:))]
            fn finished(&self, web: &WKWebView, _navigation: Option<&WKNavigation>) {
                note(|| "finished".into());
                loaded(web, true);
                if let Some(p) = page_of(web).filter(|p| p.sandbox.is_some()) {
                    p.sandbox.as_ref().expect("sandbox").loaded.set(true);
                    // its own CSS paints first now: a page with no background of its own gets WebKit's white again
                    let _: () = unsafe { msg_send![web, setValue: &*NSNumber::new_bool(true), forKey: &*NSString::from_str("drawsBackground")] };
                    p.deliver(vec![]);
                }
            }

            #[unsafe(method(webView:didFailNavigation:withError:))]
            fn failed(&self, web: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
                note(|| format!("failed after it came: {}", error_words(error)));
                loaded(web, false);
            }

            #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
            fn failed_early(&self, web: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
                note(|| format!("failed before anything came: {}", error_words(error)));
                // before anything came: the panel would go on saying "Opening…", so it says it couldn't
                if let Some(p) = page_of(web).filter(|p| !p.painted.get())
                    && let Some(why) = failed_why(&error.domain().to_string(), error.code())
                {
                    p.failed.set(Some(why));
                }
                loaded(web, false);
            }

            /// WebKit's process for the page stopped (it crashed, or macOS ended it). Before anything came the panel
            /// would say "Opening…" for good, so it says it couldn't open, with Reload.
            #[unsafe(method(webViewWebContentProcessDidTerminate:))]
            fn process_ended(&self, web: &WKWebView) {
                note(|| "its web process stopped".into());
                if let Some(p) = page_of(web).filter(|p| !p.painted.get()) {
                    p.failed.set(Some(""));
                }
            }
        }

        unsafe impl WKUIDelegate for PageDelegate {
            /// window.open, or a new window WebKit still asks for: this view loads it, and no window is made
            #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
            fn new_window(
                &self,
                web: &WKWebView,
                _configuration: &WKWebViewConfiguration,
                action: &WKNavigationAction,
                _features: &WKWindowFeatures,
            ) -> Option<Retained<WKWebView>> {
                let request = unsafe { action.request() };
                let to = request.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
                let sandboxed = page_of(web).and_then(|p| p.sandbox.as_ref().map(|b| b.pane.clone()));
                if unsafe { action.targetFrame() }.is_none() && sandboxed.is_none_or(|pane| page_pane::allows(&to, &pane)) {
                    unsafe { web.loadRequest(&request) };
                }
                None
            }
        }
    );

    impl PageDelegate {
        fn new(mtm: MainThreadMarker) -> Retained<PageDelegate> {
            let this = PageDelegate::alloc(mtm).set_ivars(());
            unsafe { msg_send![super(this), init] }
        }
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this has no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "PointmanNextPaneScheme"]
        struct PaneScheme;

        unsafe impl NSObjectProtocol for PaneScheme {}

        // An extension's page's `pointman-pane://` loads: each waits on its page for the pane's file (`Page::answer`).
        unsafe impl WKURLSchemeHandler for PaneScheme {
            #[unsafe(method(webView:startURLSchemeTask:))]
            fn start(&self, web: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
                let url = unsafe { task.request() }.URL();
                let page = page_of(web).filter(|p| p.sandbox.is_some());
                let (Some(page), Some(url)) = (page, url) else { return fail(task) };
                let b = page.sandbox.as_ref().expect("sandbox");
                let to = url.absoluteString().map(|s| s.to_string()).unwrap_or_default();
                let Some(path) = page_pane::path_of(&to, &b.pane) else { return fail(task) };
                note(|| format!("pane file {path}"));
                let id = b.next.get() + 1;
                b.next.set(id);
                b.loads.borrow_mut().push(Load { id, task: task.retain(), url, path, req: None });
            }

            #[unsafe(method(webView:stopURLSchemeTask:))]
            fn stop(&self, web: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
                if let Some(p) = page_of(web)
                    && let Some(b) = &p.sandbox
                {
                    b.loads.borrow_mut().retain(|l| !std::ptr::eq(&*l.task, task));
                }
            }
        }
    );

    impl PaneScheme {
        fn new(mtm: MainThreadMarker) -> Retained<PaneScheme> {
            let this = PaneScheme::alloc(mtm).set_ivars(());
            unsafe { msg_send![super(this), init] }
        }
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this has no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "PointmanNextPanePoster"]
        struct PanePoster;

        unsafe impl NSObjectProtocol for PanePoster {}

        // What an extension's page posts (page_pane.rs's BRIDGE, as JSON), from its own main frame only: for its input.
        unsafe impl WKScriptMessageHandler for PanePoster {
            #[unsafe(method(userContentController:didReceiveScriptMessage:))]
            fn received(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
                let Some(web) = (unsafe { message.webView() }) else { return };
                let Some(page) = page_of(&web) else { return };
                let Some(b) = &page.sandbox else { return };
                let frame = unsafe { message.frameInfo() };
                let from = unsafe { frame.request() }.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
                if !unsafe { frame.isMainFrame() } || !page_pane::allows(&from, &b.pane) {
                    return;
                }
                let body = unsafe { message.body() };
                if let Some(v) = body.downcast_ref::<NSString>().and_then(|j| serde_json::from_str::<Value>(&j.to_string()).ok()) {
                    match page_pane::esc_of(&v) {
                        Some(on) => b.esc.set(on),
                        None => b.posted.borrow_mut().push(v),
                    }
                }
            }
        }
    );

    impl PanePoster {
        fn new(mtm: MainThreadMarker) -> Retained<PanePoster> {
            let this = PanePoster::alloc(mtm).set_ivars(());
            unsafe { msg_send![super(this), init] }
        }
    }

    /// A load that can't be answered: WebKit's "resource unavailable".
    fn fail(task: &ProtocolObject<dyn WKURLSchemeTask>) {
        unsafe { task.didFailWithError(&NSError::new(-1008, NSURLErrorDomain)) };
    }

    /// One of an extension's page's loads, waiting for its file.
    struct Load {
        id: u64,
        task: Retained<ProtocolObject<dyn WKURLSchemeTask>>,
        url: Retained<NSURL>,
        path: String,
        /// its `page_get`'s, once asked
        req: Option<u64>,
    }

    /// What makes a page an extension's (page_pane.rs): its pane, its loads, what it posted and its node's messages.
    struct Sandbox {
        pane: String,
        loads: RefCell<Vec<Load>>,
        /// the last load's id
        next: Cell<u64>,
        posted: RefCell<Vec<Value>>,
        messages: RefCell<Messages>,
        /// its document has loaded: messages go to it at once
        loaded: Cell<bool>,
        /// it asked for Esc (page_pane.rs's `esc_of`), till it says otherwise or another document loads
        esc: Cell<bool>,
    }

    /// The page whose view `web` is.
    fn page_of(web: &WKWebView) -> Option<Rc<Page>> {
        live().into_iter().find(|p| p.views.borrow().as_ref().is_some_and(|v| std::ptr::eq(&*v.web, web)))
    }

    /// A page's load ended (loaded or not): one that loaded clears the pages-loading mark.
    fn loaded(web: &WKWebView, ok: bool) {
        if ok && page_of(web).is_some() {
            loads::clear();
        }
    }

    /// For POINTMAN_NEXT_AX_TRACE: each step of a page's loading, so a page that never draws says where it stopped.
    fn note(line: impl FnOnce() -> String) {
        if tracing() {
            eprintln!("page: {}", line());
        }
    }

    /// For the trace: whether `web`'s window shows. GPUI draws no frames in a window that's covered (its display link
    /// stops), so a page that commits there stays hidden behind "Opening…" until the window shows and draws again.
    fn window_words(web: &WKWebView) -> &'static str {
        let Some(w) = web.window() else { return "no window yet" };
        // SAFETY: NSWindow's occlusionState (an NSUInteger of flags), on the main thread, as WebKit's delegate calls are
        let state: usize = unsafe { msg_send![&*w, occlusionState] };
        // NSWindowOcclusionStateVisible
        if state & (1 << 1) != 0 { "its window shows" } else { "its window is covered: nothing draws until it shows" }
    }

    fn error_words(error: &NSError) -> String {
        format!("{} {}", error.domain(), error.code())
    }

    define_class!(
        // SAFETY: WKWebView may be subclassed; this keeps nothing of its own and has no Drop, and its two overrides call
        // WKWebView's first.
        #[unsafe(super(WKWebView, NSView, NSResponder, NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "PointmanNextPageWebView"]
        struct PageWebView;

        // Swift's PageWebView: a right-click on anything in the page offers to put that element in the reply.
        impl PageWebView {
            #[unsafe(method(willOpenMenu:withEvent:))]
            fn will_open_menu(&self, menu: &NSMenu, event: &NSEvent) {
                let _: () = unsafe { msg_send![super(self), willOpenMenu: menu, withEvent: event] };
                menu_items(self, menu);
            }

            #[unsafe(method(didCloseMenu:withEvent:))]
            fn did_close_menu(&self, menu: &NSMenu, event: Option<&NSEvent>) {
                let _: () = unsafe { msg_send![super(self), didCloseMenu: menu, withEvent: event] };
                if let Some(p) = page_of(self) {
                    p.picker("unmark");
                }
            }

            #[unsafe(method(mbAddPicked:))]
            fn add_picked(&self, _sender: Option<&AnyObject>) {
                if let Some(p) = page_of(self) {
                    p.add_picked();
                }
            }

            #[unsafe(method(mbCopyPicked:))]
            fn copy_picked(&self, _sender: Option<&AnyObject>) {
                if let Some(p) = page_of(self) {
                    p.copy_picked();
                }
            }
        }
    );

    impl PageWebView {
        fn new(config: &WKWebViewConfiguration, mtm: MainThreadMarker) -> Retained<WKWebView> {
            let this = PageWebView::alloc(mtm).set_ivars(());
            let web: Retained<PageWebView> = unsafe { msg_send![super(this), initWithFrame: rect((0., 0., 100., 100.)), configuration: config] };
            Retained::into_super(web)
        }
    }

    /// Add to Chat and Copy Element Reference at the top of the page's menu, for the element this right-click picked
    /// (the picker's note from the last 2 s, not an earlier click's).
    fn menu_items(web: &PageWebView, menu: &NSMenu) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        if page_of(web).and_then(|p| p.picked_now()).is_none() {
            return;
        }
        let target: &AnyObject = web;
        let items = [("Add to Chat", sel!(mbAddPicked:)), ("Copy Element Reference", sel!(mbCopyPicked:))];
        for (i, (title, action)) in items.into_iter().enumerate() {
            let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), Some(action), &NSString::from_str("")) };
            unsafe { item.setTarget(Some(target)) };
            menu.insertItem_atIndex(&item, i as isize);
        }
        menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), items.len() as isize);
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this has no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "PointmanNextPagePicker"]
        struct PickHandler;

        unsafe impl NSObjectProtocol for PickHandler {}

        // The picker script's notes: what a right-click was on, kept on its page for the menu.
        unsafe impl WKScriptMessageHandler for PickHandler {
            #[unsafe(method(userContentController:didReceiveScriptMessage:))]
            fn received(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
                let body = unsafe { message.body() };
                let Some(json) = body.downcast_ref::<NSString>() else { return };
                let Some(pick) = Pick::of(&json.to_string()) else { return };
                let Some(web) = (unsafe { message.webView() }) else { return };
                if let Some(p) = page_of(&web) {
                    p.note_pick(pick, unsafe { message.frameInfo() });
                }
            }
        }
    );

    impl PickHandler {
        fn new(mtm: MainThreadMarker) -> Retained<PickHandler> {
            let this = PickHandler::alloc(mtm).set_ivars(());
            unsafe { msg_send![super(this), init] }
        }
    }

    /// The picker in `config`: its script in its own world, and its notes to a handler.
    fn install_picker(config: &WKWebViewConfiguration, mtm: MainThreadMarker) {
        unsafe {
            let world = WKContentWorld::worldWithName(&NSString::from_str(PICK_WORLD), mtm);
            let controller = config.userContentController();
            let handler = PickHandler::new(mtm);
            controller.addScriptMessageHandler_contentWorld_name(ProtocolObject::from_ref(&*handler), &world, &NSString::from_str(PICK_HANDLER));
            let source = NSString::from_str(&PICK_SCRIPT.replace("ACCENT", &accent()));
            let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                WKUserScript::alloc(mtm),
                &source,
                WKUserScriptInjectionTime::AtDocumentEnd,
                false,
                &world,
            );
            controller.addUserScript(&script);
        }
    }

    /// The system's accent colour, as the page's CSS takes it (the picked element's outline).
    fn accent() -> String {
        let Some(c) = NSColor::controlAccentColor().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) else { return "#0a84ff".into() };
        let byte = |v: f64| (v.clamp(0., 1.) * 255.).round() as u8;
        format!("#{:02x}{:02x}{:02x}", byte(c.redComponent()), byte(c.greenComponent()), byte(c.blueComponent()))
    }

    /// The web view's settings with WebKit's single sign-on check off, as Swift's `WKWebViewConfiguration.board()`:
    /// WebKit asks the system's SSO about each page, on the main thread, and on 9 Oct that ask never came back and the
    /// Mac app froze at launch as its page panels loaded. A private setting, skipped where it isn't there.
    fn sso_off(config: &WKWebViewConfiguration) {
        let prefs = unsafe { config.preferences() };
        if prefs.respondsToSelector(sel!(_setExtensibleSSOEnabled:)) {
            let _: () = unsafe { msg_send![&*prefs, _setExtensibleSSOEnabled: false] };
        }
    }

    /// `url` in `web`: marked as loading first (`loads`).
    fn load(web: &WKWebView, url: &str) {
        let Some(u) = NSURL::URLWithString(&NSString::from_str(url)) else { return };
        loads::starting(std::time::Instant::now());
        unsafe { web.loadRequest(&NSURLRequest::requestWithURL(&u)) };
    }

    /// One page's web view: made the first time it's placed, loading `url`; gone with the last handle.
    pub struct Page {
        /// where it opened, or the page a link sent it to since (`navigate`)
        url: RefCell<String>,
        views: RefCell<Option<Views>>,
        drawn: Cell<u64>,
        /// where this frame put it
        placed: Cell<Option<Placed>>,
        /// where its views were last set
        set: Cell<Option<Placed>>,
        hidden: Cell<bool>,
        covered: Cell<bool>,
        clicked: Cell<bool>,
        /// waiting for Load (`loads`): its view isn't made until it's asked for
        held: Cell<bool>,
        /// what the latest right-click was on (the picker's note), when, and the frame it's in
        picked: RefCell<Option<(Pick, std::time::Instant, Retained<WKFrameInfo>)>>,
        /// Add to Chat's picks the panel hasn't taken yet, each with the page it was on
        added: RefCell<Vec<(Pick, String)>>,
        /// for POINTMAN_NEXT_AX_TRACE: what hid it last, and how often it's been set showing and been hidden
        hid_by: Cell<&'static str>,
        shown_n: Cell<u32>,
        hidden_n: Cell<u32>,
        /// its first page has committed (`Shown::painted`): it shows only from then
        painted: Cell<bool>,
        /// its first load failed before anything came (`Shown::failed`)
        failed: Cell<Option<&'static str>>,
        /// an extension's page (EXT-220): sandboxed to its pane
        sandbox: Option<Sandbox>,
    }

    impl Page {
        /// `held`: it waits for Load (`load_now`), after a launch that stopped responding while pages loaded.
        pub fn new(url: &str, held: bool) -> Rc<Page> {
            Page::made(url, held, None)
        }

        /// An extension's page pane's page, starting at its file `path` (page_pane.rs).
        pub fn pane(pane: &str, path: &str) -> Rc<Page> {
            let sandbox = Sandbox {
                pane: pane.to_string(),
                loads: RefCell::new(vec![]),
                next: Cell::new(0),
                posted: RefCell::new(vec![]),
                messages: RefCell::new(Messages::default()),
                loaded: Cell::new(false),
                esc: Cell::new(false),
            };
            Page::made(&page_pane::start_url(pane, path), false, Some(sandbox))
        }

        fn made(url: &str, held: bool, sandbox: Option<Sandbox>) -> Rc<Page> {
            let p = Rc::new(Page {
                url: RefCell::new(url.to_string()),
                views: RefCell::new(None),
                drawn: Cell::new(u64::MAX),
                placed: Cell::new(None),
                set: Cell::new(None),
                hidden: Cell::new(true),
                covered: Cell::new(false),
                clicked: Cell::new(false),
                held: Cell::new(held),
                picked: RefCell::new(None),
                added: RefCell::new(vec![]),
                hid_by: Cell::new("never shown"),
                shown_n: Cell::new(0),
                hidden_n: Cell::new(0),
                painted: Cell::new(false),
                failed: Cell::new(None),
                sandbox,
            });
            PAGES.with(|ps| {
                let mut ps = ps.borrow_mut();
                ps.retain(|w| w.strong_count() > 0);
                ps.push(Rc::downgrade(&p));
            });
            p
        }

        fn make(&self, gpui: &NSView) -> Option<Views> {
            let mtm = MainThreadMarker::new()?;
            monitor(mtm);
            unsafe {
                let config = WKWebViewConfiguration::new(mtm);
                sso_off(&config);
                if self.sandbox.is_some() {
                    // nothing kept; its files through its pane's frames; its posts to the app
                    config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
                    let scheme = PaneScheme::new(mtm);
                    config.setURLSchemeHandler_forURLScheme(Some(ProtocolObject::from_ref(&*scheme)), &NSString::from_str(page_pane::SCHEME));
                    let controller = config.userContentController();
                    let bridge = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                        WKUserScript::alloc(mtm),
                        &NSString::from_str(page_pane::BRIDGE),
                        WKUserScriptInjectionTime::AtDocumentStart,
                        true,
                    );
                    controller.addUserScript(&bridge);
                    controller.addScriptMessageHandler_name(ProtocolObject::from_ref(&*PanePoster::new(mtm)), &NSString::from_str(page_pane::HANDLER));
                } else {
                    config.setWebsiteDataStore(&WKWebsiteDataStore::defaultDataStore(mtm));
                    install_picker(&config, mtm);
                }
                let web = PageWebView::new(&config, mtm);
                web.setAllowsBackForwardNavigationGestures(true);
                let delegate = PageDelegate::new(mtm);
                web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                web.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                if !self.held.get() {
                    let url = self.url.borrow().clone();
                    note(|| format!("made, loading {url}"));
                    load(&web, &url);
                }
                let clip = NSView::initWithFrame(NSView::alloc(mtm), rect((0., 0., 1., 1.)));
                clip.setClipsToBounds(true);
                // a layer of its own, so it can round the panel's bottom corners (`round`)
                clip.setWantsLayer(true);
                clip.setHidden(true);
                clip.addSubview(&web);
                gpui.addSubview(&clip);
                ax_install(gpui);
                Some(Views { clip, web, gpui: Retained::retain(gpui as *const NSView as *mut NSView)?, _delegate: delegate })
            }
        }

        /// At `bounds` (window points, top-left), clipped to `clip`, over `gpui`, its bottom corners rounded by `radius`
        /// (points), its top ones too with `top`: the panel's paint, each frame.
        pub fn place(&self, gpui: &NSView, bounds: Bounds<Pixels>, clip: Bounds<Pixels>, radius: f32, top: bool) {
            if self.held.get() {
                return;
            }
            if self.views.borrow().is_none() {
                let made = self.make(gpui);
                *self.views.borrow_mut() = made;
            }
            self.drawn.set(FRAME.with(|f| f.get()));
            self.placed.set(Some(Placed { bounds, clip, parent_h: gpui.bounds().size.height, radius, top }));
            self.apply();
        }

        /// Something of GPUI's is over it this frame (a menu): hidden while it's there, shown again once it's gone.
        pub fn set_covered(&self, on: bool) {
            self.covered.set(on);
            if self.drawn.get() == FRAME.with(|f| f.get()) {
                self.apply();
            }
        }

        /// Shown where it was placed, unless none of it shows or something's over it.
        fn apply(&self) {
            let Some(now) = self.placed.get() else { return };
            if !now.shows() || self.covered.get() {
                self.hid_by.set(if self.covered.get() { "covered" } else { "none of it shows" });
                self.hide();
                return;
            }
            if !self.painted.get() {
                self.hid_by.set("nothing painted yet");
                self.hide();
                return;
            }
            if self.set.get() == Some(now) && !self.hidden.get() {
                return;
            }
            let views = self.views.borrow();
            let Some(v) = views.as_ref() else {
                self.hid_by.set("not made");
                return;
            };
            let flipped = v.gpui.isFlipped();
            v.clip.setFrame(rect(now.clip_frame(flipped)));
            v.web.setFrame(rect(now.page_frame(flipped)));
            round(&v.clip, now.corner(), now.top);
            v.clip.setHidden(false);
            if self.shown_n.get() == 0 {
                note(|| "on screen".into());
            }
            self.set.set(Some(now));
            self.hidden.set(false);
            self.shown_n.set(self.shown_n.get().wrapping_add(1));
        }

        /// Off the window: it stops showing, and if it had the keys, GPUI's view has them again.
        pub fn hide(&self) {
            if self.hidden.get() {
                return;
            }
            self.give_back();
            if let Some(v) = self.views.borrow().as_ref() {
                v.clip.setHidden(true);
            }
            self.hidden.set(true);
            self.hidden_n.set(self.hidden_n.get().wrapping_add(1));
        }

        fn web(&self) -> Option<Retained<WKWebView>> {
            self.views.borrow().as_ref().map(|v| v.web.clone())
        }

        /// The page again; a held one, loaded (Swift's bar: Reload is Load while it's held).
        pub fn reload(&self) {
            if self.held.get() {
                self.load_now();
                return;
            }
            let Some(w) = self.web() else { return };
            // a first load that failed left no page to load again: it's asked for afresh
            if self.failed.take().is_some() {
                let url = self.url.borrow().clone();
                load(&w, &url);
                return;
            }
            unsafe { w.reload() };
        }

        pub fn back(&self) {
            if let Some(w) = self.web() {
                unsafe { w.goBack() };
            }
        }

        pub fn forward(&self) {
            if let Some(w) = self.web() {
                unsafe { w.goForward() };
            }
        }

        /// Another page in the same view (Swift's OpenPage.show): a link clicked while it's open. A load still going
        /// stops, as WKWebView's own loadRequest does; not made yet, it loads this page when it is.
        pub fn navigate(&self, url: &str) {
            *self.url.borrow_mut() = url.to_string();
            if self.held.get() {
                return; // the page Load loads
            }
            let Some(w) = self.web() else { return };
            note(|| format!("sent to {url}"));
            unsafe { w.stopLoading() };
            load(&w, url);
        }

        /// A held page, asked for: its view is made, loading it, when it's next placed.
        pub fn load_now(&self) {
            self.held.set(false);
        }

        /// waiting for Load
        pub fn is_held(&self) -> bool {
            self.held.get()
        }

        fn note_pick(&self, pick: Pick, frame: Retained<WKFrameInfo>) {
            *self.picked.borrow_mut() = Some((pick, std::time::Instant::now(), frame));
        }

        /// this right-click's pick: one noted in the last 2 s
        fn picked_now(&self) -> Option<(Pick, Retained<WKFrameInfo>)> {
            let picked = self.picked.borrow();
            let (pick, at, frame) = picked.as_ref()?;
            (at.elapsed() < std::time::Duration::from_secs(2)).then(|| (pick.clone(), frame.clone()))
        }

        /// The page it's on now (after links followed), else where it opened.
        fn now_url(&self) -> String {
            let now = self.shown().url;
            if now.is_empty() { self.url.borrow().clone() } else { now }
        }

        /// Add to Chat: the pick goes to the panel (`take_added`), and the element flashes.
        fn add_picked(&self) {
            let Some((pick, _)) = self.picked.borrow().as_ref().map(|(p, _, f)| (p.clone(), f.clone())) else { return };
            let url = self.now_url();
            self.added.borrow_mut().push((pick, url));
            self.picker("flash");
        }

        /// Copy Element Reference: the page and the element's line on the pasteboard, and the element flashes.
        fn copy_picked(&self) {
            let Some(pick) = self.picked.borrow().as_ref().map(|(p, _, _)| p.clone()) else { return };
            let text = reference(&pick, &self.now_url());
            let board = NSPasteboard::generalPasteboard();
            board.clearContents();
            board.setString_forType(&NSString::from_str(&text), unsafe { NSPasteboardTypeString });
            self.picker("flash");
        }

        /// The picker's outline round the picked element, in the frame it's in: `flash` or `unmark`.
        fn picker(&self, call: &str) {
            let (Some(w), Some(mtm)) = (self.web(), MainThreadMarker::new()) else { return };
            let frame = self.picked.borrow().as_ref().map(|(_, _, f)| f.clone());
            unsafe {
                let world = WKContentWorld::worldWithName(&NSString::from_str(PICK_WORLD), mtm);
                let js = NSString::from_str(&format!("window.__mbPick && __mbPick.{call}()"));
                w.evaluateJavaScript_inFrame_inContentWorld_completionHandler(&js, frame.as_deref(), &world, None);
            }
        }

        /// Add to Chat's picks since last asked, each with the page it was on (the panel's poll).
        pub fn take_added(&self) -> Vec<(Pick, String)> {
            std::mem::take(&mut *self.added.borrow_mut())
        }

        /// An extension's page's loads not yet asked of its node: each one's id and file.
        pub fn unasked(&self) -> Vec<(u64, String)> {
            let Some(b) = &self.sandbox else { return vec![] };
            b.loads.borrow().iter().filter(|l| l.req.is_none()).map(|l| (l.id, l.path.clone())).collect()
        }

        /// What came of asking for load `id`'s file: the `req` it comes back with, or why it can't (it fails).
        pub fn sent(&self, id: u64, req: Result<u64, String>) {
            let Some(b) = &self.sandbox else { return };
            let mut loads = b.loads.borrow_mut();
            let Some(i) = loads.iter().position(|l| l.id == id) else { return };
            match req {
                Ok(r) => loads[i].req = Some(r),
                Err(why) => {
                    let load = loads.remove(i);
                    drop(loads);
                    note(|| format!("pane file {} not asked: {why}", load.path));
                    fail(&load.task);
                }
            }
        }

        /// The `req`s its loads wait on.
        pub fn waiting(&self) -> Vec<u64> {
            let Some(b) = &self.sandbox else { return vec![] };
            b.loads.borrow().iter().filter_map(|l| l.req).collect()
        }

        /// The file `req` asked for, to the load that waits on it, with the pane's CSP; or the load fails.
        pub fn answer(&self, req: u64, file: Result<PageFile, String>) {
            let Some(b) = &self.sandbox else { return };
            let load = {
                let mut loads = b.loads.borrow_mut();
                let Some(i) = loads.iter().position(|l| l.req == Some(req)) else { return };
                loads.remove(i)
            };
            let Ok(file) = file else { return fail(&load.task) };
            let ns = |s: &str| NSString::from_str(s);
            let (keys, values) = (
                [ns("Content-Security-Policy"), ns("Content-Type"), ns("Content-Length")],
                [ns(page_pane::POLICY), ns(&file.content_type), ns(&file.data.len().to_string())],
            );
            let headers = NSDictionary::from_slices(&keys.each_ref().map(|k| &**k), &values.each_ref().map(|v| &**v));
            let answer = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                NSHTTPURLResponse::alloc(),
                &load.url,
                file.status as isize,
                Some(&ns("HTTP/1.1")),
                Some(&headers),
            );
            let Some(answer) = answer else { return fail(&load.task) };
            unsafe {
                load.task.didReceiveResponse(&answer);
                load.task.didReceiveData(&NSData::from_vec(file.data));
                load.task.didFinish();
            }
        }

        /// What an extension's page posted since last asked (each `{kind, block, value}` as it sent it).
        pub fn take_posted(&self) -> Vec<Value> {
            self.sandbox.as_ref().map(|b| std::mem::take(&mut *b.posted.borrow_mut())).unwrap_or_default()
        }

        /// Its node's messages, each a `pointman` event in the page, in order: at once once its document has loaded,
        /// else waiting for it (the newest 64).
        pub fn deliver(&self, data: Vec<Value>) {
            let Some(b) = &self.sandbox else { return };
            let mut waiting = b.messages.borrow_mut();
            data.into_iter().for_each(|d| waiting.push(d));
            if !b.loaded.get() || waiting.is_empty() {
                return;
            }
            let Some(w) = self.web() else { return };
            for d in waiting.take() {
                let js = NSString::from_str(&page_pane::event_script(&d));
                unsafe { w.evaluateJavaScript_completionHandler(&js, None) };
            }
        }

        /// Where it opened, or where `navigate` last sent it.
        pub fn asked(&self) -> String {
            self.url.borrow().clone()
        }

        /// The page in the browser: where it is now, else where it started.
        pub fn open_in_browser(&self) {
            let now = self.shown().url;
            let url = if now.is_empty() { self.url.borrow().clone() } else { now };
            if let Some(u) = NSURL::URLWithString(&NSString::from_str(&url)) {
                NSWorkspace::sharedWorkspace().openURL(&u);
            }
        }

        pub fn shown(&self) -> Shown {
            loads::tick(std::time::Instant::now());
            let Some(w) = self.web() else { return Shown::default() };
            unsafe {
                Shown {
                    title: w.title().map(|t| t.to_string()).unwrap_or_default(),
                    url: w.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default(),
                    loading: w.isLoading(),
                    back: w.canGoBack(),
                    forward: w.canGoForward(),
                    painted: self.painted.get(),
                    failed: self.failed.get(),
                }
            }
        }

        /// The page takes the keys: AppKit's first responder (its panel took GPUI's focus).
        pub fn take_keys(&self) {
            if self.hidden.get() {
                return;
            }
            if let Some(v) = self.views.borrow().as_ref()
                && let Some(w) = v.web.window()
                && !is_responder(&w, &v.web)
            {
                w.makeFirstResponder(Some(&v.web));
            }
        }

        /// GPUI's view takes the keys back, if the page has them.
        pub fn give_back(&self) {
            if let Some(v) = self.views.borrow().as_ref()
                && let Some(w) = v.web.window()
                && is_responder(&w, &v.web)
            {
                w.makeFirstResponder(Some(&v.gpui));
            }
        }

        pub fn has_keys(&self) -> bool {
            self.views.borrow().as_ref().is_some_and(|v| v.web.window().is_some_and(|w| is_responder(&w, &v.web)))
        }

        /// off the window now (not drawn last frame, under a menu, or not made yet)
        pub fn is_hidden(&self) -> bool {
            self.hidden.get()
        }

        /// Whether it was clicked since last asked (its panel takes the focus then).
        pub fn take_clicked(&self) -> bool {
            self.clicked.replace(false)
        }

        /// whether a click at `at` (window points, AppKit's) in `window` lands on it
        fn under(&self, window: &NSWindow, at: NSPoint) -> bool {
            let views = self.views.borrow();
            let Some(v) = views.as_ref() else { return false };
            if self.hidden.get() || v.clip.window().is_none_or(|w| !std::ptr::eq(&*w, window)) {
                return false;
            }
            let p = v.clip.convertPoint_fromView(at, None);
            let b = v.clip.bounds();
            p.x >= 0. && p.y >= 0. && p.x < b.size.width && p.y < b.size.height
        }

        fn is_on(&self, gpui: &NSView) -> bool {
            self.views.borrow().as_ref().is_some_and(|v| std::ptr::eq(&*v.gpui, gpui))
        }

        /// for the trace: whether it's on `gpui` and showing, and if not, what hid it last
        fn why(&self, gpui: &NSView) -> String {
            let made = self.views.borrow().is_some();
            let placed = match self.placed.get() {
                Some(p) => {
                    let v = p.visible();
                    // its own box and its clip as GPUI gave them: which of the two has no height
                    format!("{}x{} ({p:?})", f32::from(v.size.width), f32::from(v.size.height))
                }
                None => "never".to_string(),
            };
            format!(
                "made {made}, on {}, hidden {}, covered {}, showing {placed}, drawn {} in frame {}, hid by {}, set showing {} hidden {} times",
                self.is_on(gpui),
                self.hidden.get(),
                self.covered.get(),
                self.drawn.get(),
                FRAME.with(|f| f.get()),
                self.hid_by.get(),
                self.shown_n.get(),
                self.hidden_n.get()
            )
        }
    }

    impl Drop for Page {
        fn drop(&mut self) {
            if let Some(v) = self.views.borrow_mut().take() {
                if let Some(w) = v.web.window()
                    && is_responder(&w, &v.web)
                {
                    w.makeFirstResponder(Some(&v.gpui));
                }
                note(|| format!("gone (drawn: {})", self.painted.get()));
                unsafe { v.web.stopLoading() };
                v.clip.removeFromSuperview();
            }
        }
    }

    fn live() -> Vec<Rc<Page>> {
        PAGES.with(|ps| {
            let mut ps = ps.borrow_mut();
            ps.retain(|w| w.strong_count() > 0);
            ps.iter().filter_map(Weak::upgrade).collect()
        })
    }

    /// Ends a frame of the window GPUI's view `gpui` is in: a page there this frame didn't draw is hidden.
    pub fn sweep_view(gpui: &NSView) {
        // the app is answering: the pages-loading mark's 15 s run on, with no page panel left open too (Swift's timer)
        loads::tick(std::time::Instant::now());
        let frame = FRAME.with(|f| f.get());
        for p in live() {
            if p.is_on(gpui) && p.drawn.get() != frame {
                p.hid_by.set("not drawn this frame");
                p.hide();
            }
        }
        FRAME.with(|f| f.set(frame.wrapping_add(1)));
    }

    /// The window's last element: a page this frame didn't draw comes off it.
    pub fn sweep() -> impl IntoElement {
        deferred(
            canvas(
                |_, _, _| (),
                |_, _, window, _| {
                    if let Some(v) = gpui_view(window) {
                        sweep_view(v);
                    }
                },
            )
            .absolute()
            .size_0(),
        )
        .with_priority(usize::MAX)
    }

    // ---------------------------------------------------------------- the accessibility tree (VEL-92)
    //
    // GPUI's window answers accessibility through accesskit's subclassing adapter: a class it puts over GPUI's view
    // (`AccessKitSubclassOf…`) whose `accessibilityChildren` and `accessibilityHitTest:` give accesskit's own tree, so a
    // native view on it (a page's web view) never joins. Those two methods of that class take ours in front, once: the
    // children are accesskit's and then each page's web view showing on the view, and a hit test inside a showing page
    // is WebKit's. A page that's hidden (under a menu, off screen) is neither, so what's drawn over it keeps its own.
    //
    // The view's class stays as it is. AppKit's key-value observing subclasses it in turn (accesskit's adapter says so),
    // and a class of ours over KVO's is dropped when KVO puts its own back, or breaks KVO: the Air's first check with
    // the switch on (a class of ours on the view) found no web view in the tree.

    /// accesskit's methods as they were, by the class they're on (its address): children, then hit test.
    static AX_PATCHED: std::sync::Mutex<Vec<(usize, Imp, Imp)>> = std::sync::Mutex::new(Vec::new());

    type ChildrenFn = unsafe extern "C-unwind" fn(&NSView, Sel) -> *mut AnyObject;
    type HitFn = unsafe extern "C-unwind" fn(&NSView, Sel, NSPoint) -> *mut AnyObject;

    /// `class`'s own `sel` (not one it inherits)
    fn own_method(class: &AnyClass, sel: Sel) -> Option<&Method> {
        let m = class.instance_method(sel)?;
        let inherited = class.superclass().and_then(|s| s.instance_method(sel));
        if inherited.is_some_and(|i| std::ptr::eq(i, m)) { None } else { Some(m) }
    }

    /// accesskit's class over GPUI's view `gpui` (the view's own class, or one under KVO's over it)
    fn accesskit_class(gpui: &NSView) -> Option<&'static AnyClass> {
        let any: &AnyObject = gpui;
        let mut class: Option<&'static AnyClass> = Some(any.class());
        while let Some(c) = class {
            if c.name().to_bytes().starts_with(b"AccessKitSubclassOf") {
                return Some(c);
            }
            class = c.superclass();
        }
        None
    }

    /// accesskit's class over `gpui` takes our two methods, unless it has them already.
    fn ax_install(gpui: &NSView) {
        let Some(class) = accesskit_class(gpui) else {
            // no accesskit: AppKit's own children of a view are its subviews', the web view's among them
            eprintln!("ax: no accesskit class over {}: page panels left to AppKit", class_chain(gpui));
            return;
        };
        let key = class as *const AnyClass as usize;
        let mut patched = AX_PATCHED.lock().unwrap();
        if patched.iter().any(|(c, _, _)| *c == key) {
            return;
        }
        let (Some(children), Some(hit)) =
            (own_method(class, sel!(accessibilityChildren)), own_method(class, sel!(accessibilityHitTest:)))
        else {
            eprintln!("ax: {} has no accessibilityChildren / accessibilityHitTest: of its own: page panels not in the tree", class_chain(gpui));
            return;
        };
        let mine_children: ChildrenFn = ax_children;
        let mine_hit: HitFn = ax_hit_test;
        // SAFETY: each is the same method's signature as the one it takes the place of (accesskit's `children` and
        // `hit_test`), and ours call those through what `set_implementation` gives back.
        unsafe {
            let theirs_children = children.set_implementation(std::mem::transmute::<ChildrenFn, Imp>(mine_children));
            let theirs_hit = hit.set_implementation(std::mem::transmute::<HitFn, Imp>(mine_hit));
            patched.push((key, theirs_children, theirs_hit));
        }
        eprintln!("ax: page panels join accesskit's tree on {}", class_chain(gpui));
    }

    /// `gpui`'s classes, its own first: for the log
    fn class_chain(gpui: &NSView) -> String {
        let any: &AnyObject = gpui;
        let mut names = vec![];
        let mut class: Option<&AnyClass> = Some(any.class());
        while let Some(c) = class
            && names.len() < 4
        {
            names.push(c.name().to_string_lossy().into_owned());
            class = c.superclass();
        }
        names.join(" < ")
    }

    /// accesskit's methods for `this` (a view of a class we patched, or one over it)
    fn theirs(this: &NSView) -> Option<(Imp, Imp)> {
        let any: &AnyObject = this;
        let patched = AX_PATCHED.lock().unwrap();
        let mut class: Option<&AnyClass> = Some(any.class());
        while let Some(c) = class {
            let key = c as *const AnyClass as usize;
            if let Some(&(_, ch, hit)) = patched.iter().find(|(k, _, _)| *k == key) {
                return Some((ch, hit));
            }
            class = c.superclass();
        }
        None
    }

    /// the web views of the pages showing on `gpui`
    fn showing_on(gpui: &NSView) -> Vec<Retained<WKWebView>> {
        live().iter().filter(|p| p.is_on(gpui) && !p.hidden.get()).filter_map(|p| p.web()).collect()
    }

    thread_local! {
        /// POINTMAN_NEXT_AX_TRACE=1: a line each time what the tree is told changes (for the Air's check)
        static TRACING: bool = std::env::var_os("POINTMAN_NEXT_AX_TRACE").is_some();
        static TRACED: RefCell<String> = const { RefCell::new(String::new()) };
    }

    fn tracing() -> bool {
        TRACING.with(|on| *on)
    }

    fn trace(line: String) {
        if TRACED.with(|l| l.replace(line.clone()) != line) {
            eprintln!("ax: {line}");
        }
    }

    unsafe extern "C-unwind" fn ax_children(this: &NSView, cmd: Sel) -> *mut AnyObject {
        let theirs: *mut AnyObject = match self::theirs(this) {
            // SAFETY: accesskit's `children`, which this one took the place of
            Some((ch, _)) => unsafe { std::mem::transmute::<Imp, ChildrenFn>(ch)(this, cmd) },
            None => unsafe { msg_send![super(this, NSView::class()), accessibilityChildren] },
        };
        let webs = showing_on(this);
        if webs.is_empty() {
            if tracing() {
                let pages = live();
                let each: Vec<String> = pages.iter().map(|p| p.why(this)).collect();
                trace(format!("children: accesskit's only ({} pages made: {})", pages.len(), each.join("; ")));
            }
            return theirs;
        }
        let all: Retained<NSMutableArray<AnyObject>> = NSMutableArray::new();
        let theirs: *mut NSArray<AnyObject> = theirs.cast();
        let n_theirs = match unsafe { theirs.as_ref() } {
            Some(t) => {
                all.addObjectsFromArray(t);
                t.count()
            }
            None => 0,
        };
        let raw: Retained<NSMutableArray<AnyObject>> = NSMutableArray::new();
        for w in &webs {
            let any: &AnyObject = w;
            raw.addObject(any);
        }
        // a web view that says it's ignored is its children here, as AppKit's own lists are
        let webs_in = unsafe { NSAccessibilityUnignoredChildren(&raw) };
        let n_webs = webs_in.count();
        for i in 0..n_webs {
            all.addObject(&webs_in.objectAtIndex(i));
        }
        if tracing() {
            let each: Vec<String> = webs.iter().map(|w| web_line(w)).collect();
            trace(format!("children: accesskit's {n_theirs}, pages {} showing -> {n_webs} ({})", webs.len(), each.join("; ")));
        }
        Retained::autorelease_return(all).cast()
    }

    /// what a web view says of itself to accessibility: for the trace
    fn web_line(w: &WKWebView) -> String {
        unsafe {
            let ignored: bool = msg_send![w, accessibilityIsIgnored];
            let role: Option<Retained<NSString>> = msg_send![w, accessibilityRole];
            let kids: Option<Retained<NSArray<AnyObject>>> = msg_send![w, accessibilityChildren];
            format!(
                "ignored {ignored}, role {}, children {}",
                role.map(|r| r.to_string()).unwrap_or_else(|| "none".into()),
                kids.map(|k| k.count()).unwrap_or(0)
            )
        }
    }

    unsafe extern "C-unwind" fn ax_hit_test(this: &NSView, cmd: Sel, point: NSPoint) -> *mut AnyObject {
        // the part of a page that shows, as a click's (`under`): not a part its clip hides, nor a page under a menu
        if let Some(window) = this.window() {
            let at = window.convertPointFromScreen(point);
            let page = live().into_iter().find(|p| p.is_on(this) && p.under(&window, at));
            if let Some(web) = page.and_then(|p| p.web()) {
                return unsafe { msg_send![&*web, accessibilityHitTest: point] };
            }
        }
        match self::theirs(this) {
            // SAFETY: accesskit's `hit_test`, which this one took the place of
            Some((_, hit)) => unsafe { std::mem::transmute::<Imp, HitFn>(hit)(this, cmd, point) },
            None => unsafe { msg_send![super(this, NSView::class()), accessibilityHitTest: point] },
        }
    }

    /// Keys and clicks, before AppKit sends them on: see the module's words.
    fn monitor(mtm: MainThreadMarker) {
        if MONITOR.with(|m| m.borrow().is_some()) {
            return;
        }
        let block = block2::RcBlock::new(move |ev: NonNull<NSEvent>| -> *mut NSEvent {
            let e = unsafe { ev.as_ref() };
            let Some(window) = e.window(mtm) else { return ev.as_ptr() };
            let pages = live();
            match e.r#type() {
                NSEventType::KeyDown => {
                    let Some(p) = pages.iter().find(|p| p.has_keys()) else { return ev.as_ptr() };
                    let m = e.modifierFlags();
                    let chars = e.charactersIgnoringModifiers().map(|s| s.to_string()).unwrap_or_default();
                    let goes = key_goes(
                        &chars,
                        e.keyCode(),
                        m.contains(NSEventModifierFlags::Command),
                        m.contains(NSEventModifierFlags::Control),
                        m.contains(NSEventModifierFlags::Option),
                        p.sandbox.as_ref().is_some_and(|b| b.esc.get()),
                    );
                    match goes {
                        KeyGoes::Reload => p.reload(),
                        // back and forward only, nothing when there's no page that way: one key, one meaning (loupe);
                        // the panels' other keys still move between panels
                        KeyGoes::Back => p.back(),
                        KeyGoes::Forward => p.forward(),
                        KeyGoes::Page => return ev.as_ptr(),
                        KeyGoes::App => {
                            p.give_back();
                            return ev.as_ptr();
                        }
                    }
                    std::ptr::null_mut()
                }
                NSEventType::LeftMouseDown | NSEventType::RightMouseDown => {
                    let at = e.locationInWindow();
                    match pages.iter().find(|p| p.under(&window, at)) {
                        Some(p) => p.clicked.set(true),
                        None => {
                            for p in pages.iter().filter(|p| p.has_keys()) {
                                p.give_back();
                            }
                        }
                    }
                    ev.as_ptr()
                }
                _ => ev.as_ptr(),
            }
        });
        let mask = NSEventMask::KeyDown | NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown;
        let m = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) };
        MONITOR.with(|slot| *slot.borrow_mut() = m);
    }
}

#[cfg(target_os = "macos")]
pub use mac::{Page, gpui_view, sweep, sweep_view};

/// Off the Mac: a page with no view.
#[cfg(not(target_os = "macos"))]
mod other {
    use std::rc::Rc;

    use super::Shown;

    pub struct Page(std::cell::RefCell<String>, std::cell::Cell<bool>);

    impl Page {
        pub fn new(url: &str, held: bool) -> Rc<Page> {
            Rc::new(Page(std::cell::RefCell::new(url.to_string()), std::cell::Cell::new(held)))
        }
        pub fn load_now(&self) {
            self.1.set(false);
        }
        pub fn is_held(&self) -> bool {
            self.1.get()
        }
        pub fn navigate(&self, url: &str) {
            *self.0.borrow_mut() = url.to_string();
        }
        pub fn asked(&self) -> String {
            self.0.borrow().clone()
        }
        pub fn set_covered(&self, _: bool) {}
        pub fn hide(&self) {}
        pub fn reload(&self) {
            self.1.set(false);
        }
        pub fn back(&self) {}
        pub fn forward(&self) {}
        pub fn open_in_browser(&self) {}
        pub fn shown(&self) -> Shown {
            Shown::default()
        }
        pub fn take_keys(&self) {}
        pub fn give_back(&self) {}
        pub fn has_keys(&self) -> bool {
            false
        }
        pub fn is_hidden(&self) -> bool {
            true
        }
        pub fn take_clicked(&self) -> bool {
            false
        }
        pub fn take_added(&self) -> Vec<(super::Pick, String)> {
            vec![]
        }
    }

    pub fn sweep() -> impl gpui::IntoElement {
        gpui::div()
    }
}

#[cfg(not(target_os = "macos"))]
pub use other::{Page, sweep};

#[cfg(test)]
mod tests {
    use gpui::{Bounds, point, px, size};

    use super::*;

    fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn the_browsers_keys_go_to_the_page_the_apps_to_the_app() {
        assert_eq!(key_goes("r", 15, true, false, false, false), KeyGoes::Reload);
        assert_eq!(key_goes("[", 33, true, false, false, false), KeyGoes::Back);
        assert_eq!(key_goes("]", 30, true, false, false, false), KeyGoes::Forward);
        assert_eq!(key_goes("R", 15, true, false, false, false), KeyGoes::Reload, "⇧⌘R too");
        for k in ["c", "v", "x", "a", "z", "Z"] {
            assert_eq!(key_goes(k, 0, true, false, false, false), KeyGoes::Page, "⌘{k}: the page's field");
        }
        assert_eq!(key_goes("\u{F702}", 123, true, false, false, false), KeyGoes::Page, "⌘←: a field's line start");
        for k in ["w", "k", "1", "t", "f", "=", "-", "0", "o"] {
            assert_eq!(key_goes(k, 0, true, false, false, false), KeyGoes::App, "⌘{k}: the app's");
        }
        assert_eq!(key_goes("r", 15, true, true, false, false), KeyGoes::App, "⌃⌘R isn't reload");
        assert_eq!(key_goes("[", 33, true, false, true, false), KeyGoes::App, "⌥⌘[ isn't back");
        assert_eq!(key_goes("\u{1b}", ESC, false, false, false, false), KeyGoes::App, "Esc leaves the page");
        assert_eq!(key_goes("\u{1b}", ESC, false, false, false, true), KeyGoes::Page, "unless the page asked for it");
        for (cmd, ctrl, opt) in [(true, false, false), (false, true, false), (false, false, true)] {
            assert_eq!(key_goes("\u{1b}", ESC, cmd, ctrl, opt, true), KeyGoes::App, "Esc alone: a key always leaves");
        }
        assert_eq!(key_goes("w", 13, true, false, false, true), KeyGoes::App, "the app's keys stay its own");
        assert_eq!(key_goes("j", 38, false, false, false, false), KeyGoes::Page, "typing");
        assert_eq!(key_goes("r", 15, false, false, false, false), KeyGoes::Page, "r alone is typing");
    }

    #[test]
    fn a_page_sits_in_its_clip_counted_from_the_bottom_unless_flipped() {
        // a 400×300 page at (100, 50), its top 20 under the panel's strip: 280 of it shows, in an 800-high window
        let p = Placed { bounds: b(100., 50., 400., 300.), clip: b(0., 70., 800., 730.), parent_h: 800., radius: 0., top: false };
        assert!(p.shows());
        assert_eq!(p.visible(), b(100., 70., 400., 280.));
        assert_eq!(p.clip_frame(false), (100., 800. - 350., 400., 280.), "AppKit counts up from the bottom");
        assert_eq!(p.page_frame(false), (0., 0., 400., 300.), "the whole page, its top past the clip's");
        assert_eq!(p.clip_frame(true), (100., 70., 400., 280.));
        assert_eq!(p.page_frame(true), (0., -20., 400., 300.));
        let gone = Placed { bounds: b(100., 50., 400., 300.), clip: b(0., 400., 800., 400.), parent_h: 800., radius: 0., top: false };
        assert!(!gone.shows(), "scrolled out of its clip");
    }

    #[test]
    fn a_page_sits_inside_its_panels_edge_with_its_bottom_corners_rounded() {
        // a 400×300 slot under the bar, a 1.5 pt edge (the keys'): in by that on the left, right and bottom, not the top
        let page = super::inside_edge(b(100., 50., 400., 300.), 1.5);
        assert_eq!(page, b(101.5, 50., 397., 298.5));
        // all of it shows: its bottom corners take the panel's inner radius
        let whole = Placed { bounds: page, clip: b(0., 0., 800., 800.), parent_h: 800., radius: 10.5, top: false };
        assert_eq!(whole.corner(), 10.5);
        // its top under something: still its own bottom, so still rounded
        let top_cut = Placed { clip: b(0., 70., 800., 730.), ..whole };
        assert_eq!(top_cut.corner(), 10.5);
        // its bottom or a side cut off: square, or the corner would round inside the page
        assert_eq!(Placed { clip: b(0., 0., 800., 200.), ..whole }.corner(), 0., "bottom cut");
        assert_eq!(Placed { clip: b(200., 0., 600., 800.), ..whole }.corner(), 0., "left cut");
        assert_eq!(Placed { clip: b(0., 0., 300., 800.), ..whole }.corner(), 0., "right cut");
        // a sliver: never more than half of it
        let thin = Placed { bounds: super::inside_edge(b(0., 0., 12., 300.), 1.), clip: b(0., 0., 800., 800.), parent_h: 800., radius: 11., top: false };
        assert_eq!(thin.corner(), 5.);
        // nothing left inside the edge: no size below zero, nothing shows, no corner
        let none = super::inside_edge(b(0., 0., 2., 1.), 1.5);
        assert_eq!((f32::from(none.size.width), f32::from(none.size.height)), (0., 0.));
        assert_eq!(Placed { bounds: none, clip: b(0., 0., 800., 800.), parent_h: 800., radius: 10.5, top: false }.corner(), 0.);
    }

    #[test]
    fn a_page_with_no_bar_over_it_rounds_its_top_corners_too() {
        // a panel of its own with no bar: its page's top is the panel's, so all four corners round while it all shows
        let whole = Placed { bounds: b(1., 1., 398., 298.), clip: b(0., 0., 800., 800.), parent_h: 800., radius: 11., top: true };
        assert_eq!(whole.corner(), 11.);
        // its top cut off: square, or its top corners would round inside the page; under a bar, only its bottom rounds
        assert_eq!(Placed { clip: b(0., 70., 800., 730.), ..whole }.corner(), 0., "top cut");
        assert_eq!(Placed { clip: b(0., 70., 800., 730.), top: false, ..whole }.corner(), 11., "a bar over it");
    }

    #[test]
    fn a_picked_element_reads_in_a_reply_as_swifts_page_refs() {
        let pick = Pick::of(r##"{"selector": "#pricing > p:nth-of-type(2)", "text": "Plans from $9"}"##).expect("the picker's note");
        assert_eq!(pick.line(), "`#pricing > p:nth-of-type(2)` “Plans from $9”");
        assert_eq!(Pick::of(r#"{"selector": "img", "text": ""}"#).map(|p| p.line()).as_deref(), Some("`img`"), "no words: the selector alone");
        assert_eq!(Pick::of(r#"{"selector": ""}"#), None);
        assert_eq!(Pick::of("not json"), None);
        let page = "https://example.com/pricing#top";
        let one = adding(&pick, page, "");
        assert_eq!(one, "On https://example.com/pricing:\n- `#pricing > p:nth-of-type(2)` “Plans from $9” ", "the page once, without its #fragment");
        let h1 = Pick { selector: "h1".into(), text: "Pricing".into() };
        assert_eq!(adding(&h1, page, &one), format!("{}\n- `h1` “Pricing” ", one.trim_end()), "a second element: its line, the page not again");
        assert_eq!(adding(&h1, page, "Can you check  "), "Can you check\nOn https://example.com/pricing:\n- `h1` “Pricing” ", "after your words");
        assert_eq!(reference(&h1, page), "On https://example.com/pricing:\n- `h1` “Pricing”");
        assert!(PICK_SCRIPT.contains("mbPick.postMessage(JSON.stringify(") && PICK_SCRIPT.contains("ACCENT"), "the script sends JSON text, its outline coloured here");
    }

    #[test]
    fn a_pages_links_go_as_swifts_page_links_send_them() {
        assert_eq!(link_goes(true, false, true), LinkGoes::App, "pointman:// or mailto:, clicked: to its app");
        assert_eq!(link_goes(true, true, true), LinkGoes::App, "even one for a new window");
        assert_eq!(link_goes(true, false, false), LinkGoes::Nowhere, "one the page asked for by itself: nowhere");
        assert_eq!(link_goes(false, true, true), LinkGoes::Here, "target=_blank: here, not WebKit's new window");
        assert_eq!(link_goes(false, true, false), LinkGoes::Here);
        assert_eq!(link_goes(false, false, true), LinkGoes::Page);
    }

    /// A first load that failed says why in plain words when WebKit's reason is one worth saying; one stopped for another
    /// load, or sent to another app, isn't a failure at all.
    #[test]
    fn a_first_load_that_failed_says_why_in_plain_words() {
        assert_eq!(failed_why("NSURLErrorDomain", -1009), Some(NO_CONNECTION));
        assert_eq!(failed_why("NSURLErrorDomain", -1020), Some(NO_CONNECTION));
        assert_eq!(failed_why("NSURLErrorDomain", -1003), Some(NOT_FOUND));
        assert_eq!(failed_why("NSURLErrorDomain", -1006), Some(NOT_FOUND));
        assert_eq!(failed_why("NSURLErrorDomain", -1001), Some(TOO_LONG));
        assert_eq!(failed_why("NSURLErrorDomain", -999), None, "stopped for the next load (a link, navigate)");
        assert_eq!(failed_why("WebKitErrorDomain", 102), None, "a link that went to another app");
        assert_eq!(failed_why("NSURLErrorDomain", -1202), Some(""), "a bad certificate: the line alone");
        assert_eq!(failed_why("NSPOSIXErrorDomain", -1003), Some(""), "the same number in another domain isn't that reason");
    }

    #[test]
    fn pages_wait_after_a_launch_that_froze_loading_them() {
        let dir = std::env::temp_dir().join(format!("next-page-loads-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mark = dir.join("Pointman Next/pages-loading");
        loads::use_path(Some(mark.clone()));
        assert!(loads::automatic(), "no mark: pages load by themselves");
        let t = std::time::Instant::now();
        loads::starting(t);
        assert!(mark.exists(), "marked while pages load");
        loads::tick(t + loads::ANSWERING / 2);
        assert!(mark.exists(), "not yet");
        // the app froze here: the next launch finds the mark
        loads::use_path(Some(mark.clone()));
        assert!(!loads::automatic(), "a launch after a freeze: pages wait for Load");
        loads::clear();
        assert!(loads::automatic() && !mark.exists(), "a page loaded: they load by themselves again");
        // a launch that goes on answering for 15 s clears its own mark
        loads::use_path(Some(mark.clone()));
        loads::starting(t);
        loads::tick(t + loads::ANSWERING);
        assert!(!mark.exists());
        loads::starting(t + loads::ANSWERING * 2);
        assert!(!mark.exists(), "once a launch, as Swift's");
        // ⌘Q inside the 15 s: the app was answering, so the next launch loads its pages by itself
        loads::use_path(Some(mark.clone()));
        loads::starting(t);
        loads::tick(t + loads::ANSWERING / 2);
        assert!(mark.exists());
        loads::quitting();
        assert!(!mark.exists(), "a clean quit takes this launch's mark");
        loads::use_path(Some(mark.clone()));
        assert!(loads::automatic(), "the launch after a clean quit loads its pages");
        // a frozen launch's mark stays through a launch that quits without loading a page
        loads::starting(t);
        loads::use_path(Some(mark.clone()));
        assert!(!loads::automatic());
        loads::quitting();
        assert!(mark.exists(), "this launch marked nothing: the frozen one's mark stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_what_overlaps_the_page_covers_it() {
        let page = b(100., 100., 400., 300.);
        assert!(!covered(page, &[]));
        assert!(!covered(page, &[b(0., 0., 100., 100.), b(500., 100., 50., 50.)]), "beside it, touching");
        assert!(covered(page, &[b(0., 0., 100., 100.), b(450., 380., 100., 100.)]), "a menu over its corner");
    }
}
