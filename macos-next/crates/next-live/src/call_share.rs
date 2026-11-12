//! Sharing in a call from this Mac (docs/dev/call-video.md; Swift's Support/CallScreenShare.swift, Support/CallShares.swift
//! and Panes/CallCamera.swift): a display or a window through macOS's own picker (ScreenCaptureKit's), or the camera,
//! its pictures up this device's call pane (direction 6, call_feed.rs) and never through core.
//!
//! - **Screen or Window…:** SCContentSharingPicker (macOS 14), one display or one window; what's picked is shared
//!   (StartCallShare, calls.rs's `start_share`) and captured by an SCStream: a frame only when the picture changes, at
//!   most one every 200 ms, at most 1920 px on its long edge.
//! - **Camera:** this Mac's camera (AVCaptureSession at 720p where it has it), at most 5 frames a second at a steady
//!   rate (`Pace`), at most 1280 px on its long edge.
//! - **Each picture** is a JPEG that fits a share frame's 256 KiB: the best quality of a ladder that fits, then smaller
//!   (`ladder`), as Swift's CallShareJPEG and CallCameraJPEG.
//! - **It stops** when the store says the share is off (Stop Sharing, leaving, the call ending, core ending it), when its
//!   source stops (the screen recording is refused, the camera's taken by another app), and when the Mac sleeps, locks,
//!   or another person's session takes the screen: every share of yours then, as Stop Sharing does.
//!
//! Refusals say where to turn access on, in Swift's words with this app's name.

use std::collections::VecDeque;
use std::sync::Arc;

use pointman_client::Client;

use crate::Shared;
use crate::call_feed::MOST_JPEG;

/// Swift's words (CallScreen.words, CallCameraProblem), with this app's name
pub(crate) const SCREEN_REFUSED: &str =
    "Pointman Next can't record the screen: allow it in System Settings › Privacy & Security › Screen & System Audio Recording.";
pub(crate) const CAMERA_REFUSED: &str = "Camera access is off: turn it on in System Settings › Privacy & Security › Camera.";
pub(crate) const NO_CAMERA: &str = "There's no camera here.";
pub(crate) const CAMERA_CANT_START: &str = "The camera couldn't start.";
pub(crate) const CAMERA_STOPPED: &str = "The camera stopped.";
/// SCContentSharingPicker is macOS 14's
pub(crate) const NEEDS_14: &str = "Sharing a screen or a window needs macOS 14 or later.";

// ---- sizes, the JPEG ladders and the camera's pace: plain values, tested without a screen or a camera

/// A size within `most` on its long edge, its shape kept, never bigger than it was (CallShareJPEG.fit).
pub(crate) fn fit(w: u32, h: u32, most: u32) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (0, 0);
    }
    let scale = (most as f64 / w.max(h) as f64).min(1.);
    (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1))
}

/// The camera's: as `fit`, each side even and at least 2 when it's scaled (CallCameraJPEG.fit).
pub(crate) fn fit_even(w: u32, h: u32, most: u32) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (0, 0);
    }
    let scale = (most as f64 / w.max(h) as f64).min(1.);
    if scale >= 1. {
        return (w, h);
    }
    let even = |v: f64| (((v / 2.).floor() as u32) * 2).max(2);
    (even(w as f64 * scale), even(h as f64 * scale))
}

/// How a kind of share's pictures are made to fit a share frame: its long edge at most, whether its sides are even,
/// and the tries in turn, each a share of the fitted size and the qualities tried at it.
pub(crate) struct Ladder {
    pub most: u32,
    pub even: bool,
    pub steps: &'static [(f64, &'static [f64])],
}

const SCREEN_QUALITIES: &[f64] = &[0.8, 0.65, 0.5, 0.35, 0.2];
const HALF: &[f64] = &[0.5];
const CAMERA_QUALITIES: &[f64] = &[0.7, 0.5, 0.35, 0.2];

/// A screen: 1920 px, at 0.8 down to 0.2, then smaller (¾, ½, ⅓-ish) at 0.5 (CallShareJPEG).
pub(crate) const SCREEN: Ladder = Ladder { most: 1920, even: false, steps: &[(1., SCREEN_QUALITIES), (0.75, HALF), (0.5, HALF), (0.35, HALF)] };
/// A camera: 1280 px, at 0.7 down to 0.2, then ¾ and ½ of it the same way (CallCameraJPEG).
pub(crate) const CAMERA: Ladder = Ladder { most: 1280, even: true, steps: &[(1., CAMERA_QUALITIES), (0.75, CAMERA_QUALITIES), (0.5, CAMERA_QUALITIES)] };

