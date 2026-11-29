//! Stills of the app's own windows, with no Screen Recording (VEL-76): with `POINTMAN_NEXT_STILLS=<dir>`, a `SIGUSR1`
//! (`kill -USR1 <pid>`) has each open window write `<dir>/<window>-<unix ms>.png` of itself, as the window server draws
//! it, and print `still: <path>`. An app may capture its own windows without asking: the Swift keys-smoke's `capture()`
//! (macos/Tools/keys-smoke/main.swift:67) takes its stills so. Nothing activates, takes focus or moves.
//!
//! The signal only writes a byte to a pipe (all a handler may do); a thread reading the pipe wakes a task on the main
//! thread, which lists the windows and stamps the time within a frame or two of the signal. Each window's capture and
//! its PNG are made off the main thread, so the windows go on drawing: signals 60 ms apart are stills 60 ms apart, each
//! of its own frame. A PNG is written as `<name>.part` and renamed once it's whole, so a `.png` is never half of one.

use std::path::{Path, PathBuf};

use gpui::App;

/// The variable that names the folder.
pub const ENV: &str = "POINTMAN_NEXT_STILLS";

/// A frame at 60 Hz, near enough: a signal within it of the last round's is of the same frame, and is that round's.
pub const FRAME_MS: u128 = 16;

/// The folder the stills go in, from `POINTMAN_NEXT_STILLS`: None when unset or empty, and then a `SIGUSR1` is dropped
/// (`ignore`).
pub fn dir_from(value: Option<&str>) -> Option<PathBuf> {
    value.map(str::trim).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// A window's part of its still's name: its title in lower case, its words joined by `-` ("Pointman Next" →
/// "pointman-next"), "window" when it has none.
pub fn window_part(title: &str) -> String {
    let words: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() { "window".to_string() } else { words.join("-") }
}

/// The file names for one signal's windows, by their titles in order: `<window>-<unix ms>.png`, and a second window of
/// the same title `<window>-2-<unix ms>.png`, so no still writes over another.
pub fn names(titles: &[String], unix_ms: u128) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    titles
        .iter()
        .map(|t| {
            let part = window_part(t);
            let n = seen.iter().filter(|s| **s == part).count();
            seen.push(part.clone());
            if n == 0 { format!("{part}-{unix_ms}.png") } else { format!("{part}-{}-{unix_ms}.png", n + 1) }
        })
        .collect()
}

/// From now on each `SIGUSR1` takes a still of every open window into `dir` (main.rs calls it once, at launch, when
/// `POINTMAN_NEXT_STILLS` names one). A burst inside one frame is one round: the signals waiting when the main thread
/// gets to them, and any within `FRAME_MS` of the last round. The main thread only lists the windows and stamps the
/// time; the stills are made off it, so the windows go on drawing between one round and the next.
pub fn listen(dir: PathBuf, cx: &mut App) {
    #[cfg(target_os = "macos")]
    {
        use futures::StreamExt;
        let mut signals = match native::signals() {
            Ok(rx) => rx,
            Err(e) => {
                eprintln!("still: SIGUSR1 can't be listened for ({e}): no stills");
                // a pipe that didn't open left no handler: a signal would end the app
                ignore();
                return;
            }
        };
        cx.spawn(async move |cx| {
            let mut last = None;
            while signals.next().await.is_some() {
                // a burst of signals is one round
                while signals.try_recv().is_ok() {}
                let Ok(round) = cx.update(Round::now) else { return };
                if !round.follows(last) {
                    continue;
                }
                last = Some(round.ms);
                let dir = dir.clone();
                cx.background_executor().spawn(async move { round.write(&dir) }).detach();
            }
        })
        .detach();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (dir, cx);
        eprintln!("still: stills are the Mac's only");
    }
}

/// At launch, from `POINTMAN_NEXT_STILLS`'s value (main.rs): stills on `SIGUSR1` when it names a folder, else the
/// signal is dropped, so a stray one can't end the app (VEL-93).
pub fn follow(value: Option<&str>, cx: &mut App) {
    match dir_from(value) {
        Some(dir) => listen(dir, cx),
        None => ignore(),
    }
}

/// From now on a `SIGUSR1` is caught and dropped, unless something has it already (the stills' own handler, or an
/// ignore the app was launched with). Caught, not `SIG_IGN`: an ignored signal stays ignored through exec, so every
/// shell in the app's terminals would ignore it too; a caught one is the default again in a child.
pub fn ignore() {
    #[cfg(target_os = "macos")]
    if let Err(e) = native::drop_signals() {
        eprintln!("still: SIGUSR1 can't be dropped ({e}): one would end the app");
    }
}

/// One round of stills: when the signal was taken (unix ms, the stills' names) and the app's windows on screen then,
/// each its title and its number with the window server.
#[derive(Debug, Clone, PartialEq)]
pub struct Round {
    pub ms: u128,
    pub windows: Vec<(String, isize)>,
}

impl Round {
    /// The main thread's part: the time and the windows, nothing captured or written (a test's windows have no
    /// NSWindow: none).
    pub fn now(cx: &mut App) -> Round {
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let mut windows: Vec<(String, isize)> = Vec::new();
        for handle in cx.windows() {
            let _ = handle.update(cx, |_, window, _| {
                #[cfg(target_os = "macos")]
                if let Some(shot) = native::window_of(window) {
                    windows.push(shot);
                }
                #[cfg(not(target_os = "macos"))]
                let _ = window;
            });
        }
        Round { ms, windows }
    }

    /// Whether this round has stills to take after the last one, taken at `last`: none with no window on screen, and
    /// none within a frame of the last (the same frame again; in the same ms, the last's names too).
    pub fn follows(&self, last: Option<u128>) -> bool {
        !self.windows.is_empty() && last.is_none_or(|l| self.ms.abs_diff(l) >= FRAME_MS)
    }

    /// The rest, off the main thread: each window captured as the window server has it now and written to `dir`, its
    /// path printed once it's whole (or why it isn't). No window makes no folder.
    pub fn write(&self, dir: &Path) -> Vec<PathBuf> {
        if self.windows.is_empty() {
            return Vec::new();
        }
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("still: {}: {e}", dir.display());
            return Vec::new();
        }
        let titles: Vec<String> = self.windows.iter().map(|(t, _)| t.clone()).collect();
        let mut written = Vec::new();
        for ((_, number), name) in self.windows.iter().zip(names(&titles, self.ms)) {
            let path = dir.join(name);
            #[cfg(target_os = "macos")]
            let done = native::write_png(*number, &path);
            #[cfg(not(target_os = "macos"))]
            let done: Result<(), String> = { let _ = number; Err("the Mac's only".into()) };
            match done {
                Ok(()) => {
                    println!("still: {}", path.display());
                    written.push(path);
                }
                Err(e) => eprintln!("still: {}: {e}", path.display()),
            }
        }
        written
    }
}