/// A picture of `w` × `h` as the first JPEG of the ladder that fits a share frame (at most `MOST_JPEG` bytes), and its
/// size. `jpeg` makes one at a size and quality. None when nothing fits.
pub(crate) fn ladder(l: &Ladder, w: u32, h: u32, mut jpeg: impl FnMut(u32, u32, f64) -> Option<Vec<u8>>) -> Option<(Vec<u8>, u32, u32)> {
    let size = |most: u32| if l.even { fit_even(w, h, most) } else { fit(w, h, most) };
    let full = size(l.most);
    if full.0 == 0 {
        return None;
    }
    for &(share, qualities) in l.steps {
        let (sw, sh) = if share >= 1. { full } else { size((full.0.max(full.1) as f64 * share) as u32) };
        for &q in qualities {
            if let Some(j) = jpeg(sw, sh, q)
                && j.len() <= MOST_JPEG
            {
                return Some((j, sw, sh));
            }
        }
    }
    None
}

/// At most `fps` frames a second, at a steady rate (CallCameraPace): a frame captured sooner than 1/fps after the last
/// one kept is passed over, and so is one that would make `fps` + 1 within a second. Times are seconds on any one clock;
/// 2 ms of a camera clock's jitter either way is allowed for.
pub(crate) struct Pace {
    every: f64,
    fps: usize,
    last: Option<f64>,
    /// the times of the last `fps` kept, oldest first
    kept: VecDeque<f64>,
}

impl Pace {
    const JITTER: f64 = 0.002;

    pub(crate) fn new(fps: f64) -> Pace {
        Pace { every: 1. / fps, fps: fps.round() as usize, last: None, kept: VecDeque::new() }
    }

    /// whether the frame captured at `t` goes; one that goes is the last from then on
    pub(crate) fn take(&mut self, t: f64) -> bool {
        match self.last {
            Some(last) if t >= last => {
                // a hair under the period, so a 10-a-second camera's every other frame isn't lost to its clock's jitter
                if t - last < self.every - Self::JITTER {
                    return false;
                }
                if self.kept.len() >= self.fps && self.kept.front().is_some_and(|k| t - k < 1. - Self::JITTER) {
                    return false;
                }
            }
            // a clock that went back: start over
            Some(_) => self.kept.clear(),
            None => {}
        }
        self.last = Some(t);
        self.kept.push_back(t);
        while self.kept.len() > self.fps {
            self.kept.pop_front();
        }
        true
    }
}

/// What a screen share is called (CallScreen.title): "Safari: pointman.ai" for a window, "Display 2" for one of
/// several displays, "Screen" for the only one; "A window" or "Screen" where macOS doesn't say (before 15.2).
pub(crate) fn screen_title(window: Option<(&str, &str)>, display: Option<(usize, usize)>, is_window: bool) -> String {
    if let Some((app, name)) = window {
        let both = [app, name].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(": ");
        if !both.is_empty() {
            return both.chars().take(80).collect();
        }
    }
    match display {
        Some((_, 1)) => "Screen".into(),
        Some((i, _)) => format!("Display {}", i + 1),
        None if is_window => "A window".into(),
        None => "Screen".into(),
    }
}

/// Share Screen or Window…: macOS's picker, then what's picked is shared. An Err at once: not in a call, or no picker
/// on this Mac.
pub(crate) fn screen(shared: &Arc<Shared>, client: &Client) -> Result<(), String> {
    if crate::calls::snapshot(shared).mine().is_none() {
        return Err(next_board::calls::NOT_IN_CALL.into());
    }
    #[cfg(target_os = "macos")]
    {
        mac::screen(shared, client)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = client;
        Err(next_board::calls::SHARE_NOT_HERE.into())
    }
}

/// Share Camera: asked for the first time, then this Mac's camera is shared. An Err at once: not in a call.
pub(crate) fn camera(shared: &Arc<Shared>, client: &Client) -> Result<(), String> {
    if crate::calls::snapshot(shared).mine().is_none() {
        return Err(next_board::calls::NOT_IN_CALL.into());
    }
    #[cfg(target_os = "macos")]
    {
        mac::camera(shared, client)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = client;
        Err(next_board::calls::SHARE_NOT_HERE.into())
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr::{NonNull, null_mut};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Mutex as StdMutex, Once, Weak};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use block2::RcBlock;
    use dispatch2::{DispatchQueue, DispatchRetained};
    use next_board::{CallFeed, pb};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, Message, define_class, msg_send};
    use objc2_app_kit::{NSWorkspace, NSWorkspaceSessionDidResignActiveNotification, NSWorkspaceWillSleepNotification};
    use objc2_av_foundation::{
        AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureOutput, AVCaptureSession,
        AVCaptureSessionPreset1280x720, AVCaptureSessionPresetHigh, AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate,
        AVMediaTypeVideo,
    };
    use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGError, CGGetActiveDisplayList, CGImage, CGImageAlphaInfo,
        CGImageByteOrderInfo, CGInterpolationQuality, kCGColorSpaceSRGB,
    };
    use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
    use objc2_core_video::{
        CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
        CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA,
    };
    use objc2_foundation::{NSDictionary, NSDistributedNotificationCenter, NSError, NSNotification, NSNumber, NSOperatingSystemVersion, NSProcessInfo, NSString};
    use objc2_screen_capture_kit::{
        SCContentFilter, SCContentSharingPicker, SCContentSharingPickerConfiguration, SCContentSharingPickerMode, SCContentSharingPickerObserver,
        SCFrameStatus, SCShareableContentStyle, SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamErrorCode, SCStreamFrameInfoStatus,
        SCStreamOutput, SCStreamOutputType,
    };
    use pointman_client::Client;

    use super::{CAMERA, CAMERA_CANT_START, CAMERA_REFUSED, CAMERA_STOPPED, Ladder, NEEDS_14, NO_CAMERA, Pace, SCREEN, SCREEN_REFUSED};
    use crate::Shared;

    /// how often a share looks at whether it's on still
    const LOOK: Duration = Duration::from_millis(250);

    fn now_ms() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
    }

    fn at_least(major: isize, minor: isize) -> bool {
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion { majorVersion: major, minorVersion: minor, patchVersion: 0 })
    }

    /// A line where a refused open's go: the call view shows it.
    fn said(shared: &Shared, line: impl Into<String>) {
        shared.state.lock().unwrap().refused.push(line.into());
        shared.changed();
    }

    /// An object made on one thread and used on another: ScreenCaptureKit's and AVFoundation's are safe to, though
    /// objc2 can't say so.
    struct Moved<T>(T);
    // SAFETY: only SCContentFilter, which ScreenCaptureKit hands across its own queues, is moved in one
    unsafe impl<T> Send for Moved<T> {}

    /// One share of yours going up: its feed, its number, and whether it's on still (the store says).
    struct Sending {
        id: String,
        no: u16,
        feed: Arc<dyn CallFeed>,
        on: AtomicBool,
    }

    impl Sending {
        fn send(&self, jpeg: Vec<u8>, w: u32, h: u32) {
            if self.on.load(Ordering::Relaxed)
                && let (Ok(w), Ok(h)) = (u16::try_from(w), u16::try_from(h))
            {
                self.feed.send_share(self.no, jpeg, w, h, now_ms());
            }
        }
    }

    /// StartCallShare with this title, then the pane its pictures go up.
    fn begin(shared: &Arc<Shared>, client: &Client, kind: pb::call_share::Kind, title: &str) -> Result<Arc<Sending>, String> {
        let share = crate::calls::start_share(shared, client, kind, title, None)?;
        let call = crate::calls::snapshot(shared).mine().map(|m| m.id.clone());
        let feed = call.and_then(|c| crate::calls::feed(shared, &c));
        let no = u16::try_from(share.no).ok().filter(|n| *n > 0);
        let (Some(feed), Some(no)) = (feed, no) else {
            crate::calls::stop_share(shared, &share.id);
            return Err("Couldn't share it in the call: its pane isn't open here yet.".into());
        };
        Ok(Arc::new(Sending { id: share.id.clone(), no, feed, on: AtomicBool::new(true) }))
    }

    /// Until the share's off (the store no longer has it) or its source says it stopped (`alive`'s why): then nothing
    /// more is sent, and a source that stopped says why and ends the share.
    fn watch(shared: &Arc<Shared>, sending: &Sending, mut alive: impl FnMut() -> Result<(), String>) {
        loop {
            std::thread::sleep(LOOK);
            if !crate::calls::snapshot(shared).sharing(&sending.id) {
                sending.on.store(false, Ordering::Relaxed);
                return;
            }
            if let Err(why) = alive() {
                sending.on.store(false, Ordering::Relaxed);
                said(shared, why);
                crate::calls::stop_share(shared, &sending.id);
                return;
            }
        }
    }

    // ---- a picture: a sample buffer's BGRA, as a JPEG that fits

    /// whose shares stop when the Mac sleeps or locks: the board that last shared
    static WHOSE: StdMutex<Option<Weak<Shared>>> = StdMutex::new(None);
    static GUARD: Once = Once::new();

    /// Sharing stops when the Mac sleeps or locks, or another person's session takes the screen (CallShareGuard): every
    /// share of yours, as Stop Sharing does. Not the display sleeping by itself: a person talking in a call needn't touch
    /// the Mac, and a display that locks as it sleeps says so.
    fn guard(shared: &Arc<Shared>) {
        *WHOSE.lock().unwrap() = Some(Arc::downgrade(shared));
        GUARD.call_once(|| {
            let stop = RcBlock::new(|_note: NonNull<NSNotification>| {
                let whose = WHOSE.lock().unwrap().as_ref().and_then(Weak::upgrade);
                if let Some(s) = whose {
                    crate::calls::stop_sharing(&s);
                }
            });
            let locked = NSString::from_str("com.apple.screenIsLocked");
            unsafe {
                let ws = NSWorkspace::sharedWorkspace().notificationCenter();
                for name in [NSWorkspaceWillSleepNotification, NSWorkspaceSessionDidResignActiveNotification] {
                    // kept as long as the app runs
                    std::mem::forget(ws.addObserverForName_object_queue_usingBlock(Some(name), None, None, &stop));
                }
                let centre = NSDistributedNotificationCenter::defaultCenter();
                std::mem::forget(centre.addObserverForName_object_queue_usingBlock(Some(&*locked), None, None, &stop));
            }
        });
    }

    fn srgb_context(data: *mut c_void, w: usize, h: usize, row: usize) -> Option<CFRetained<CGContext>> {
        let srgb = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
        // little-endian 32-bit, the first byte skipped: B, G, R, x in memory, as the capture gives it
        let info = CGImageAlphaInfo::NoneSkipFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        // SAFETY: `data` is null (CoreGraphics allocates) or holds `h` rows of `row` bytes while the context is used
        unsafe { CGBitmapContextCreate(data, w, h, 8, row, Some(&srgb), info) }
    }

    /// `image` drawn at `w` × `h`, smoothly.
    fn scaled(image: &CGImage, w: u32, h: u32) -> Option<CFRetained<CGImage>> {
        let context = srgb_context(null_mut(), w as usize, h as usize, 0)?;
        CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::High);
        CGContext::draw_image(Some(&context), CGRect::new(CGPoint::new(0., 0.), CGSize::new(w as f64, h as f64)), Some(image));
        CGBitmapContextCreateImage(Some(&context))
    }

    /// `image` as the ladder's first JPEG that fits, and its size.
    fn encoded(image: &CGImage, l: &Ladder) -> Option<(Vec<u8>, u32, u32)> {
        let (w, h) = (CGImage::width(Some(image)) as u32, CGImage::height(Some(image)) as u32);
        let mut sized: Option<((u32, u32), CFRetained<CGImage>)> = None;
        super::ladder(l, w, h, |sw, sh, q| {
            if (sw, sh) == (w, h) {
                return crate::image_prep::jpeg_of(image, q).map(|(j, _)| j);
            }
            if sized.as_ref().is_none_or(|(s, _)| *s != (sw, sh)) {
                sized = Some(((sw, sh), scaled(image, sw, sh)?));
            }
            crate::image_prep::jpeg_of(&sized.as_ref()?.1, q).map(|(j, _)| j)
        })
    }

    /// A sample buffer's picture (BGRA) as a JPEG that fits, made while its pixels are locked.
    fn frame_jpeg(sample: &CMSampleBuffer, l: &Ladder) -> Option<(Vec<u8>, u32, u32)> {
        let pixels = unsafe { sample.image_buffer() }?;
        if unsafe { CVPixelBufferLockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) } != 0 {
            return None;
        }
        let (w, h, row) = (CVPixelBufferGetWidth(&pixels), CVPixelBufferGetHeight(&pixels), CVPixelBufferGetBytesPerRow(&pixels));
        let base = CVPixelBufferGetBaseAddress(&pixels);
        let out = if base.is_null() || w == 0 || h == 0 {
            None
        } else {
            srgb_context(base, w, h, row).and_then(|c| CGBitmapContextCreateImage(Some(&c))).and_then(|image| encoded(&image, l))
        };
        unsafe { CVPixelBufferUnlockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) };
        out
    }

    // ---- a display or a window

    /// what ended a screen capture, in words to act on (CallScreen.words)
    fn stopped_words(e: &NSError) -> String {
        if e.code() == SCStreamErrorCode::UserDeclined.0 {
            return SCREEN_REFUSED.into();
        }
        format!("The screen share stopped: {}", e.localizedDescription())
    }

    /// a frame whose picture changed: ScreenCaptureKit marks a still screen's `idle`
    fn complete(sample: &CMSampleBuffer) -> bool {
        unsafe {
            let Some(infos) = sample.sample_attachments_array(false) else { return false };
            if infos.count() < 1 {
                return false;
            }
            let Some(first) = (infos.value_at_index(0) as *const CFDictionary).as_ref() else { return false };
            let key: *const c_void = (SCStreamFrameInfoStatus as *const NSString).cast();
            let status = (first.value(key) as *const CFNumber).as_ref().and_then(CFNumber::as_i64);
            status == Some(SCFrameStatus::Complete.0 as i64)
        }
    }

    struct PickerIvars {
        shared: Weak<Shared>,
        client: Client,
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this has no Drop
        #[unsafe(super(NSObject))]
        #[name = "PointmanNextCallScreenPicker"]
        #[ivars = PickerIvars]
        struct Picker;

        unsafe impl NSObjectProtocol for Picker {}

        unsafe impl SCContentSharingPickerObserver for Picker {
            #[unsafe(method(contentSharingPicker:didCancelForStream:))]
            fn did_cancel(&self, _picker: &SCContentSharingPicker, _stream: Option<&SCStream>) {
                DispatchQueue::main().exec_async(picked);
            }

            #[unsafe(method(contentSharingPicker:didUpdateWithFilter:forStream:))]
            fn did_update(&self, _picker: &SCContentSharingPicker, filter: &SCContentFilter, _stream: Option<&SCStream>) {
                DispatchQueue::main().exec_async(picked);
                let Some(shared) = self.ivars().shared.upgrade() else { return };
                let (client, filter) = (self.ivars().client.clone(), Moved(filter.retain()));
                let _ = std::thread::Builder::new().name("live-call-screen".into()).spawn(move || {
                    let filter = filter;
                    capture_screen(&shared, &client, &filter.0);
                });
            }

            #[unsafe(method(contentSharingPickerStartDidFailWithError:))]
            fn did_fail(&self, error: &NSError) {
                DispatchQueue::main().exec_async(picked);
                if let Some(shared) = self.ivars().shared.upgrade() {
                    said(&shared, format!("Couldn't show the screen picker: {}", error.localizedDescription()));
                }
            }
        }
    );

    impl Picker {
        fn new(ivars: PickerIvars) -> Retained<Self> {
            let this = Self::alloc().set_ivars(ivars);
            // SAFETY: NSObject's init, on a class that adds nothing to it
            unsafe { msg_send![super(this), init] }
        }
    }

    thread_local! {
        /// the picker's observer while it shows: the picker holds its observers weakly (main thread only)
        static PICKER: RefCell<Option<Retained<Picker>>> = const { RefCell::new(None) };
    }

    /// The picker's done (something picked, cancelled, or it failed): it lets its observer go. On the main thread.
    fn picked() {
        if let Some(observer) = PICKER.with(|p| p.borrow_mut().take()) {
            unsafe {
                let picker = SCContentSharingPicker::sharedPicker();
                picker.removeObserver(ProtocolObject::from_ref(&*observer));
                picker.setActive(false);
            }
        }
    }

    pub(super) fn screen(shared: &Arc<Shared>, client: &Client) -> Result<(), String> {
        if !at_least(14, 0) {
            return Err(NEEDS_14.into());
        }
        if MainThreadMarker::new().is_none() {
            return Err("The screen picker opens from the window.".into());
        }
        guard(shared);
        picked();
        let observer = Picker::new(PickerIvars { shared: Arc::downgrade(shared), client: client.clone() });
        unsafe {
            let picker = SCContentSharingPicker::sharedPicker();
            let config: Retained<SCContentSharingPickerConfiguration> = SCContentSharingPickerConfiguration::new();
            config.setAllowedPickerModes(SCContentSharingPickerMode::SingleDisplay | SCContentSharingPickerMode::SingleWindow);
            picker.setDefaultConfiguration(&config);
            picker.addObserver(ProtocolObject::from_ref(&*observer));
            picker.setActive(true);
            picker.present();
        }
        PICKER.with(|p| *p.borrow_mut() = Some(observer));
        Ok(())
    }

    /// A display's place among this Mac's: its index, and how many there are.
    fn display_place(id: u32) -> Option<(usize, usize)> {
        let mut ids = [0u32; 16];
        let mut n = 0u32;
        if unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut n) } != CGError::Success {
            return None;
        }
        let ids = &ids[..(n as usize).min(16)];
        ids.iter().position(|d| *d == id).map(|i| (i, ids.len()))
    }

    /// What the picked display or window is called; macOS says what a filter holds from 15.2.
    fn title_of(filter: &SCContentFilter) -> String {
        unsafe {
            let (mut window, mut display) = (None, None);
            if at_least(15, 2) {
                if let Some(w) = filter.includedWindows().firstObject() {
                    let app = w.owningApplication().map(|a| a.applicationName().to_string()).unwrap_or_default();
                    let name = w.title().map(|t| t.to_string()).unwrap_or_default();
                    window = Some((app, name));
                } else if let Some(d) = filter.includedDisplays().firstObject() {
                    display = display_place(d.displayID());
                }
            }
            let is_window = filter.style() == SCShareableContentStyle::Window;
            super::screen_title(window.as_ref().map(|(a, n)| (a.as_str(), n.as_str())), display, is_window)
        }
    }

    struct ScreenIvars {
        sending: Arc<Sending>,
        /// when the last picture went (Unix ms): at most one every 200 ms
        last: AtomicU64,
        /// why the capture stopped, when it did
        failed: Arc<StdMutex<Option<String>>>,
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this has no Drop
        #[unsafe(super(NSObject))]
        #[name = "PointmanNextCallScreen"]
        #[ivars = ScreenIvars]
        struct ScreenOutput;

        unsafe impl NSObjectProtocol for ScreenOutput {}

        unsafe impl SCStreamOutput for ScreenOutput {
            // ScreenCaptureKit's frames, on its own queue: only a complete one (a changed picture), at most one every
            // 200 ms, as a JPEG.
            #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
            fn did_output(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
                let i = self.ivars();
                if kind != SCStreamOutputType::Screen || !i.sending.on.load(Ordering::Relaxed) || !complete(sample) {
                    return;
                }
                let now = now_ms();
                if now < i.last.load(Ordering::Relaxed) + 200 {
                    return;
                }
                if let Some((jpeg, w, h)) = frame_jpeg(sample, &SCREEN) {
                    i.last.store(now, Ordering::Relaxed);
                    i.sending.send(jpeg, w, h);
                }
            }
        }

        unsafe impl SCStreamDelegate for ScreenOutput {
            #[unsafe(method(stream:didStopWithError:))]
            fn did_stop(&self, _stream: &SCStream, error: &NSError) {
                *self.ivars().failed.lock().unwrap() = Some(stopped_words(error));
            }
        }
    );

    impl ScreenOutput {
        fn new(ivars: ScreenIvars) -> Retained<Self> {
            let this = Self::alloc().set_ivars(ivars);
            // SAFETY: NSObject's init, on a class that adds nothing to it
            unsafe { msg_send![super(this), init] }
        }
    }

    /// The picked display or window, shared: StartCallShare, then its stream until the share's off.
    fn capture_screen(shared: &Arc<Shared>, client: &Client, filter: &SCContentFilter) {
        let title = title_of(filter);
        let sending = match begin(shared, client, pb::call_share::Kind::KIND_SCREEN, &title) {
            Ok(s) => s,
            Err(e) => return said(shared, e),
        };
        let output = ScreenOutput::new(ScreenIvars { sending: sending.clone(), last: AtomicU64::new(0), failed: Arc::default() });
        let failed = output.ivars().failed.clone();
        let stream = unsafe {
            let config = SCStreamConfiguration::new();
            let scale = filter.pointPixelScale() as f64;
            let rect = filter.contentRect();
            let (w, h) = super::fit((rect.size.width * scale) as u32, (rect.size.height * scale) as u32, SCREEN.most);
            config.setWidth(w.max(2) as usize);
            config.setHeight(h.max(2) as usize);
            config.setMinimumFrameInterval(CMTime { value: 1, timescale: 5, flags: CMTimeFlags::Valid, epoch: 0 });
            config.setPixelFormat(kCVPixelFormatType_32BGRA);
            config.setQueueDepth(3);
            config.setShowsCursor(true);
            config.setCapturesAudio(false);
            let stream = SCStream::initWithFilter_configuration_delegate(SCStream::alloc(), filter, &config, Some(ProtocolObject::from_ref(&*output)));
            if let Err(e) = stream.addStreamOutput_type_sampleHandlerQueue_error(ProtocolObject::from_ref(&*output), SCStreamOutputType::Screen, None) {
                said(shared, format!("Couldn't share the screen: {}", e.localizedDescription()));
                crate::calls::stop_share(shared, &sending.id);
                return;
            }
            let why = failed.clone();
            let done = RcBlock::new(move |error: *mut NSError| {
                if let Some(e) = error.as_ref() {
                    *why.lock().unwrap() = Some(stopped_words(e));
                }
            });
            stream.startCaptureWithCompletionHandler(Some(&*done));
            stream
        };
        watch(shared, &sending, || match failed.lock().unwrap().take() {
            Some(why) => Err(why),
            None => Ok(()),
        });
        unsafe { stream.stopCaptureWithCompletionHandler(None) };
    }

    // ---- the camera

    struct CameraIvars {
        sending: Arc<Sending>,
        pace: StdMutex<Pace>,
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this has no Drop
        #[unsafe(super(NSObject))]
        #[name = "PointmanNextCallCamera"]
        #[ivars = CameraIvars]
        struct CameraOutput;

        unsafe impl NSObjectProtocol for CameraOutput {}

        unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for CameraOutput {
            // one frame from the camera, on its queue: kept if it's due, then scaled, encoded and handed on
            #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
            fn did_output(&self, _output: &AVCaptureOutput, sample: &CMSampleBuffer, _connection: &AVCaptureConnection) {
                let i = self.ivars();
                if !i.sending.on.load(Ordering::Relaxed) {
                    return;
                }
                let at = unsafe { sample.presentation_time_stamp() };
                if !at.flags.contains(CMTimeFlags::Valid) || at.timescale <= 0 || !i.pace.lock().unwrap().take(at.value as f64 / at.timescale as f64) {
                    return;
                }
                if let Some((jpeg, w, h)) = frame_jpeg(sample, &CAMERA) {
                    i.sending.send(jpeg, w, h);
                }
            }
        }
    );

    impl CameraOutput {
        fn new(ivars: CameraIvars) -> Retained<Self> {
            let this = Self::alloc().set_ivars(ivars);
            // SAFETY: NSObject's init, on a class that adds nothing to it
            unsafe { msg_send![super(this), init] }
        }
    }

    /// Whether this app may use the camera: asked now if it hasn't been (the person answers on screen).
    fn camera_allowed() -> bool {
        unsafe {
            let Some(video) = AVMediaTypeVideo else { return false };
            match AVCaptureDevice::authorizationStatusForMediaType(video) {
                AVAuthorizationStatus::Authorized => true,
                AVAuthorizationStatus::NotDetermined => {
                    let (tx, rx) = channel();
                    let block = RcBlock::new(move |granted: Bool| {
                        let _ = tx.send(granted.as_bool());
                    });
                    AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &block);
                    rx.recv_timeout(Duration::from_secs(300)).unwrap_or(false)
                }
                _ => false,
            }
        }
    }

    pub(super) fn camera(shared: &Arc<Shared>, client: &Client) -> Result<(), String> {
        guard(shared);
        let (s, c) = (shared.clone(), client.clone());
        std::thread::Builder::new().name("live-call-camera".into()).spawn(move || capture_camera(&s, &c)).map(|_| ()).map_err(|e| e.to_string())
    }

    /// The camera, shared: asked for, StartCallShare with its name, then its session until the share's off or the
    /// camera stops.
    fn capture_camera(shared: &Arc<Shared>, client: &Client) {
        if !camera_allowed() {
            return said(shared, CAMERA_REFUSED);
        }
        let device = unsafe { AVMediaTypeVideo.and_then(|v| AVCaptureDevice::defaultDeviceWithMediaType(v)) };
        let Some(device) = device else { return said(shared, NO_CAMERA) };
        let title = unsafe { device.localizedName() }.to_string();
        let sending = match begin(shared, client, pb::call_share::Kind::KIND_CAMERA, &title) {
            Ok(s) => s,
            Err(e) => return said(shared, e),
        };
        let Some((session, _output, _queue)) = start_camera(&device, &sending) else {
            said(shared, CAMERA_CANT_START);
            crate::calls::stop_share(shared, &sending.id);
            return;
        };
        let mut ran = false;
        watch(shared, &sending, || {
            // stopped under it: another app took the camera, or it went
            if unsafe { session.isRunning() } {
                ran = true;
                Ok(())
            } else if ran {
                Err(CAMERA_STOPPED.into())
            } else {
                Ok(())
            }
        });
        unsafe { session.stopRunning() };
    }

    /// The session with `device` in and BGRA frames out to their delegate on a queue of their own, at 720p where it has
    /// it, running. None when it won't.
    fn start_camera(device: &AVCaptureDevice, sending: &Arc<Sending>) -> Option<(Retained<AVCaptureSession>, Retained<CameraOutput>, DispatchRetained<DispatchQueue>)> {
        unsafe {
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(device).ok()?;
            let session = AVCaptureSession::new();
            session.beginConfiguration();
            let preset = if session.canSetSessionPreset(AVCaptureSessionPreset1280x720) { AVCaptureSessionPreset1280x720 } else { AVCaptureSessionPresetHigh };
            session.setSessionPreset(preset);
            if !session.canAddInput(&input) {
                session.commitConfiguration();
                return None;
            }
            session.addInput(&input);
            let output = AVCaptureVideoDataOutput::new();
            let key: &NSString = &*(kCVPixelBufferPixelFormatTypeKey as *const CFString as *const NSString);
            let bgra = NSNumber::numberWithUnsignedInt(kCVPixelFormatType_32BGRA);
            let value: &AnyObject = &bgra;
            let settings = NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[value]);
            output.setVideoSettings(Some(&*settings));
            output.setAlwaysDiscardsLateVideoFrames(true);
            let delegate = CameraOutput::new(CameraIvars { sending: sending.clone(), pace: StdMutex::new(Pace::new(5.)) });
            let queue = DispatchQueue::new("ai.aurelio.pointman-next.call.camera", None);
            output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*delegate)), Some(&*queue));
            if !session.canAddOutput(&output) {
                session.commitConfiguration();
                return None;
            }
            session.addOutput(&output);
            session.commitConfiguration();
            session.startRunning();
            Some((session, delegate, queue))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_its_long_edge_and_keeps_its_shape() {
        assert_eq!(fit(3840, 2160, 1920), (1920, 1080));
        assert_eq!(fit(1000, 500, 1920), (1000, 500), "never bigger");
        assert_eq!(fit(1, 5000, 1920), (1, 1920), "at least 1");
        assert_eq!(fit(0, 10, 1920), (0, 0));
        assert_eq!(fit_even(1920, 1080, 1280), (1280, 720));
        assert_eq!(fit_even(1279, 721, 640), (640, 360));
        assert_eq!(fit_even(3, 1001, 640), (2, 640), "even, and at least 2");
        assert_eq!(fit_even(640, 480, 1280), (640, 480), "not scaled: as it was");
    }

    /// The ladder: the best quality that fits, then smaller, as Swift's CallShareJPEG and CallCameraJPEG
    #[test]
    fn a_picture_is_the_best_jpeg_that_fits_a_share_frame() {
        // a "JPEG" of `w * h * q / k` bytes: smaller with size and quality
        let made = |k: f64| move |w: u32, h: u32, q: f64| Some(vec![0u8; (w as f64 * h as f64 * q / k) as usize]);
        let (j, w, h) = ladder(&SCREEN, 3840, 2160, made(10.)).unwrap();
        assert_eq!((w, h), (1920, 1080));
        assert_eq!(j.len(), (1920. * 1080. * 0.8 / 10.) as usize, "0.8 fits");
        let mut tried = vec![];
        let got = ladder(&SCREEN, 1920, 1080, |w, h, q| {
            tried.push((w, h, q));
            made(1.)(w, h, q)
        });
        assert_eq!(tried[..6], [(1920, 1080, 0.8), (1920, 1080, 0.65), (1920, 1080, 0.5), (1920, 1080, 0.35), (1920, 1080, 0.2), (1440, 810, 0.5)]);
        assert_eq!(got.map(|(_, w, h)| (w, h)), Some((960, 540)), "half the size at 0.5 is the first that fits");
        assert!(ladder(&SCREEN, 1920, 1080, |_, _, _| Some(vec![0; MOST_JPEG + 1])).is_none(), "nothing fits");
        let (_, w, h) = ladder(&CAMERA, 1920, 1080, made(10.)).unwrap();
        assert_eq!((w, h), (1280, 720), "a camera's long edge is 1280");
        let mut sizes = vec![];
        let _ = ladder(&CAMERA, 1280, 720, |w, h, _| {
            sizes.push((w, h));
            None
        });
        sizes.dedup();
        assert_eq!(sizes, [(1280, 720), (960, 540), (640, 360)]);
    }

    /// At most 5 a second at a steady rate, from a camera that gives 10
    #[test]
    fn the_camera_goes_at_five_a_second() {
        let mut pace = Pace::new(5.);
        let kept: Vec<usize> = (0..20).filter(|i| pace.take(*i as f64 * 0.1)).collect();
        assert_eq!(kept, [0, 2, 4, 6, 8, 10, 12, 14, 16, 18], "every other one");
        let mut pace = Pace::new(5.);
        let jittery = [0.0, 0.199, 0.4, 0.601, 0.8];
        assert!(jittery.iter().all(|t| pace.take(*t)), "2 ms either way is the clock's");
        assert!(!pace.take(0.9), "too soon");
        let mut pace = Pace::new(5.);
        assert!(pace.take(10.) && pace.take(5.), "a clock that went back starts over");
    }

    #[test]
    fn a_screen_share_is_called_what_it_shows() {
        assert_eq!(screen_title(Some(("Safari", "pointman.ai")), None, true), "Safari: pointman.ai");
        assert_eq!(screen_title(Some(("Terminal", "")), None, true), "Terminal");
        assert_eq!(screen_title(Some(("", "")), None, true), "A window");
        assert_eq!(screen_title(Some(("x", &"y".repeat(100))), None, true).chars().count(), 80);
        assert_eq!(screen_title(None, Some((1, 2)), false), "Display 2");
        assert_eq!(screen_title(None, Some((0, 1)), false), "Screen");
        assert_eq!(screen_title(None, None, false), "Screen");
    }
}