/// `path` written whole or not at all: `write` makes `<path>.part`, which is then renamed to `path`, so a reader waiting
/// for a `.png` never copies half of one. When either fails the part is removed.
pub fn whole(path: &Path, write: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let done = write(&part).and_then(|()| std::fs::rename(&part, path).map_err(|e| format!("renaming its .part: {e}")));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

#[cfg(target_os = "macos")]
mod native {
    use std::ffi::{c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicI32, Ordering};

    use futures::channel::mpsc;
    use gpui::Window;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// The pipe's write end, for the handler (-1 until it's open).
    static WAKE: AtomicI32 = AtomicI32::new(-1);
    /// The one listener a process has (the handler and the pipe are the process's).
    static LISTENING: OnceLock<std::sync::Mutex<Option<mpsc::UnboundedReceiver<()>>>> = OnceLock::new();

    extern "C" fn on_usr1(_: libc::c_int) {
        let fd = WAKE.load(Ordering::Relaxed);
        if fd >= 0 {
            let byte = 1u8;
            // SAFETY: write(2) is async-signal-safe; the pipe's write end doesn't block, so a full pipe drops the byte
            // (a round is already coming)
            unsafe { libc::write(fd, &byte as *const u8 as *const c_void, 1) };
        }
    }

    /// The signals, one `()` each: a pipe the handler writes, and a thread reading it. Once a process; a second call
    /// gets nothing (the first has them).
    pub fn signals() -> std::io::Result<mpsc::UnboundedReceiver<()>> {
        let slot = LISTENING.get_or_init(|| std::sync::Mutex::new(open().map_err(|e| eprintln!("still: {e}")).ok()));
        slot.lock()
            .ok()
            .and_then(|mut rx| rx.take())
            .ok_or_else(|| std::io::Error::other("SIGUSR1 is listened for already, or its pipe didn't open"))
    }

    fn open() -> std::io::Result<mpsc::UnboundedReceiver<()>> {
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: plain syscalls on fds this function owns
        unsafe {
            if libc::pipe(fds.as_mut_ptr()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // neither end goes to a terminal's shell or any other child; the handler never blocks
            for fd in fds {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            libc::fcntl(fds[1], libc::F_SETFL, libc::fcntl(fds[1], libc::F_GETFL) | libc::O_NONBLOCK);
        }
        WAKE.store(fds[1], Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded();
        let read = fds[0];
        std::thread::Builder::new().name("stills".into()).spawn(move || {
            let mut buf = [0u8; 64];
            loop {
                // SAFETY: reads into a buffer of its own length
                let n = unsafe { libc::read(read, buf.as_mut_ptr() as *mut c_void, buf.len()) };
                if n > 0 {
                    if tx.unbounded_send(()).is_err() {
                        return;
                    }
                } else if n == 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                    return;
                }
            }
        })?;
        // SAFETY: a handler that only writes to the pipe; SA_RESTART so the app's own reads aren't cut short by it
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_usr1 as extern "C" fn(libc::c_int) as usize;
            sa.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut sa.sa_mask);
            if libc::sigaction(libc::SIGUSR1, &sa, std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(rx)
    }

    extern "C" fn dropped(_: libc::c_int) {}

    /// A handler that does nothing, for `SIGUSR1`, if it has none and isn't ignored (else it's left as it is).
    pub fn drop_signals() -> std::io::Result<()> {
        // SAFETY: sigaction reads the signal's disposition, then sets one whose handler does nothing at all
        unsafe {
            let mut now: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(libc::SIGUSR1, std::ptr::null(), &mut now) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if now.sa_sigaction != libc::SIG_DFL {
                return Ok(());
            }
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = dropped as extern "C" fn(libc::c_int) as usize;
            sa.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut sa.sa_mask);
            if libc::sigaction(libc::SIGUSR1, &sa, std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    /// The window's title and its number with the window server, while it's on screen (a test's window has no
    /// NSWindow: None, as scheme.rs's `native`).
    pub fn window_of(window: &Window) -> Option<(String, isize)> {
        MainThreadMarker::new()?;
        let h = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(a) = h.as_raw() else { return None };
        // SAFETY: GPUI's window handle is its content NSView, alive as long as the window
        let view = unsafe { Retained::retain(a.ns_view.as_ptr() as *mut NSView) }?;
        let w = view.window()?;
        if !w.isVisible() {
            return None;
        }
        Some((w.title().to_string(), w.windowNumber()))
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }
    /// CGRectNull: the window's own bounds
    const NULL_RECT: CGRect = CGRect { x: f64::INFINITY, y: f64::INFINITY, w: 0., h: 0. };
    /// kCGWindowListOptionIncludingWindow
    const INCLUDING_WINDOW: u32 = 1 << 3;
    /// kCGWindowImageBoundsIgnoreFraming | kCGWindowImageBestResolution, as main.swift:67 (`1 | 8`)
    const IGNORE_FRAMING_BEST: u32 = 1 | 8;
    const UTF8: u32 = 0x0800_0100;

    type Create = unsafe extern "C" fn(CGRect, u32, u32, u32) -> *const c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFURLCreateFromFileSystemRepresentation(alloc: *const c_void, buf: *const u8, len: isize, dir: u8) -> *const c_void;
        fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> *const c_void;
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGImageGetWidth(image: *const c_void) -> usize;
        fn CGImageGetHeight(image: *const c_void) -> usize;
    }
    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        fn CGImageDestinationCreateWithURL(url: *const c_void, ty: *const c_void, count: usize, options: *const c_void) -> *const c_void;
        fn CGImageDestinationAddImage(dest: *const c_void, image: *const c_void, properties: *const c_void);
        fn CGImageDestinationFinalize(dest: *const c_void) -> bool;
    }

    /// CGWindowListCreateImage is gone from the macOS 15 SDK but still in CoreGraphics (DebugSnapshot.swift:16), so it's
    /// looked up, as the Swift app does.
    fn create() -> Option<Create> {
        static CREATE: OnceLock<usize> = OnceLock::new();
        // SAFETY: a symbol of the process's own, looked up by its C name
        let sym = *CREATE.get_or_init(|| unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"CGWindowListCreateImage".as_ptr()) } as usize);
        // SAFETY: CGWindowListCreateImage's C signature
        (sym != 0).then(|| unsafe { std::mem::transmute::<usize, Create>(sym) })
    }

    /// The window as the window server draws it, written to `path` as a PNG (through `<path>.part`). Any thread: the
    /// window server's call and ImageIO need no main thread.
    pub fn write_png(number: isize, path: &Path) -> Result<(), String> {
        let create = create().ok_or("no CGWindowListCreateImage in CoreGraphics")?;
        let number = u32::try_from(number).map_err(|_| format!("window number {number}"))?;
        // SAFETY: the create rule: the image made here is released here, once
        unsafe {
            let image = create(NULL_RECT, INCLUDING_WINDOW, number, IGNORE_FRAMING_BEST);
            if image.is_null() {
                return Err(format!("the window server gave no image of window {number}"));
            }
            let done = super::whole(path, |part| write_image(image, part));
            CFRelease(image);
            done
        }
    }

    /// A CGImage written to `path` as a PNG, by ImageIO.
    ///
    /// # Safety
    /// `image` is a live CGImage.
    unsafe fn write_image(image: *const c_void, path: &Path) -> Result<(), String> {
        // SAFETY: the create rule: each object made here is released here, once
        unsafe {
            let (w, h) = (CGImageGetWidth(image), CGImageGetHeight(image));
            if w == 0 || h == 0 {
                return Err(format!("an empty image ({w}×{h})"));
            }
            let bytes = path.as_os_str().as_bytes();
            let url = CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, 0);
            let ty = CFStringCreateWithCString(std::ptr::null(), c"public.png".as_ptr(), UTF8);
            let dest = if url.is_null() || ty.is_null() { std::ptr::null() } else { CGImageDestinationCreateWithURL(url, ty, 1, std::ptr::null()) };
            let done = !dest.is_null() && {
                CGImageDestinationAddImage(dest, image, std::ptr::null());
                CGImageDestinationFinalize(dest)
            };
            for cf in [dest, ty, url] {
                if !cf.is_null() {
                    CFRelease(cf);
                }
            }
            if done { Ok(()) } else { Err(format!("ImageIO didn't write the {w}×{h} image")) }
        }
    }

    #[cfg(test)]
    mod tests {
        use futures::StreamExt;

        /// A SIGUSR1 reaches the listener as one `()`, through the pipe, and a second listener gets none (the process
        /// has one).
        #[test]
        fn a_signal_reaches_the_listener_once_through_the_pipe() {
            let mut rx = super::signals().expect("the pipe and the handler");
            assert!(super::signals().is_err(), "one listener a process");
            let (tx, got) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(futures::executor::block_on(rx.next()));
            });
            // SAFETY: the handler above is installed: the signal only writes a byte to the pipe
            unsafe { libc::raise(libc::SIGUSR1) };
            let heard = got.recv_timeout(std::time::Duration::from_secs(5)).expect("the listener woke within 5 s");
            assert_eq!(heard, Some(()));
        }

        /// Set for the child below, so it does its part only when the test below starts it.
        const CHILD: &str = "POINTMAN_NEXT_STILLS_TEST_CHILD";

        /// The child's half of the test below: run on its own, in a process of its own, by it.
        #[test]
        #[ignore]
        fn child_is_sent_a_sigusr1_with_no_folder() {
            use std::os::unix::process::ExitStatusExt;
            if std::env::var_os(CHILD).is_none() {
                return;
            }
            // main.rs's call, with the variable empty
            gpui::TestAppContext::single().update(|cx| crate::stills::follow(Some(""), cx));
            // SAFETY: a signal to this process, as `kill -USR1 <pid>` sends
            unsafe { libc::kill(libc::getpid(), libc::SIGUSR1) };
            std::thread::sleep(std::time::Duration::from_millis(200));
            println!("stills-test: still up");
            let sh = std::process::Command::new("/bin/sh").args(["-c", "kill -USR1 $$; echo shell-still-up"]).output().unwrap();
            println!("stills-test: shell ended by {:?} {}", sh.status.signal(), String::from_utf8_lossy(&sh.stdout).trim());
        }

        /// With no stills folder, a SIGUSR1 sent to the app is dropped and the app stays up (VEL-93); a shell it starts
        /// after has the signal's default, so its own SIGUSR1 still ends it (no SIG_IGN handed down).
        #[test]
        fn with_no_folder_a_sigusr1_leaves_the_app_up_and_its_shells_as_they_were() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "stills::native::tests::child_is_sent_a_sigusr1_with_no_folder", "--ignored", "--test-threads=1", "--nocapture"])
                .env(CHILD, "1")
                .env_remove(crate::stills::ENV)
                .stderr(std::process::Stdio::null())
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "the child ended by itself: {:?}\n{text}", out.status);
            assert!(text.contains("stills-test: still up"), "{text}");
            assert!(text.contains(&format!("stills-test: shell ended by Some({})", libc::SIGUSR1)), "{text}");
            assert!(!text.contains("shell-still-up"), "{text}");
        }

        /// CGWindowListCreateImage is still in CoreGraphics on this Mac, though the SDK no longer declares it.
        #[test]
        fn the_capture_call_is_still_in_coregraphics() {
            assert!(super::create().is_some());
        }

        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGColorSpaceCreateDeviceRGB() -> *const c_void;
            fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bits: usize, row: usize, space: *const c_void, info: u32) -> *const c_void;
            fn CGBitmapContextCreateImage(ctx: *const c_void) -> *const c_void;
            fn CGContextSetRGBFillColor(ctx: *const c_void, r: f64, g: f64, b: f64, a: f64);
            fn CGContextFillRect(ctx: *const c_void, rect: super::CGRect);
        }
        use std::ffi::c_void;

        /// An image (half red, half blue, as a window's would be) goes through ImageIO to a PNG of its size.
        #[test]
        fn an_image_is_written_as_a_png_of_its_size() {
            let path = std::env::temp_dir().join(format!("next-stills-{}.png", std::process::id()));
            let _ = std::fs::remove_file(&path);
            // SAFETY: CoreGraphics' create rule, each object released once
            unsafe {
                let space = CGColorSpaceCreateDeviceRGB();
                // kCGImageAlphaPremultipliedLast
                let ctx = CGBitmapContextCreate(std::ptr::null_mut(), 64, 40, 8, 0, space, 1);
                CGContextSetRGBFillColor(ctx, 1., 0., 0., 1.);
                CGContextFillRect(ctx, super::CGRect { x: 0., y: 0., w: 32., h: 40. });
                CGContextSetRGBFillColor(ctx, 0., 0., 1., 1.);
                CGContextFillRect(ctx, super::CGRect { x: 32., y: 0., w: 32., h: 40. });
                let image = CGBitmapContextCreateImage(ctx);
                assert!(!image.is_null());
                super::write_image(image, &path).expect("written");
                for cf in [image, ctx, space] {
                    super::CFRelease(cf);
                }
            }
            let png = std::fs::read(&path).expect("the file");
            let _ = std::fs::remove_file(&path);
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "a PNG");
            // IHDR: width and height, big-endian, after the signature and the chunk's length and type
            assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 64);
            assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 40);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext;

    #[test]
    fn the_folder_is_the_variables_unless_its_unset_or_empty() {
        assert_eq!(dir_from(None), None);
        assert_eq!(dir_from(Some("")), None);
        assert_eq!(dir_from(Some("  ")), None);
        assert_eq!(dir_from(Some("/tmp/stills")), Some(PathBuf::from("/tmp/stills")));
    }

    #[test]
    fn a_still_is_named_for_its_windows_title_and_the_time() {
        assert_eq!(window_part("Pointman Next"), "pointman-next");
        assert_eq!(window_part("Settings"), "settings");
        assert_eq!(window_part("Trace — Planning"), "trace-planning");
        assert_eq!(window_part(""), "window");
        let titles = ["Pointman Next", "Settings", "Pointman Next"].map(String::from);
        assert_eq!(
            names(&titles, 1_762_758_000_123),
            ["pointman-next-1762758000123.png", "settings-1762758000123.png", "pointman-next-2-1762758000123.png"]
        );
    }

    /// A test's windows have no NSWindow: a round has none, isn't taken, writes nothing and makes no folder.
    #[gpui::test]
    fn a_round_with_no_window_on_screen_writes_nothing(cx: &mut gpui::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("next-stills-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        cx.update(|cx| {
            next_theme::install(cx, "night");
            cx.open_window(Default::default(), |_, cx| cx.new(|_| gpui::Empty)).unwrap();
            let round = Round::now(cx);
            assert!(round.windows.is_empty());
            assert!(!round.follows(None));
            assert!(round.write(&dir).is_empty());
        });
        assert!(!dir.exists(), "no folder for no stills");
    }

    /// The main thread stamps the round when it takes the signal: now, to the ms.
    #[gpui::test]
    fn a_round_is_stamped_when_its_taken(cx: &mut gpui::TestAppContext) {
        let ms = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
        let before = ms();
        let round = cx.update(Round::now);
        assert!((before..=ms()).contains(&round.ms));
    }

    /// Rounds a frame or more apart are each taken (thread-stills.sh's 60, 90 and 150 ms); one inside the last's frame,
    /// or in its very ms (the same names), is the last's. A clock set back by more than a frame doesn't stop the stills.
    #[test]
    fn a_round_follows_the_last_unless_its_in_the_same_frame() {
        let round = |ms| Round { ms, windows: vec![("Pointman Next".into(), 7)] };
        assert!(round(1_000).follows(None));
        for later in [16, 60, 90, 150] {
            assert!(round(1_000 + later).follows(Some(1_000)), "{later} ms on");
        }
        for within in [0, 4, 15] {
            assert!(!round(1_000 + within).follows(Some(1_000)), "{within} ms on");
        }
        assert!(round(900).follows(Some(1_000)));
    }

    /// A still is written to `<name>.part`, then renamed: while it's being written there's no `.png` to copy, and after
    /// there's no `.part`. A failed one leaves neither.
    #[test]
    fn a_still_is_renamed_from_its_part_once_its_whole() {
        let dir = std::env::temp_dir().join(format!("next-stills-part-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("pointman-next-1762758000123.png");
        let part = dir.join("pointman-next-1762758000123.png.part");
        whole(&png, |p| {
            assert_eq!(p, part);
            std::fs::write(p, b"half").unwrap();
            assert!(!png.exists(), "no .png while it's written");
            std::fs::write(p, b"whole").map_err(|e| e.to_string())
        })
        .expect("written");
        assert_eq!(std::fs::read(&png).unwrap(), b"whole");
        assert!(!part.exists(), "its .part renamed");

        let failed = dir.join("settings-1762758000123.png");
        let err = whole(&failed, |p| {
            std::fs::write(p, b"half").unwrap();
            Err("ImageIO didn't write it".into())
        });
        assert_eq!(err, Err("ImageIO didn't write it".to_string()));
        assert!(!failed.exists());
        assert!(!dir.join("settings-1762758000123.png.part").exists(), "a failed one's .part removed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
