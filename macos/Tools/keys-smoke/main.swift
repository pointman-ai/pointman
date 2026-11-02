import AppKit
import AVFoundation
import CoreAudio
import CryptoKit
import GhosttyTerminal
import HTTPTypes
import Network
import OpenAPIRuntime
import PDFKit
import ServiceManagement
import SwiftUI

// A real-key smoke test of your keys on the Mac (configurate, thread 5827 [6887]; run.sh builds and runs it): the main window off screen
// (fixtures, a core that isn't there), real keyDown events posted to the app's own queue, so the local
// monitor (PanelKeys), the views' onKeyPress and the text fields take them as they would from a keyboard.
// Accessory app, never activated; its own bundle id; nothing typed reaches another app.

final class SmokeWindow: NSWindow {
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }

    /// While set, the left mouse events the window gives its views (past the app's monitors): paneldrag's (MB-645)
    var mice: [NSEvent]?
    override func sendEvent(_ event: NSEvent) {
        if mice != nil, [.leftMouseDown, .leftMouseUp].contains(event.type) { mice?.append(event) }
        super.sendEvent(event)
    }

    /// How it looks to AppKit's drawing and SwiftUI's (the glass, the traffic lights, `appearsActive`): in front, behind
    /// others, or nil for AppKit's own answer. Set only while no keys are pressed: it's what `isKeyWindow` says too.
    var looksInFront: Bool? {
        didSet {
            perform(NSSelectorFromString("_sendForcedWindowChangedKeyState"))
            for name in [NSWindow.didResignKeyNotification, NSWindow.didResignMainNotification] where looksInFront == false {
                NotificationCenter.default.post(name: name, object: self)
            }
            for name in [NSWindow.didBecomeKeyNotification, NSWindow.didBecomeMainNotification] where looksInFront != false {
                NotificationCenter.default.post(name: name, object: self)
            }
        }
    }
    private func appKit(_ name: String) -> Bool {
        let sel = NSSelectorFromString(name)
        typealias Getter = @convention(c) (NSWindow, Selector) -> Bool
        return unsafeBitCast(class_getMethodImplementation(NSWindow.self, sel), to: Getter.self)(self, sel)
    }
    /// Whether it's on screen and not covered, as a video pane asks (off at x = −9000 it never is): set, it's that, and
    /// the change is posted as AppKit posts one. nil for AppKit's own answer.
    var inSight: Bool? {
        didSet { NotificationCenter.default.post(name: NSWindow.didChangeOcclusionStateNotification, object: self) }
    }
    override var occlusionState: NSWindow.OcclusionState {
        inSight.map { $0 ? [.visible] : [] } ?? super.occlusionState
    }
    override var isKeyWindow: Bool { looksInFront ?? super.isKeyWindow }
    override var isMainWindow: Bool { looksInFront ?? super.isMainWindow }
    @objc func hasKeyAppearance() -> Bool { looksInFront ?? appKit("hasKeyAppearance") }
    @objc func hasMainAppearance() -> Bool { looksInFront ?? appKit("hasMainAppearance") }
    @objc func _hasKeyAppearance() -> Bool { looksInFront ?? appKit("_hasKeyAppearance") }
    @objc func _hasMainAppearance() -> Bool { looksInFront ?? appKit("_hasMainAppearance") }
    @objc func _hasActiveAppearance() -> Bool { looksInFront ?? appKit("_hasActiveAppearance") }
    @objc func _hasActiveAppearanceIgnoringKeyFocus() -> Bool { looksInFront ?? appKit("_hasActiveAppearanceIgnoringKeyFocus") }
}

/// The window as the window server draws it, glass and all (an app may capture its own windows without asking).
@MainActor func capture(_ window: NSWindow) -> CGImage? {
    typealias Create = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
    guard let sym = dlsym(dlopen(nil, RTLD_NOW), "CGWindowListCreateImage") else { return nil }
    // just this window, its own bounds, at its backing's resolution
    return unsafeBitCast(sym, to: Create.self)(.null, 1 << 3, UInt32(window.windowNumber), 1 | 8)?.takeRetainedValue()
}

/// The sidebar's look in `image` of `window`: its backdrop's lightness low in its empty part, and its brightest text
/// (Today to Machines), each 0 to 1.
@MainActor func sidebarLook(_ image: CGImage, _ window: NSWindow) -> (backdrop: Double, text: Double)? {
    func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
    func named(_ v: NSView, _ part: String) -> Bool { String(describing: type(of: v)).contains(part) }
    // the glass the sidebar's column is in (the toolbar's buttons are glass too)
    guard let root = window.contentView?.superview,
          let glass = all(root).first(where: { named($0, "ConcentricGlassEffectView") && all($0).contains { named($0, "SidebarStyleContext") } })
    else { return nil }
    let rep = NSBitmapImageRep(cgImage: image)
    let frame = glass.convert(glass.bounds, to: nil), scale = Double(image.width) / root.bounds.width
    func color(_ x: Double, _ y: Double) -> NSColor? {                             // window points, from the bottom
        rep.colorAt(x: Int(x * scale), y: Int((root.bounds.height - y) * scale))?.usingColorSpace(.sRGB)
    }
    func lightness(_ x: Double, _ y: Double) -> Double {
        guard let c = color(x, y) else { return 0 }
        return 0.2126 * c.redComponent + 0.7152 * c.greenComponent + 0.0722 * c.blueComponent
    }
    var text = 0.0
    for y in stride(from: frame.maxY - 95, to: frame.maxY - 250, by: -0.5) {      // under the search field
        for x in stride(from: frame.minX + 40, to: frame.minX + 140, by: 0.5) { text = max(text, lightness(x, y)) }
    }
    return (lightness(frame.midX, frame.minY + frame.height * 0.25), text)
}

/// Whether SwiftUI in the window takes it to be in front (`appearsActive`), from a view of its own beside the app's
/// content: the check waits for it to follow `looksInFront`.
@MainActor var swiftUIInFront: Bool?
struct InFrontProbe: View {
    @Environment(\.appearsActive) private var inFront
    var body: some View { Color.clear.onChange(of: inFront, initial: true) { _, now in swiftUIInFront = now } }
}

/// A stand-in for AppKit's backgrounds behind the toolbar in full screen (FullScreenToolbar hides what's named so).
final class SmokeTitlebarBackgroundView: NSView {}

/// What reached the terminal: the bytes it would send its shell (Ghostty writes them on its own thread).
final class SentBytes: @unchecked Sendable {
    private let lock = NSLock()
    private var chunks: [[UInt8]] = []
    var sent: [[UInt8]] {
        get { lock.withLock { chunks } }
        set { lock.withLock { chunks = newValue } }
    }
    func add(_ data: Data) { lock.withLock { chunks.append(Array(data)) } }
}

/// Core's stream for one terminal, as its opener sees it: the node's `opened` for term_1, a pane bigger than any panel
/// (an agent's session, 200 × 60), then nothing, and what's sent goes nowhere. A terminal that's live without a core (8f).
final class OpenedSocket: CoreSocket {
    private var said = false
    func send(_ frame: Frame) {}
    func receive() async throws -> Frame {
        if !said {
            said = true
            return TermFrame.control("term_1", .init(opened: .init(cols: 200, rows: 60)))
        }
        while true { try await Task.sleep(for: .seconds(3600)) }
    }
    func close() {}
}

/// A stream that's open and says nothing: rota's pane in the drop check, opened by its hub's own `open`.
final class QuietSocket: CoreSocket {
    func send(_ frame: Frame) {}
    func receive() async throws -> Frame {
        while true { try await Task.sleep(for: .seconds(3600)) }
    }
    func close() {}
}

/// Ends the run as a failure, never a crash: a trap in an app shows macOS's "quit unexpectedly" dialog on the
/// screen of whoever's at the Mac, who took it for Pointman (loupe, thread 5827 [6990]).
func stop(_ why: String) -> Never {
    print("FAIL", why)
    exit(1)
}

/// The main thread's pulse (a timer beating on it), for the paste checks: the longest it went without a beat, and
/// while armed, a main thread held up past `limit` is sampled to a file and the run ends there as a failure.
final class Pulse: @unchecked Sendable {
    private let lock = NSLock()
    private var last = DispatchTime.now().uptimeNanoseconds
    private var longest: UInt64 = 0
    private var armed = false
    /// `KEYS_SMOKE_STALL=2` samples a shorter stall, to see what it's in
    static let limit = Double(ProcessInfo.processInfo.environment["KEYS_SMOKE_STALL"] ?? "") ?? 30

    @MainActor func start() {
        let timer = Timer(timeInterval: 0.02, repeats: true) { [weak self] _ in self?.beat() }
        RunLoop.main.add(timer, forMode: .common)
        Thread.detachNewThread { [weak self] in
            while let self {
                Thread.sleep(forTimeInterval: 0.25)
                self.watch()
            }
        }
    }

    func arm(_ on: Bool) { lock.withLock { armed = on; last = DispatchTime.now().uptimeNanoseconds; longest = 0 } }
    var longestMs: Double { lock.withLock { Double(longest) / 1e6 } }

    private func beat() {
        lock.withLock {
            let now = DispatchTime.now().uptimeNanoseconds
            longest = max(longest, now - last)
            last = now
        }
    }

    private func watch() {
        let held = lock.withLock { armed ? Double(DispatchTime.now().uptimeNanoseconds - last) / 1e9 : 0 }
        guard held > Self.limit else { return }
        let out = NSTemporaryDirectory() + "keys-smoke-stall-\(getpid()).txt"
        let sample = Process()
        sample.executableURL = URL(fileURLWithPath: "/usr/bin/sample")
        sample.arguments = [String(getpid()), "3", "-file", out]
        try? sample.run()
        sample.waitUntilExit()
        print("FAIL the main thread held up over \(Int(Self.limit)) s; its sample: \(out)")
        exit(1)
    }
}
let pulse = Pulse()

var results: [(String, Bool, String)] = []
// a line at a time: written to a file, stdout went out in blocks, and AppKit's warnings (stderr, unbuffered) landed in the
// middle of a check's line and cut it short
setvbuf(stdout, nil, _IOLBF, 0)
/// The main window starts off screen (x -9000). Bringing a panel forward or presenting a sheet makes macOS pull it partly onto the
/// screen, and it stayed there for the rest of one run (tracefocus and refs then ran with it half on a small Mac's screen, and refs
/// found its rows at y 62 instead of 200): so it goes home (x and y) between checks, unless a sheet is on it, and says when it had to.
@MainActor var mainWindowHome: (window: NSWindow, origin: NSPoint)?
@MainActor func keepMainWindowHome() {
    guard let home = mainWindowHome, home.window.attachedSheet == nil, home.window.frame.origin != home.origin else { return }
    print("PASS frame reset: the main window was at \(NSStringFromRect(home.window.frame)) after \(results.last?.0 ?? "no check")")
    home.window.setFrameOrigin(home.origin)
}

/// Under each FAIL: whether the app was active and its main window key, and how many screens there were. A run where the posts
/// never get the keys reads the same as one with no key window, and nothing else in the log tells them apart.
@MainActor func printKeyState() {
    let main = mainWindowHome?.window
    print("INFO key state: NSApp.isActive \(NSApp.isActive), keyWindow is the main window \(main != nil && NSApp.keyWindow === main), main window isKeyWindow \(main?.isKeyWindow ?? false), screens \(NSScreen.screens.count)")
}

func check(_ what: String, _ ok: Bool, _ detail: String = "") {
    MainActor.assumeIsolated { keepMainWindowHome() }
    results.append((what, ok, detail))
    print(ok ? "PASS" : "FAIL", what, detail)
    if !ok { MainActor.assumeIsolated { printKeyState() } }
}

let codes: [String: UInt16] = [
    "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11, "q": 12, "w": 13, "e": 14,
    "r": 15, "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25, "7": 26, "-": 27,
    "8": 28, "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "l": 37, "j": 38, "'": 39, "k": 40, ";": 41,
    "\\": 42, ",": 43, "/": 44, "n": 45, "m": 46, ".": 47, "`": 50,
    "enter": 36, "escape": 53, "left": 123, "right": 124, "down": 125, "up": 126, "tab": 48, "space": 49, "delete": 51,
]
let named: [String: String] = ["enter": "\r", "escape": "\u{1b}", "left": "\u{F702}", "right": "\u{F703}", "down": "\u{F701}",
                               "up": "\u{F700}", "tab": "\t", "space": " ", "delete": "\u{7F}"]
let shifted: [String: String] = ["/": "?", ",": "<", ".": ">", "=": "+", "-": "_", "1": "!", "2": "@", "4": "$"]

/// A keyDown and keyUp as the keyboard makes them, for "ctrl+w", "shift+g", "cmd+d", "j", "enter".
func events(_ spec: String, window: NSWindow) -> [NSEvent] {
    var parts = spec.split(separator: "+").map(String.init)
    let key = parts.removeLast()
    var flags: NSEvent.ModifierFlags = []
    for m in parts {
        switch m {
        case "ctrl": flags.insert(.control)
        case "opt": flags.insert(.option)
        case "shift": flags.insert(.shift)
        case "cmd": flags.insert(.command)
        default: stop("\(m) in \(spec.debugDescription) isn't a modifier")
        }
    }
    if ["left", "right", "up", "down"].contains(key) { flags.formUnion([.function, .numericPad]) }
    guard let code = codes[key] else { stop("no key code for \(key.debugDescription) in \(spec.debugDescription)") }
    var plain = named[key] ?? key
    if flags.contains(.shift), named[key] == nil { plain = shifted[key] ?? key.uppercased() }
    var typed = plain
    if flags.contains(.control), key.count == 1, let c = key.unicodeScalars.first, c.properties.isAlphabetic {
        typed = String(UnicodeScalar(UInt8(c.value - 96)))
    }
    return [NSEvent.EventType.keyDown, .keyUp].map {
        guard let e = NSEvent.keyEvent(with: $0, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                                       windowNumber: window.windowNumber, context: nil, characters: typed,
                                       charactersIgnoringModifiers: plain, isARepeat: false, keyCode: code)
        else { stop("no key event for \(spec.debugDescription)") }
        return e
    }
}

/// a long thread opens at its newest post (`KEYS_SMOKE_ONLY=newest` runs just this)
@MainActor func newestChecks(model: AppModel, nav: Navigator, window: SmokeWindow, size: CGSize) async {
    // a full run gets here with the panels its earlier checks left: the thread was a column 102 pt wide (68 narrower), and
    // its far-from-end steps measured that. Start from one panel at the window's size, as KEYS_SMOKE_ONLY=newest does
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    window.setContentSize(size)
    await settle(0.5)
    let now = Date().timeIntervalSince1970
    let james = member(9, "james", "James Briggs", kind: "human")
    // a long thread of mixed posts opens at its newest post, and stays there when the window is resized or a post comes (James,
    // thread 1018 [8977], [9028]): as the lazy stack drew its posts, SwiftUI's bottom anchor lost its place and left
    // the thread blank, at its top or thousands of points above its newest post
    var seed: UInt64 = 1018
    func roll(_ n: Int) -> Int {
        seed = seed &* 6364136223846793005 &+ 1442695040888963407
        return Int((seed >> 33) % UInt64(n))
    }
    let words = "the thread opens on its newest post and the lazy stack estimates rows it hasn't drawn yet so it moves".split(separator: " ")
    func sentence(_ n: Int) -> String { (0..<n).map { _ in String(words[roll(words.count)]) }.joined(separator: " ") + "." }
    func mixed(_ i: Int) -> String {
        switch roll(10) {
        case 0...2: return "**Post \(i)** " + sentence(3 + roll(10))
        case 3...4: return "**Post \(i)** " + (0..<(2 + roll(4))).map { _ in sentence(8 + roll(12)) }.joined(separator: " ")
        case 5: return "**Post \(i)** " + (0..<(3 + roll(4))).map { _ in (0..<4).map { _ in sentence(10 + roll(12)) }.joined(separator: " ") }.joined(separator: "\n\n")
        case 6...7: return "**Post \(i)** \(sentence(6))\n\n```swift\n" + (0..<(6 + roll(34))).map { "    let x\($0) = y\($0) + \($0)  // \(sentence(4))" }.joined(separator: "\n") + "\n```"
        case 8: return "**Post \(i)** \(sentence(5))\n\n| name | n | note |\n|---|---|---|\n" + (0..<(3 + roll(11))).map { "| row \($0) | \(roll(999)) | \(sentence(3)) |" }.joined(separator: "\n")
        default: return "**Post \(i)** \(sentence(5))\n\n" + (0..<(3 + roll(7))).map { _ in "- " + sentence(4 + roll(12)) }.joined(separator: "\n")
        }
    }
    let long = decode(ForumThread.self, ["id": 300, "channel_id": 3, "title": "A long thread", "author": james, "created_at": now - 7200,
                                         "kind": "thread", "last_post_at": now - 60, "reply_count": 159, "unread": 0, "mentions": 0,
                                         "preview": "", "attachments": [], "attachment_count": 0])
    let longPosts = (0..<160).map { i in
        decode(Message.self, ["id": 300 + i, "channel_id": 3, "thread_id": 300, "author": i % 3 == 0 ? james : member(5, "configurate", "Configurate"),
                              "body": mixed(i), "kind": "message", "meta": [:], "created_at": now - 7200 + Double(i * 40), "deleted": false,
                              "reply_count": 0, "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []])
    }
    model.threadCache[300] = ThreadDetail(thread: long, posts: longPosts)
    @MainActor func scrolls(_ v: NSView) -> [NSScrollView] { ((v as? NSScrollView).map { [$0] } ?? []) + v.subviews.flatMap(scrolls) }
    // the thread's scroll view: the widest of those at least half the window's height, the tallest content of equals. The
    // tallest content alone measured the sidebar's list (184 pt wide, 712 tall) whenever the thread fit its view
    @MainActor func threadScroll() -> NSScrollView? {
        let height = window.contentView!.frame.height
        return scrolls(window.contentView!).filter { $0.frame.height >= height / 2 }
            .max(by: { ($0.frame.width, $0.documentView?.frame.height ?? 0) < ($1.frame.width, $1.documentView?.frame.height ?? 0) })
    }
    @MainActor func endNow() -> CGFloat {                       // how far the newest post's end is below the view
        guard let sv = threadScroll(), let doc = sv.documentView else { return .infinity }
        return doc.frame.height - sv.contentView.bounds.maxY + sv.contentInsets.bottom
    }
    @MainActor func endBelow() async -> CGFloat {              // once it's still for a second (a busy Mac lays a long thread out slowly), 10 s at most
        var last = endNow(), still = 0
        for _ in 0..<40 where still < 4 {
            await settle(0.25)
            let now = endNow()
            still = abs(now - last) < 1 ? still + 1 : 0
            last = now
        }
        return last
    }
    var ends: [(name: String, end: CGFloat, fits: Bool)] = []
    var started = DrawnRows.restarts, short = FollowStops.short, stopped = FollowStops.stops
    // where a step ends once it's still, named with what it measured (the scroll view's width and content height, and how
    // many in the window overflow), and with the stack's restarts and followsNewest's short settles and stops since the
    // last step where there were any: full runs have ended thousands of points above the end after a resize, both with
    // the anchor and without it, and with no restart. A thread that fits its view is at its end whatever happens, so
    // such a step tests nothing and fails
    func step(_ name: String) async -> (name: String, end: CGFloat, fits: Bool) {
        let end = await endBelow()
        defer { started = DrawnRows.restarts; short = FollowStops.short; stopped = FollowStops.stops }
        let sv = threadScroll()
        let doc = sv?.documentView?.frame.height ?? 0
        let fits = doc <= (sv?.frame.height ?? 0) + 1
        let overflowing = scrolls(window.contentView!).filter { ($0.documentView?.frame.height ?? 0) > $0.frame.height + 1 }.count
        var notes = ["w \(Int(sv?.frame.width ?? 0)), doc \(Int(doc)), \(overflowing) scrolls"]
        if fits { notes.append("fits its \(Int(sv?.frame.height ?? 0)) pt") }
        if nav.panels.count > 1 { notes.append("\(nav.panels.count) panels") }
        if DrawnRows.restarts != started { notes.append("\(DrawnRows.restarts - started) restarts") }
        if FollowStops.short != short { notes.append("\(FollowStops.short - short) short settles") }
        if FollowStops.stops != stopped { notes.append("stopped following") }
        return ("\(name) (\(notes.joined(separator: ", ")))", end, fits)
    }
    for open in ["opened", "again"] {
        nav.show(thread: 100)
        await settle(0.5)
        nav.show(thread: 300)
        await settle(2)
        ends.append(await step(open))
    }
    window.setContentSize(NSSize(width: size.width - 300, height: size.height))
    await settle(1.5)
    ends.append(await step("narrower"))
    window.setContentSize(size)
    await settle(1.5)
    ends.append(await step("wider"))
    model.arrived[300] = [decode(Message.self, ["id": 460, "channel_id": 3, "thread_id": 300, "author": member(5, "configurate", "Configurate"),
                                                "body": mixed(160) + "\n\n" + mixed(161), "kind": "message", "meta": [:], "created_at": now - 30,
                                                "deleted": false, "reply_count": 0, "attachments": [], "attachment_count": 0, "reactions": [],
                                                "mentions": []])]
    await settle(1.5)
    ends.append(await step("a new post"))
    check("a long thread of mixed posts opens at its newest post, twice, stays there as the window resizes, and a new post comes into view",
          ends.allSatisfy { abs($0.end) <= 4 && !$0.fits }, "points above the end: " + ends.map { "\($0.name) \(Int($0.end))" }.joined(separator: ", "))

    // VEL-17: the thread opens at its end (its scroll view's anchor for the first frame). In October that anchor left a thread
    // reopened from the cache after a change of width with no rows (9175 [9280]), and a thread of a few long posts opened at its
    // top lost its rows as it went to the end: either way checkDrawn starts the stack over, 250 ms later.
    var reopens: [(name: String, end: CGFloat, fits: Bool)] = []
    let restarts = DrawnRows.restarts
    started = restarts
    (short, stopped) = (FollowStops.short, FollowStops.stops)
    for (name, width) in [("reopened narrower", size.width - 300), ("reopened wider", size.width)] {
        nav.show(thread: 100)
        await settle(0.5)
        window.setContentSize(NSSize(width: width, height: size.height))
        await settle(1)
        nav.show(thread: 300)
        await settle(2)
        reopens.append(await step(name))
    }
    // a few posts that overflow the view, opened from the cache: in the Air's render-bench the five newest of a real thread
    // opened at their top every time, went to the end with no row drawn, and waited 250 ms for checkDrawn to start over.
    // How they're drawn depends on how tall the first posts are against the rest (the stack estimates those it hasn't drawn
    // from those it has), so four shapes: five alike, two tall ones before three short, one tall one among short ones, and the
    // bench's own (two posts with a picture, then three lines). A long post folds to 8 lines, and folded the tall ones fit the
    // view with the posts after them and tested nothing: they're opened, as Show more opens them (OpenPosts).
    func paragraphs(_ n: Int) -> String { (0..<n).map { _ in (0..<5).map { _ in sentence(14) }.joined(separator: " ") }.joined(separator: "\n\n") }
    func picture(_ i: Int, _ w: Int, _ h: Int) -> [String: Any] {     // nothing to load (no core): drawn as a placeholder its size
        let sha = String(format: "%064x", 0x17e1700 + i)
        let file: [String: Any] = ["role": "image", "name": "shot-\(i).png", "mime": "image/png", "size": 1000, "width": w, "height": h,
                                   "sha256": sha, "url": "/media/\(sha)/shot-\(i).png"]
        let asset: [String: Any] = ["id": 1700 + i, "path": "smoke/vel17-\(i).png", "title": "shot \(i)", "kind": "image",
                                    "project": ["slug": "smoke", "name": "Smoke"], "created_at": now, "updated_at": now,
                                    "version_count": 1, "open_notes": 0]
        let version: [String: Any] = ["id": 1800 + i, "asset_id": 1700 + i, "number": 1, "created_at": now, "meta": [String: Any](),
                                      "note_count": 0, "files": [file]]
        return ["asset": asset, "version": version]
    }
    // the bench's: a line and a wide picture, a line and a tall one (718 x 1038), then three lines
    let pictures: [Int: [String: Any]] = [0: picture(0, 511, 221), 1: picture(1, 718, 1038)]
    let shapes: [(id: Int, name: String, bodies: [String], open: [Int])] = [
        (302, "five long posts", (0..<5).map { _ in paragraphs(5) }, []),
        (303, "two tall posts then three short", [paragraphs(24), paragraphs(24), sentence(8), sentence(6), sentence(10)], [0, 1]),
        (304, "one tall post among short ones", [sentence(8), paragraphs(40), sentence(6), sentence(10), sentence(7)], [1]),
        (305, "two pictures then three lines", [sentence(12), sentence(12), sentence(28), sentence(8), sentence(30)], []),
        // more posts than ThreadView draws at once, so drawn lazily, as main draws every thread: named, not checked, to
        // show whether a longer thread of that shape still starts over
        (306, "lazy: two pictures then ten lines", [sentence(12), sentence(12)] + (0..<10).map { sentence(6 + $0 * 2) }, []),
    ]
    var probed: [(name: String, end: CGFloat, fits: Bool)] = []
    var checkedRestarts = 0
    for shape in shapes {
        if shape.id == 306 { checkedRestarts = DrawnRows.restarts - restarts }
        let thread = decode(ForumThread.self, ["id": shape.id, "channel_id": 3, "title": shape.name, "author": james, "created_at": now - 3600,
                                               "kind": "thread", "last_post_at": now - 120, "reply_count": shape.bodies.count - 1, "unread": 0,
                                               "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
        let posts: [Message] = shape.bodies.enumerated().map { (i: Int, body: String) -> Message in
            let author: [String: Any] = i % 2 == 0 ? james : member(5, "configurate", "Configurate")
            let at: Double = now - 3600 + Double(i * 600)
            var attached: [Any] = []
            if shape.id >= 305, let p = pictures[i] { attached = [p] }
            return decode(Message.self, ["id": shape.id * 100 + 7000 + i, "channel_id": 3, "thread_id": shape.id, "author": author,
                                         "body": "**Post \(i)** " + body, "kind": "message", "meta": [:], "created_at": at, "deleted": false,
                                         "reply_count": 0, "attachments": attached, "attachment_count": attached.count, "reactions": [],
                                         "mentions": []])
        }
        model.threadCache[shape.id] = ThreadDetail(thread: thread, posts: posts)
        for i in shape.open where !OpenPosts.shared.isOpen(posts[i].id) { OpenPosts.shared.toggle(posts[i].id) }
        for open in [shape.name, "again"] {
            nav.show(thread: 100)
            await settle(0.5)
            nav.show(thread: shape.id)
            await settle(2)
            if shape.id == 306 { probed.append(await step(open)) } else { reopens.append(await step(open)) }
        }
    }
    check("a thread opens at its newest post with its rows drawn: reopened at another width, and a few posts that overflow, the stack never started over",
          reopens.allSatisfy { abs($0.end) <= 4 && !$0.fits } && checkedRestarts == 0,
          "restarts \(checkedRestarts); points above the end: " + reopens.map { "\($0.name) \(Int($0.end))" }.joined(separator: ", ")
            + "; not checked: " + probed.map { "\($0.name) \(Int($0.end))" }.joined(separator: ", "))
}

@MainActor func settle(_ seconds: Double) async {
    let end = Date().addingTimeInterval(seconds)
    while Date() < end { try? await Task.sleep(for: .milliseconds(20)) }
}

/// Presses keys one after another, through the app's own queue (the local monitor, then the window).
@MainActor func press(_ specs: String..., window: NSWindow, gap: Double = 0.12) async {
    for spec in specs {
        for e in events(spec, window: window) { NSApp.postEvent(e, atStart: false) }
        await settle(gap)
    }
}

func member(_ id: Int, _ handle: String, _ name: String, kind: String = "agent") -> [String: Any] {
    ["id": id, "handle": handle, "name": name, "kind": kind]
}
func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) -> T {
    do { return try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json)) }
    catch { stop("a fixture \(T.self) doesn't decode: \(error)") }
}

func textView(_ window: NSWindow) -> NSTextView? { window.firstResponder as? NSTextView }

/// Today's core for the smoke (docs/dev/today.md): the rings and your todos; an input is taken and noted.
@MainActor final class SmokeToday: TodayCore {
    var inputs: [JSONValue] = []
    var page: TodayPage {
        let rings: JSONValue = .array([.object(["id": .string("rings"), "type": .string("stack"), "axis": .string("h"), "children": .array([
            .object(["id": .string("ring.needs_you"), "type": .string("ring"), "value": .number(0), "fill": .number(0), "tone": .string("bad"),
                     "title": .string("Needs you"), "detail": .string("nothing"), "link": .string("messageboard://inbox")])])])])
        let todos: JSONValue = .array([.object(["id": .string("todos"), "type": .string("checklist"), "reorder": .bool(true),
                                                "add": .object(["placeholder": .string("Add a todo")]),
                                                "items": .array([.object(["id": .string("todo_1"), "text": .string("Book the dentist"),
                                                                          "done": .bool(false)])])])])
        return TodayPage(day: TodayDay.name(.now), version: 1, sections: [TodaySection(id: "rings", title: nil, blocks: rings),
                                                                            TodaySection(id: "todos", title: "Todos", blocks: todos)])
    }
    func today(sections: [String]?, available: Bool) async throws -> TodayPage { page }
    func todayInput(section: String, block: String, input: JSONValue) async throws -> TodayAnswer {
        inputs.append(input)
        return .took(page.sections[1])
    }
}

/// How often the zoom box's host was asked its fitting size: SwiftUI's measure of an AppKit view, by Auto Layout over
/// every view in it, which for the zoom box (AppZoom) is every view of the app's.
var zoomMeasures = 0
@MainActor func countMeasures(of host: NSView) {
    let sel = #selector(getter: NSView.fittingSize)
    guard let method = class_getInstanceMethod(type(of: host), sel) else { return }
    typealias Getter = @convention(c) (NSView, Selector) -> NSSize
    let original = unsafeBitCast(method_getImplementation(method), to: Getter.self)
    let counting: @convention(block) (NSView) -> NSSize = { view in
        if view.subviews.contains(where: { $0 is ZoomBox }) { zoomMeasures += 1 }
        return original(view, sel)
    }
    method_setImplementation(method, imp_implementationWithBlock(counting))
}

/// What's copied goes to a pasteboard of the smoke's own, never the clipboard of whoever's at the Mac.
let copied = NSPasteboard(name: NSPasteboard.Name("ai.aurelio.keyssmoke.copied"))
@MainActor func copyToOwnPasteboard() {
    guard let method = class_getClassMethod(NSPasteboard.self, #selector(getter: NSPasteboard.general)) else { stop("no general pasteboard") }
    let own: @convention(block) (AnyObject) -> NSPasteboard = { _ in copied }
    method_setImplementation(method, imp_implementationWithBlock(own))
}

/// The selectable text in a view: SwiftUI's `.textSelection` text is a read-only NSTextField.
@MainActor func selectableTexts(_ view: NSView) -> [NSTextField] {
    ((view as? NSTextField).map { $0.isSelectable && !$0.isEditable ? [$0] : [] } ?? []) + view.subviews.flatMap(selectableTexts)
}

@MainActor func splitItems(_ view: NSView) -> [NSSplitView] {
    (view as? NSSplitView).map { [$0] } ?? [] + view.subviews.flatMap(splitItems)
}

// Out here, not in the run's Task below: that closure is type-checked as one expression, and these in it took the
// compiler past 25 GB (1018 [11316]).
/// Rota dropped on a page panel (James, thread 1018 [10777]: the app froze as he let Rota go on a Spacesheep page):
/// ⌘D twice, one made Rota and the other closed, then Rota picked up by its strip and let go on a half of the page,
/// a page that plays five silent sounds and moves, as his did. What it found, nil when all is well: each panel's
/// size changed at once rather than at every frame of the drop's spring (that was four times the main thread's
/// work), and the page and what WebKit draws in it fill the page's panel, zoomed in too (1018 [10915]).
@MainActor func dropOnPage(_ side: PanelDirection, zoom: Double, model: AppModel, nav: Navigator, window: NSWindow) async
    -> (wrong: String?, said: String) {
    let silence: Data = {
        var d = Data("RIFF".utf8), n = 4000
        func le<T: FixedWidthInteger>(_ v: T) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
        le(UInt32(36 + n)); d.append(Data("WAVEfmt ".utf8)); le(UInt32(16)); le(UInt16(1)); le(UInt16(1))
        le(UInt32(8000)); le(UInt32(8000)); le(UInt16(1)); le(UInt16(8)); d.append(Data("data".utf8)); le(UInt32(n))
        return d + Data(repeating: 0x80, count: n)
    }()
    // appended part by part: a `+` of literals took the type checker past 25 GB (1018 [11316])
    let sound: String = "<audio autoplay loop src=\"data:audio/wav;base64,\(silence.base64EncodedString())\"></audio>"
    var html: String = "<!doctype html><title>Drop</title><style>body{font:15px -apple-system;margin:12px}"
    html.append(".b{height:36px;margin:4px 0;border-radius:6px;background:linear-gradient(90deg,#f80,#08f);animation:s 1.2s infinite alternate}")
    html.append("@keyframes s{to{transform:translateX(60px)}}</style><h1>A page with sound</h1>")
    html.append(String(repeating: sound, count: 5))
    for i in 0..<40 { html.append("<div class=b>\(i)</div>") }
    let address = URL(string: "data:text/html;base64," + Data(html.utf8).base64EncodedString())!
    // rota's accounts pane, from a hub of the smoke's own (no core here)
    let meters: [[String: Any]] = [
        ["type": "heading", "id": "head", "level": 1, "text": "Claude accounts"],
        ["type": "meter", "id": "5h:work", "label": "5-hour", "value": 62.0, "max": 100, "tone": "good"],
        ["type": "meter", "id": "week:work", "label": "Weekly", "value": 81.0, "max": 100, "tone": "warn"],
    ]
    let rotaBlocks: JSONValue? = PaneJSON.value(meters)
    let keptHub = model.paneHubFor
    model.paneHubFor = (model.api?.token ?? "", PaneHub(connect: { QuietSocket() }, open: { r in
        PaneOpened(id: "pane_rota", extension: r.ext, machine: "mac-m4", state: "open", format: .blocks,
                   snapshot: .init(format: .blocks, title: "Claude accounts", blocks: rotaBlocks))
    }))
    defer { model.paneHubFor = keptHub }
    UserDefaults.standard.set(zoom, forKey: AppZoom.key)
    for leaf in nav.panels.tree.leaves where leaf.content != .thread(100) { nav.panels.close(leaf.id) }
    nav.show(thread: 100)
    await settle(0.4)
    nav.panels.openPage(address, from: 100)
    await settle(0.6)
    guard let page = nav.panels.tree.leaves.first(where: { $0.content?.kind == .page }), let open = nav.panels.webPage(page)
    else { return ("no page panel", "") }
    if open.page.held { open.page.loadNow() }
    await settle(1.5)
    window.makeFirstResponder(nil)
    let before = Set(nav.panels.tree.leaves.map(\.id))
    await press("cmd+d", "cmd+d", window: window)
    await settle(0.6)
    let made = nav.panels.tree.leaves.map(\.id).filter { !before.contains($0) }
    guard made.count == 2 else { return ("⌘D twice made \(made.count) panels", "") }
    let rota = made[0]
    nav.panels.set(rota, content: PanelContent(kind: .accounts))
    nav.panels.focus(made[1])
    await press("cmd+w", window: window)
    await settle(0.8)
    guard nav.panels.tree.panel(made[1]) == nil, let from = nav.panels.moving.frames[rota], let to = nav.panels.moving.frames[page.id],
          let web = open.page.web, let host = web.superview
    else { return ("⌘W left \(nav.panels.count) panels", "") }
    // the strip's drag, then let go as the strip lets go (Panels.letGo), every size the page's host takes noted
    let start = CGPoint(x: from.minX + 60, y: from.minY + 12)
    let end: CGPoint = switch side {
    case .left: CGPoint(x: to.minX + to.width * 0.2, y: to.midY)
    case .right: CGPoint(x: to.maxX - to.width * 0.2, y: to.midY)
    case .up: CGPoint(x: to.midX, y: to.minY + to.height * 0.2)
    case .down: CGPoint(x: to.midX, y: to.maxY - to.height * 0.2)
    }
    for step in 0...24 {
        let t = CGFloat(step) / 24
        nav.panels.moving.drag(rota, from: start, to: CGPoint(x: start.x + (end.x - start.x) * t, y: start.y + (end.y - start.y) * t))
        await settle(0.016)
    }
    var sizes: [NSSize] = []
    host.postsFrameChangedNotifications = true
    let sized = NotificationCenter.default.addObserver(forName: NSView.frameDidChangeNotification, object: host, queue: nil) { _ in
        MainActor.assumeIsolated { if sizes.last != host.frame.size { sizes.append(host.frame.size) } }
    }
    let landing = nav.panels.moving.landing
    pulse.arm(true)
    let cpu = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)
    nav.panels.letGo(rota)
    await settle(1.5)
    let used = Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - cpu) / 1e6, held = pulse.longestMs
    pulse.arm(false)
    NotificationCenter.default.removeObserver(sized)
    let back: PanelDirection = switch side { case .left: .right; case .right: .left; case .up: .down; case .down: .up }
    func fits(_ size: NSSize, _ room: NSSize) -> Bool { abs(size.width - room.width) <= 1 && abs(size.height - room.height) <= 1 }
    let fills: Bool = fits(web.frame.size, host.bounds.size) && web.subviews.allSatisfy { (v: NSView) -> Bool in fits(v.frame.size, web.bounds.size) }
    func area(_ size: NSSize) -> String { "\(Int(size.width))×\(Int(size.height))" }
    let views: [String] = web.subviews.map { (v: NSView) -> String in area(v.frame.size) }
    let said: String = "\(Int(zoom * 100))% \(side): the page's sizes \(sizes.map(area)), web view \(area(web.frame.size)) and its views \(views) in \(area(host.bounds.size)); main thread held \(Int(held)) ms, \(Int(used)) ms of its time"
    if landing?.side != side || nav.panels.tree.neighbour(of: rota, back) != page.id { return ("landed \(landing.map { "\($0.side)" } ?? "nowhere")", said) }
    if web.window !== window {
        let shownIn: String = web.window.map { (w: NSWindow) -> String in "\(type(of: w)) \(w.identifier?.rawValue ?? "")" } ?? "no window"
        let hostIn: String = host.window.map { (w: NSWindow) -> String in "\(type(of: w))" } ?? "none"
        var names: [String] = [], at: NSView? = web
        while let view = at { names.append("\(type(of: view))"); at = view.superview }
        let why: String = "in \(shownIn), its host's \(hostIn), held there \(web.superview === host), the page's view \(open.page.web === web), sidebar \(String(describing: nav.sidebar)), zoomed \(nav.panels.zoomed != nil); \(names.joined(separator: " < "))"
        return ("the page isn't shown (\(why))", said)
    }
    if sizes.count != 1 { return ("the page took \(sizes.count) sizes", said) }
    if !fills { return ("the page doesn't fill its panel", said) }
    return (nil, said)
}
@MainActor func dropsOnPages(model: AppModel, nav: Navigator, window: NSWindow) async {
    var wrong: [String] = [], said: [String] = []
    let drops: [(zoom: Double, side: PanelDirection)] = [(1.0, .left), (1.0, .up), (1.5, .right), (1.5, .down)]
    for (zoom, side) in drops {
        let r = await dropOnPage(side, zoom: zoom, model: model, nav: nav, window: window)
        if let w = r.wrong { wrong.append("\(Int(zoom * 100))% \(side): \(w)") }
        said.append(r.said)
    }
    UserDefaults.standard.removeObject(forKey: AppZoom.key)
    await settle(0.8)
    check("Rota dropped on a page panel, at 100% and 150%: each panel's size changes once, and the page fills its panel",
          wrong.isEmpty, (wrong + said).joined(separator: "; "))
}

/// A stand-in core for the sidebar's checks (James, thread 649 [11146]): over HTTP on a port of its own, as the app
/// asks core. You (GetMe), one project, your settings (GetConfig, and UpdateConfig applies the keys sent, in the typed
/// JSON), and a channel renamed, deleted and brought back (chanedit's routes); anything else is a 404. Each request is
/// noted as "METHOD /path", and each settings update's body kept. With a `device`, the settings say it's this device's
/// (This Mac's checks).
final class SidebarCore: @unchecked Sendable {
    private let listener: NWListener
    private let lock = NSLock()
    private var seen: [String] = []
    private var values: [String: Any] = [:]
    private var version = 1
    private var names: [Int: String] = [:]
    private var device: String?
    private var puts: [[String: Any]] = []

    var port: UInt16 { listener.port?.rawValue ?? 0 }
    var requests: [String] { lock.withLock { seen } }
    var settings: [String: Any] { lock.withLock { values } }
    /// each UpdateConfig's body, as sent
    var saves: [[String: Any]] { lock.withLock { puts } }
    func hits(_ prefix: String) -> Int { requests.filter { $0.hasPrefix(prefix) }.count }

    private init(names: [Int: String], values: [String: Any], device: String?) throws {
        listener = try NWListener(using: .loopbackTCP)
        self.names = names
        self.values = values
        self.device = device
    }

    /// `values`: your settings as it starts
    static func start(names: [Int: String], values: [String: Any] = [:], device: String? = nil) async -> SidebarCore? {
        guard let core = try? SidebarCore(names: names, values: values, device: device) else { return nil }
        core.listener.newConnectionHandler = { [core] c in
            c.start(queue: .global())
            core.read(c, Data())
        }
        let ready = AsyncStream<Bool> { go in
            core.listener.stateUpdateHandler = { state in
                switch state {
                case .ready: go.yield(true); go.finish()
                case .failed, .waiting, .cancelled: go.yield(false); go.finish()
                default: break
                }
            }
        }
        core.listener.start(queue: .global())
        for await ok in ready { return ok ? core : nil }
        return nil
    }

    func stop() { listener.cancel() }

    private func read(_ c: NWConnection, _ got: Data) {
        c.receive(minimumIncompleteLength: 1, maximumLength: 1 << 16) { [self] data, _, finished, error in
            let all = got + (data ?? Data())
            guard let head = all.range(of: Data("\r\n\r\n".utf8)) else {
                if !finished, error == nil { read(c, all) }
                return
            }
            let lines = String(decoding: all[..<head.lowerBound], as: UTF8.self).split(separator: "\r\n")
            let length = lines.first { $0.lowercased().hasPrefix("content-length:") }
                .flatMap { Int($0.dropFirst("content-length:".count).trimmingCharacters(in: .whitespaces)) } ?? 0
            let body = all[head.upperBound...]
            guard body.count >= length else {
                if !finished, error == nil { read(c, all) }
                return
            }
            let first = (lines.first ?? "").split(separator: " ")
            let method = first.first.map(String.init) ?? "", target = first.dropFirst().first.map(String.init) ?? ""
            let path = String(target.split(separator: "?").first ?? "")
            let (status, json) = answer(method, path, (try? JSONSerialization.jsonObject(with: Data(body.prefix(length)))) as? [String: Any])
            let out = json.flatMap { try? JSONSerialization.data(withJSONObject: $0) } ?? Data()
            var reply = Data(("HTTP/1.1 \(status) \(status < 300 ? "OK" : "Not Found")\r\nContent-Type: application/json\r\n"
                              + "Content-Length: \(out.count)\r\nConnection: close\r\n\r\n").utf8)
            reply.append(out)
            c.send(content: reply, completion: .contentProcessed { _ in c.cancel() })
        }
    }

    /// GetConfig's and UpdateConfig's answer: the settings, and who changed them last (james, in `linked`)
    private func config() -> [String: Any] {
        var c: [String: Any] = ["version": version, "values": values, "updatedBy": ["id": "mem_9"]]
        if let device { c["device"] = ["name": device] }          // a DeviceRef (TYPES-20)
        return ["config": c, "linked": ["members": [["id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON"]]]]
    }

    private func answer(_ method: String, _ path: String, _ body: [String: Any]?) -> (Int, Any?) {
        lock.withLock {
            seen.append("\(method) \(path)")
            let channel = path.split(separator: "/").first { $0.hasPrefix("ch_") }
                .flatMap { Int($0.dropFirst(3).prefix { $0.isNumber }) }
            switch (method, path) {
            case ("GET", TypedJSON.v1("/me")):
                return (200, TypedJSON.me)
            case ("GET", TypedJSON.path("/projects")):          // ListProjects (TYPES-11)
                return (200, ["projects": [TypedJSON.project(1, key: "MB", title: "Message Board")]])
            case ("GET", TypedJSON.v1("/me/config")):
                return (200, config())
            case ("PATCH", TypedJSON.v1("/me/config")):
                puts.append(body ?? [:])
                for (k, v) in body?["values"] as? [String: Any] ?? [:] {
                    if v is NSNull { values[k] = nil } else { values[k] = v }
                }
                version += 1
                return (200, config())
            // the typed calls (TYPES-11): UpdateChannel, DeleteChannel and RestoreChannel, as typed /v1 answers them
            case ("PATCH", _) where channel != nil && path.hasPrefix(TypedJSON.path("/channels/")):
                names[channel!] = body?["name"] as? String
                return (200, ["channel": ["id": "ch_\(channel!)", "kind": "KIND_CHANNEL", "name": names[channel!] ?? ""]])
            case ("DELETE", _) where channel != nil:
                return (200, [String: Any]())
            case ("POST", _) where channel != nil && path.hasSuffix(":restore"):
                return (200, ["channel": ["id": "ch_\(channel!)", "kind": "KIND_CHANNEL", "name": names[channel!] ?? ""]])
            default:
                return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            }
        }
    }
}

/// 13. the sidebar as you arrange it (James, thread 649 [11146]), by keys alone against a stand-in core: F folds
/// Projects and Channels (J then skips what's folded), N makes a group with the selected channel and types its name
/// in place, ⇧J ⇧K move a channel out of a group and back, M moves one in by the picker, F folds a group, R renames
/// a channel for everyone, DD asks and deletes it and U brings it back, DD takes a group away and U puts it back.
/// A window of its own: the sidebar, its own model and navigator. Its own function, out of the run's one big
/// closure, whose every await the compiler copies it for (keys-smoke's compile memory, 1018 [11376]).
@MainActor func sidebarChecks(_ model: AppModel) async {
    // every item, in the order the sidebar had before its items were a setting (9921 [12920]), for the arranging below;
    // the default and an order of your own are sidebarItemsChecks'
    let everyItem = ["today", "needs_you", "inbox", "usage", "machines", "projects", "board"]
    guard let sideCore = await SidebarCore.start(names: [3: "c3", 4: "c4", 5: "c5"], values: [SidebarLayout.itemsKey: everyItem]) else {
        stop("the sidebar's stand-in core didn't start")
    }
    let sideModel = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:\(sideCore.port)")!, token: "keys-smoke-sidebar"))
    sideModel.me = model.me
    sideModel.members = model.members
    sideModel.channels = model.channels.filter { [3, 4, 5].contains($0.id) }
    var sideConfig = AppConfig(version: 1)
    sideConfig.values[SidebarLayout.itemsKey] = .array(everyItem.map(JSONValue.string))
    sideModel.config = sideConfig
    let sideNav = Navigator()
    sideNav.sidebar = .channel(3)
    let sideWindow = SmokeWindow(contentRect: NSRect(x: -9000, y: 300, width: 900, height: 760),
                                 styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    sideWindow.identifier = NSUserInterfaceItemIdentifier("sidebar-smoke")
    sideWindow.isReleasedWhenClosed = false
    sideWindow.contentView = NSHostingView(rootView: NavigationSplitView {
        Sidebar().navigationSplitViewColumnWidth(260)
    } detail: { Color.clear }.environment(sideModel).environment(sideNav).lookScheme())
    sideWindow.orderFrontRegardless()
    sideWindow.makeKey()
    await settle(2.0)
    sideNav.sidebarFocus = true
    await settle(0.5)
    var side: SidebarLayout { sideModel.sidebarLayout }
    let projectShown = sideModel.projects.projects.map { $0.ref ?? "" }

    // Today, then down past Needs you, Inbox, Telemetry and Machines (panels' rows: they open nothing, Today stays) to
    // Projects' heading; F folds it, and J goes on to Board's heading and the first channel, nothing of Projects between
    await press("g", "g", window: sideWindow, gap: 0.2)
    let sideTop = sideNav.sidebar
    await press("j", "j", "j", "j", "j", window: sideWindow, gap: 0.2)
    let sideOnHeading = sideNav.sidebar
    await press("f", window: sideWindow, gap: 0.6)
    let projectsFolded = side.isFolded(.projects)
    await press("j", "j", window: sideWindow, gap: 0.3)
    check("F on Projects' heading folds it; J then goes to Board's heading and the first channel",
          projectShown == ["MB"] && sideTop == .today && sideOnHeading == .today && projectsFolded && sideNav.sidebar == .channel(3)
          && (sideCore.settings[SidebarLayout.foldedKey] as? [String]) == ["projects"],
          "projects \(projectShown), gg → \(String(describing: sideTop)), the heading (still \(String(describing: sideOnHeading)) open), folded \(projectsFolded), J J → \(String(describing: sideNav.sidebar)), core has \(String(describing: sideCore.settings[SidebarLayout.foldedKey]))")

    // F on a channel folds the section it's in, which still shows it (it's open); F again unfolds it
    await press("f", window: sideWindow, gap: 0.6)
    let channelsFolded = side.isFolded(.board)
    await press("f", window: sideWindow, gap: 0.6)
    check("F on a channel folds Board, F again unfolds it, the channel staying open", channelsFolded && !side.isFolded(.board)
          && sideNav.sidebar == .channel(3), "folded \(channelsFolded), then \(side.isFolded(.board)), open \(String(describing: sideNav.sidebar))")

    // N on c3: a group with c3 in it, its name in a field with the keys; "spark" and Return name it
    await press("j", window: sideWindow, gap: 0.3)                  // c3 again, from Board's heading
    await press("n", window: sideWindow, gap: 0.8)
    let sideMade = side.groups
    let sideNaming = textView(sideWindow) != nil
    await press("s", "p", "a", "r", "k", "enter", window: sideWindow, gap: 0.15)
    await settle(0.6)
    check("N makes a group with the selected channel, its name typed in place and kept with Return",
          sideMade == [SidebarLayout.Group(name: "New Group", channels: [3])] && sideNaming
          && side.groups == [SidebarLayout.Group(name: "spark", channels: [3])]
          && ((sideCore.settings[SidebarLayout.groupsKey] as? [[String: Any]])?.first?["name"] as? String) == "spark",
          "made \(sideMade), the field had the keys \(sideNaming), then \(side.groups), core has \(String(describing: sideCore.settings[SidebarLayout.groupsKey]))")

    // J to c3 in it; ⇧J moves it out to the plain list (the last group's last), ⇧K back in
    await press("j", window: sideWindow, gap: 0.3)
    let sideInGroup = sideNav.sidebar
    await press("shift+j", window: sideWindow, gap: 0.6)
    let sideOut = side.groups.first?.channels
    await press("shift+k", window: sideWindow, gap: 0.6)
    check("⇧J moves a channel out of the last group, ⇧K back into it", sideInGroup == .channel(3) && sideOut == [] && side.groups.first?.channels == [3],
          "on \(String(describing: sideInGroup)), ⇧J → \(String(describing: sideOut)), ⇧K → \(String(describing: side.groups.first?.channels))")

    // J to c4; M's sidePicker, 1 picks spark
    await press("j", window: sideWindow, gap: 0.3)
    let onC4 = sideNav.sidebar
    await press("m", window: sideWindow, gap: 0.8)
    let sidePicker = sideWindow.attachedSheet
    if let sidePicker { await press("1", window: sidePicker, gap: 0.8) }
    await settle(0.4)
    check("M opens Move to Group, and 1 moves the channel into the first group", onC4 == .channel(4) && sidePicker != nil
          && sideWindow.attachedSheet == nil && side.groups.first?.channels == [3, 4],
          "on \(String(describing: onC4)), picker \(sidePicker != nil), closed \(sideWindow.attachedSheet == nil), spark \(String(describing: side.groups.first?.channels))")

    // F on c4 folds spark (c4, open, still shows); F again on its heading unfolds it
    sideWindow.makeKey()
    sideNav.sidebarFocus = true
    await settle(0.4)
    await press("f", window: sideWindow, gap: 0.6)
    let groupFolded = side.groups.first?.folded
    await press("f", window: sideWindow, gap: 0.6)
    check("F on a channel in a group folds the group, and on its heading unfolds it", groupFolded == true && side.groups.first?.folded == false,
          "folded \(String(describing: groupFolded)), then \(String(describing: side.groups.first?.folded))")

    // J J J from the heading: c3, c4, c5; R renames c5 in place, for everyone
    await press("j", "j", "j", window: sideWindow, gap: 0.3)
    let onC5 = sideNav.sidebar
    await press("r", window: sideWindow, gap: 0.8)
    let sideRenaming = textView(sideWindow)?.string
    await press("f", "i", "v", "e", "enter", window: sideWindow, gap: 0.15)
    await settle(0.8)
    let sideRenamed = sideModel.channels.first { $0.id == 5 }?.name
    check("R renames a channel in place, its name selected so typing replaces it: core's PATCH, and the sidebar has the new name", onC5 == .channel(5) && sideRenaming == "c5"
          && sideCore.hits("PATCH \(TypedJSON.path("/channels/ch_5"))") == 1 && sideRenamed == "five",
          "on \(String(describing: onC5)), the field said \(String(describing: sideRenaming)), PATCHes \(sideCore.hits("PATCH")), now \(String(describing: sideRenamed))")

    // DD asks; Return deletes: core's DELETE, c5 gone, c4 open; U brings it back
    sideNav.sidebarFocus = true
    await settle(0.3)
    await press("d", "d", window: sideWindow, gap: 0.15)
    await settle(0.6)
    let sideAsked = sideWindow.attachedSheet
    if let sideAsked { await press("enter", window: sideAsked, gap: 1.0) }
    await settle(0.6)
    let sideDeleted = !sideModel.channels.contains { $0.id == 5 }
    let sideAfter = sideNav.sidebar
    sideWindow.makeKey()
    sideNav.sidebarFocus = true
    await settle(0.4)
    await press("u", window: sideWindow, gap: 1.0)
    check("DD asks before deleting a channel; Return deletes it (the one beside it opens) and U brings it back",
          sideAsked != nil && sideCore.hits("DELETE \(TypedJSON.path("/channels/ch_5"))") == 1 && sideDeleted && sideAfter == .channel(4)
          && sideCore.hits("POST \(TypedJSON.path("/channels/ch_5:restore"))") == 1 && sideModel.channels.contains { $0.id == 5 },
          "asked \(sideAsked != nil), DELETEs \(sideCore.hits("DELETE")), gone \(sideDeleted), open \(String(describing: sideAfter)), restores \(sideCore.hits("POST")), back \(sideModel.channels.contains { $0.id == 5 })")

    // K K from c4 to spark's heading (c3, then the heading); DD takes the group away, U puts it back
    await press("k", "k", window: sideWindow, gap: 0.3)
    await press("d", "d", window: sideWindow, gap: 0.15)
    await settle(0.6)
    let groupsGone = side.groups.isEmpty && sideWindow.attachedSheet == nil
    await press("u", window: sideWindow, gap: 0.8)
    check("DD on a group's heading takes the group away at once, its channels back in the list; U puts it back",
          groupsGone && side.groups == [SidebarLayout.Group(name: "spark", channels: [3, 4])],
          "gone \(groupsGone), then \(side.groups)")
    await sidebarItemsChecks(sideModel, sideNav, sideWindow, sideCore)
    sideWindow.orderOut(nil)
    sideCore.stop()

}

/// 13b. the sidebar's items (app.sidebar.items; James, thread 9921 [12920], [12928]), in sidebarChecks' window with its
/// group spark (c3, c4) and Projects folded: by default Today, Needs you, Extensions, Pinned, Workflows and Board, nothing else; Board folds
/// with its groups, channels and direct messages; an order of your own reorders and leaves the rest out. J walks the
/// rows as drawn (a heading takes the keys and leaves what's open), and the sidebar's table has as many rows.
@MainActor func sidebarItemsChecks(_ model: AppModel, _ nav: Navigator, _ window: NSWindow, _ core: SidebarCore) async {
    model.channels.append(decode(Channel.self, ["id": 6, "kind": "dm", "title": "Configurate", "created_at": 0, "unread": 0,
                                                "last_read": 0, "mentions": 0, "members": [member(5, "configurate", "Configurate")]]))
    func name(_ item: SidebarItem?) -> String {
        switch item {
        case .channel(let id)?: "c\(id)"
        case let item?: "\(item)"
        case nil: "nil"
        }
    }
    /// the sidebar's rows as its table has them (the subheading too)
    func tableRows() -> Int {
        func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
        return all(window.contentView!).compactMap { $0 as? NSTableView }.first.map(\.numberOfRows) ?? -1
    }
    /// the row the sidebar's table shows picked
    func picked() -> Int {
        func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
        return all(window.contentView!).compactMap { $0 as? NSTableView }.first.map(\.selectedRow) ?? -2
    }
    /// gg, then J `steps` times: what's open after each and the row picked (a heading and a panel's row, Needs you or
    /// Extensions, leave what's open as it was)
    func walk(_ steps: Int) async -> [String] {
        nav.sidebarFocus = true
        await settle(0.3)
        await press("g", "g", window: window, gap: 0.2)
        var out = ["\(name(nav.sidebar))@\(picked())"]
        for _ in 0..<steps {
            await press("j", window: window, gap: 0.25)
            out.append("\(name(nav.sidebar))@\(picked())")
        }
        return out
    }
    func items(_ list: [String]?) async {
        _ = await model.setConfig { _ in [SidebarLayout.itemsKey: list.map { .array($0.map(JSONValue.string)) } ?? .null] }
        await settle(0.8)
    }

    // none set: Today, Needs you, Extensions, Pinned (MB-624), Workflows (FLOW-6), then Board's heading, spark's, its c3 c4,
    // c5, the subheading (no stop) and the DM; J on Needs you, Extensions, Pinned and Workflows opens no panel
    await items(nil)
    let panelsBefore = nav.panels.count
    let byDefault = await walk(11)
    let defaultRows = tableRows()
    check("by default the sidebar shows Today, Needs you, Extensions, Pinned, Workflows and Board, without Inbox, Telemetry, Machines or Projects; J opens no panel",
          byDefault == ["today@0", "today@1", "today@2", "today@3", "today@4", "today@5", "today@6", "c3@7", "c4@8", "c5@9", "c6@11", "c6@11"]
          && defaultRows == 12 && SidebarLayout(model.config).shown == SidebarLayout.defaultItems && nav.panels.count == panelsBefore,
          "gg then J: \(byDefault), \(defaultRows) rows, shown \(SidebarLayout(model.config).shown), panels \(panelsBefore) → \(nav.panels.count)")

    // Board's heading (gg, then J five times): F folds it, groups, channels and DMs and all, and F unfolds it
    _ = await walk(5)
    await press("f", window: window, gap: 0.8)
    let boardFolded = model.sidebarLayout.isFolded(.board), foldedRows = tableRows()
    await press("shift+g", window: window, gap: 0.3)
    let lastFolded = name(nav.sidebar)
    await press("f", window: window, gap: 0.8)
    let unfoldedRows = tableRows()
    check("Board folds to its heading alone (its groups, channels and direct messages under it), and unfolds",
          boardFolded && foldedRows == 6 && lastFolded == "today" && !model.sidebarLayout.isFolded(.board) && unfoldedRows == 12
          && (core.settings[SidebarLayout.foldedKey] as? [String]).map { !$0.contains("board") } == true,
          "folded \(boardFolded), \(foldedRows) rows, G → \(lastFolded), then \(unfoldedRows) rows, core has \(String(describing: core.settings[SidebarLayout.foldedKey]))")

    // your own order: Machines, Board, Today, Projects (folded), and nothing else (Today open from the fold's walk)
    await items(["machines", "board", "today", "projects"])
    let ownOrder = await walk(9)
    let ownRows = tableRows()
    check("app.sidebar.items reorders the sidebar and leaves out what it doesn't list",
          ownOrder == ["today@0", "today@1", "today@2", "c3@3", "c4@4", "c5@5", "c6@7", "today@8", "today@9", "today@9"] && ownRows == 10
          && (core.settings[SidebarLayout.itemsKey] as? [String]) == ["machines", "board", "today", "projects"],
          "gg then J: \(ownOrder), \(ownRows) rows, core has \(String(describing: core.settings[SidebarLayout.itemsKey]))")
    await items(nil)
}

Keychain.inMemory()                        // never the login Keychain: macOS asks James for each item a new build reads

/// How many scrolls each scroll view was handed (countScrolls): a SwiftUI ScrollView doesn't move for one made up in
/// a window off screen, even handed it directly (an AppKit one does), so the media checks see that a scroll reached the
/// page or the thread rather than how far it went.
var scrollsTo: [ObjectIdentifier: Int] = [:]
@MainActor func countScrolls() {
    let sel = #selector(NSScrollView.scrollWheel(with:))
    guard let method = class_getInstanceMethod(NSScrollView.self, sel) else { stop("no NSScrollView.scrollWheel") }
    typealias Wheel = @convention(c) (NSScrollView, Selector, NSEvent) -> Void
    let original = unsafeBitCast(method_getImplementation(method), to: Wheel.self)
    let counting: @convention(block) (NSScrollView, NSEvent) -> Void = { view, event in
        scrollsTo[ObjectIdentifier(view), default: 0] += 1
        original(view, sel, event)
    }
    method_setImplementation(method, imp_implementationWithBlock(counting))
}

/// a scroll over a file's media zooms it at the pointer (James, thread 649 [11158]: "I should be able to scroll in
/// and out when hovered over an image or other media"): over an image in the file viewer (its "1 of 2" pager, as he
/// has it) the spot under the pointer stays there and the rest grows, at 100%, 150% and 75% app zoom; a double-click
/// and ⌘0 fit it again and ⌘+ steps it, the app's own zoom untouched; at fit a scroll the zoom-out way scrolls the page
/// to the notes, and one that starts with the page scrolled goes on scrolling it; a video's frame zooms the same way; a
/// PDF scrolls, and ⌘-scroll zooms it at the pointer; and over a thread's inline image a scroll still scrolls the
/// thread. Real scroll events through the app's queue (a trackpad's phases or a wheel's clicks), the files the
/// smoke's own (an image in its own cache, a video in its own offline folder), removed after.
@MainActor func mediaZoomChecks(model: AppModel, nav: Navigator, window: NSWindow) async {
    countScrolls()
    let now = Date().timeIntervalSince1970
    let james = member(9, "james", "James Briggs", kind: "human")
    let filler = "the file viewer zooms where the pointer is and the thread scrolls as it did before".split(separator: " ")
    func sentence(_ n: Int) -> String {
        let words = (0..<n).map { String(filler[$0 % filler.count]) }.joined(separator: " ")
        return "\(words)."
    }
    @MainActor func views(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(views) }
    func eventField(_ n: UInt32) -> CGEventField {
        guard let f = CGEventField(rawValue: n) else { stop("no event field \(n)") }
        return f
    }
    /// A scroll at `p` (window points, from the bottom) in `w`, as the window server gives one: in lines (a wheel's
    /// clicks) or points (a trackpad's, with its phase: 1 began, 2 changed, 4 ended).
    @MainActor func scrollAt(_ w: NSWindow, _ p: NSPoint, dy: Int32, dx: Int32 = 0, lines: Bool = false, command: Bool = false,
                             phase: Int64 = 0) {
        guard let cg = CGEvent(scrollWheelEvent2Source: nil, units: lines ? .line : .pixel, wheelCount: 2, wheel1: dy, wheel2: dx,
                               wheel3: 0) else { stop("no scroll event") }
        let screen = w.convertPoint(toScreen: p)
        cg.location = CGPoint(x: screen.x, y: (NSScreen.screens.first?.frame.maxY ?? 0) - screen.y)
        if command { cg.flags = .maskCommand }
        cg.timestamp = CGEventTimestamp(ProcessInfo.processInfo.systemUptime * 1e9)     // 0 unless set: no pauses between clicks
        cg.setIntegerValueField(.scrollWheelEventScrollPhase, value: phase)
        cg.setIntegerValueField(.scrollWheelEventIsContinuous, value: lines ? 0 : 1)
        // the window it's in and its place there, as the window server sets them (CGEvent has no public field for either)
        cg.setIntegerValueField(eventField(51), value: Int64(w.windowNumber))
        cg.setIntegerValueField(eventField(146), value: 1)
        guard let e = NSEvent(cgEvent: cg), e.window === w, abs(e.locationInWindow.x - p.x) < 1, abs(e.locationInWindow.y - p.y) < 1
        else { stop("a scroll event that isn't where it was put") }
        NSApp.postEvent(e, atStart: false)
    }
    /// A wheel turned `clicks` clicks, up the page (zooms in) for more than 0.
    @MainActor func wheel(_ w: NSWindow, _ p: NSPoint, _ clicks: Int, command: Bool = false) async {
        for _ in 0..<abs(clicks) {
            scrollAt(w, p, dy: clicks > 0 ? 3 : -3, lines: true, command: command)
            await settle(0.06)
        }
        await settle(0.8)
    }
    /// Two fingers on the trackpad: its start, `steps` moves of `dy` points (down the trackpad for more than 0), its end.
    @MainActor func swipe(_ w: NSWindow, _ p: NSPoint, dy: Int32, steps: Int = 6) async {
        scrollAt(w, p, dy: 0, phase: 1)
        for _ in 0..<steps { scrollAt(w, p, dy: dy, phase: 2) }
        scrollAt(w, p, dy: 0, phase: 4)
        await settle(0.8)
    }
    /// The colour at `p` (window points, from the bottom) in a capture of `w`, 0…255 each.
    @MainActor func colour(_ image: CGImage?, _ w: NSWindow, _ p: NSPoint) -> [Double] {
        guard let image else { return [-999, -999, -999] }
        let scale = Double(image.width) / w.frame.width
        guard let c = NSBitmapImageRep(cgImage: image).colorAt(x: Int(p.x * scale), y: Int((w.frame.height - p.y) * scale))?
            .usingColorSpace(.sRGB) else { return [-999, -999, -999] }
        return [c.redComponent, c.greenComponent, c.blueComponent].map { ($0 * 255).rounded() }
    }
    func apart(_ a: [Double], _ b: [Double]) -> Double { zip(a, b).map { abs($0 - $1) }.max() ?? 999 }
    /// A capture once what's at `points` has stopped changing (a picture still loading, a zoom still laying out), 5 s at most.
    @MainActor func steady(_ w: NSWindow, _ points: [NSPoint]) async -> CGImage? {
        var last = capture(w)
        for _ in 0..<20 {
            await settle(0.25)
            let now = capture(w)
            if points.allSatisfy({ apart(colour(last, w, $0), colour(now, w, $0)) <= 1 }) { return now }
            last = now
        }
        return last
    }
    /// `KEYS_SMOKE_SHOTS=<folder>` keeps the media checks' captures there as PNGs, for a person to see.
    func keep(_ image: CGImage?, _ name: String) {
        guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let image else { return }
        _ = png(image, to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
    }
    @MainActor func click(_ w: NSWindow, _ p: NSPoint, _ clicks: Int) async {
        for n in 1...clicks {
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                guard let e = NSEvent.mouseEvent(with: type, location: p, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                 windowNumber: w.windowNumber, context: nil, eventNumber: 0, clickCount: n,
                                                 pressure: type == .leftMouseUp ? 0 : 1) else { stop("no mouse event") }
                NSApp.postEvent(e, atStart: false)
            }
            await settle(0.08)
        }
        await settle(0.8)
    }
    /// The gradient with a grid every 100 pixels (off the 30% and 45% columns and the middle row the checks sample) and
    /// a title: what the stills show.
    func gridded(_ width: Int, _ height: Int) -> CGImage? {
        guard let art = gradient(width, height),
              let ctx = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                                  space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { return nil }
        ctx.draw(art, in: CGRect(x: 0, y: 0, width: width, height: height))
        ctx.setFillColor(CGColor(srgbRed: 0.1, green: 0.1, blue: 0.15, alpha: 0.6))
        for x in stride(from: 50, to: width, by: 100) { ctx.fill(CGRect(x: x - 1, y: 0, width: 2, height: height)) }
        for y in stride(from: 50, to: height, by: 100) { ctx.fill(CGRect(x: 0, y: y - 1, width: width, height: 2)) }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: false)
        NSAttributedString(string: "Scroll to zoom", attributes: [.font: NSFont.systemFont(ofSize: 64, weight: .bold),
                                                                  .foregroundColor: NSColor.white])
            .draw(at: NSPoint(x: 70, y: CGFloat(height) - 140))
        NSGraphicsContext.restoreGraphicsState()
        return ctx.makeImage()
    }
    /// A picture whose every spot has a colour of its own: red across, green down.
    func gradient(_ width: Int, _ height: Int, blue: UInt8 = 128) -> CGImage? {
        guard let ctx = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                                  space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue),
              let data = ctx.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
        for y in 0..<height { for x in 0..<width {
            let o = (y * width + x) * 4
            data[o] = UInt8(x * 255 / max(1, width - 1)); data[o + 1] = UInt8(y * 255 / max(1, height - 1)); data[o + 2] = blue; data[o + 3] = 255
        } }
        return ctx.makeImage()
    }
    /// One colour all over (a thread's inline image, found on screen by it).
    func solid(_ width: Int, _ height: Int, _ rgb: [CGFloat]) -> CGImage? {
        guard let ctx = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                                  space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { return nil }
        ctx.setFillColor(CGColor(srgbRed: rgb[0], green: rgb[1], blue: rgb[2], alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))
        return ctx.makeImage()
    }
    func png(_ image: CGImage?, to url: URL) -> Bool {
        guard let image, let dest = CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil) else { return false }
        CGImageDestinationAddImage(dest, image, nil)
        return CGImageDestinationFinalize(dest)
    }
    /// A second of the gradient as an H.264 video.
    @MainActor func video(to url: URL, _ width: Int, _ height: Int) async -> Bool {
        try? FileManager.default.removeItem(at: url)
        guard let writer = try? AVAssetWriter(outputURL: url, fileType: .mp4) else { return false }
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [AVVideoCodecKey: AVVideoCodecType.h264,
                                                                            AVVideoWidthKey: width, AVVideoHeightKey: height])
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA, kCVPixelBufferWidthKey as String: width,
            kCVPixelBufferHeightKey as String: height])
        writer.add(input)
        guard writer.startWriting() else { return false }
        writer.startSession(atSourceTime: .zero)
        for i in 0..<30 {
            for _ in 0..<200 where !input.isReadyForMoreMediaData { await settle(0.01) }
            var buffer: CVPixelBuffer?
            guard let pool = adaptor.pixelBufferPool, CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer) == kCVReturnSuccess,
                  let buffer else { return false }
            CVPixelBufferLockBaseAddress(buffer, [])
            if let base = CVPixelBufferGetBaseAddress(buffer)?.assumingMemoryBound(to: UInt8.self) {
                let row = CVPixelBufferGetBytesPerRow(buffer)
                for y in 0..<height { for x in 0..<width {
                    let o = y * row + x * 4
                    base[o] = 128; base[o + 1] = UInt8(y * 255 / (height - 1)); base[o + 2] = UInt8(x * 255 / (width - 1)); base[o + 3] = 255
                } }
            }
            CVPixelBufferUnlockBaseAddress(buffer, [])
            adaptor.append(buffer, withPresentationTime: CMTime(value: Int64(i), timescale: 30))
        }
        input.markAsFinished()
        await writer.finishWriting()
        return writer.status == .completed
    }

    let pid = getpid()
    func fileJSON(_ role: String, _ name: String, _ sha: String, _ w: Int, _ h: Int, _ mime: String, duration: Double? = nil) -> [String: Any] {
        var f: [String: Any] = ["role": role, "name": name, "mime": mime, "size": 4096, "width": w, "height": h, "sha256": sha, "url": "/media/\(sha)"]
        if let duration { f["duration"] = duration }
        return f
    }
    func assetJSON(_ id: Int, _ kind: String, _ title: String, _ file: [String: Any]) -> [String: Any] {
        let version: [String: Any] = ["id": id * 10 + 1, "asset_id": id, "number": 1, "created_at": now - 60, "meta": [:], "note_count": 0,
                                      "files": [file]]
        return ["id": id, "path": "board/\(file["name"] ?? "")", "title": title, "kind": kind, "project": ["slug": "board", "name": "Board"],
                "created_at": now - 60, "updated_at": now - 60, "version_count": 1, "open_notes": 0, "latest": version, "versions": [version],
                "notes": []]
    }
    let imageSha = "keys-smoke-zoom-image-\(pid)", inlineSha = "keys-smoke-zoom-inline-\(pid)", videoSha = "keys-smoke-zoom-video-\(pid)"
    let imageFile = MediaCache.shared.imageDir.appendingPathComponent(imageSha)
    let inlineFile = MediaCache.shared.imageDir.appendingPathComponent(inlineSha)
    let imageAsset = assetJSON(90, "image", "Gradient", fileJSON("image", "gradient.png", imageSha, 1600, 800, "image/png"))
    let inlineAsset = assetJSON(92, "image", "Magenta", fileJSON("image", "magenta.png", inlineSha, 800, 400, "image/png"))
    let videoRef = fileJSON("video", "gradient.mp4", videoSha, 640, 360, "video/mp4", duration: 1)
    let videoAsset = assetJSON(91, "video", "Gradient video", videoRef)
    let videoFile = MediaCache.shared.offlineURL(for: decode(FileRef.self, videoRef))
    let imageMade = png(gridded(1600, 800), to: imageFile), inlineMade = png(solid(800, 400, [1, 0, 1]), to: inlineFile)
    let videoMade = await video(to: videoFile, 640, 360)
    let seeded = imageMade && inlineMade && videoMade
    check("the media checks' files: an image in the smoke's own cache, a video in its own offline folder", seeded,
          "\(imageFile.path), \(videoFile.path)")
    let mediaThread = decode(ForumThread.self, ["id": 107, "channel_id": 3, "title": "Media", "author": james, "created_at": now - 7200,
                                                "kind": "thread", "last_post_at": now - 30, "reply_count": 40, "unread": 0, "mentions": 0,
                                                "preview": "", "attachments": [], "attachment_count": 0])
    let inlineVersion: Any = (inlineAsset["versions"] as? [Any])?.first ?? [:]
    let inlineAttachment: [String: Any] = ["asset": inlineAsset, "version": inlineVersion]
    var mediaPosts: [Message] = []
    for i in 0..<40 {
        let pictured = i == 39                     // the newest, which a thread opens on, even in a small panel
        let words: String = sentence(20)
        let body: String = pictured ? "the picture" : "**Post \(i)** \(words)"
        let attachments: [Any] = pictured ? [inlineAttachment] : []
        var json: [String: Any] = ["id": 1070 + i, "channel_id": 3, "thread_id": 107, "author": james, "body": body, "kind": "message"]
        json["meta"] = [String: Any]()
        json["created_at"] = now - 7200 + Double(i * 60)
        json["deleted"] = false
        json["reply_count"] = 0
        json["attachments"] = attachments
        json["attachment_count"] = attachments.count
        json["reactions"] = [Any]()
        json["mentions"] = [Any]()
        mediaPosts.append(decode(Message.self, json))
    }
    model.threadCache[107] = ThreadDetail(thread: mediaThread, posts: mediaPosts)
    let pagerMedia = [imageAsset, videoAsset].map { a in
        ThreadMedia(messageId: 1070, asset: decode(Asset.self, a), version: decode(Asset.self, a).latest, timecode: nil)
    }
    @MainActor func openFile(_ asset: Int, seek: Double? = nil) async {
        nav.show(thread: 107)
        model.threadMedia[107] = pagerMedia
        window.makeFirstResponder(nil)
        await settle(0.6)
        nav.open(.asset(asset, seek: seek, version: asset * 10 + 1, thread: 107))
        await settle(2)
    }
    @MainActor func imageViewer() -> MediaCatcher.CatcherView? { views(window.contentView!).lazy.compactMap { $0 as? MediaCatcher.CatcherView }.first }

    func hasPicture(_ layer: CALayer?) -> Bool {
        guard let layer else { return false }
        if layer is AVPlayerLayer { return true }
        for sub in layer.sublayers ?? [] where hasPicture(sub) { return true }
        return false
    }
    @MainActor func kindName(_ id: UUID?) -> String {
        guard let id, let panel = nav.panels.tree.panel(id) else { return "none" }
        guard let content = panel.content else { return "empty" }
        return String(describing: content.kind)
    }
    @MainActor func typeName(_ view: NSView?) -> String { view.map { String(describing: type(of: $0)) } ?? "nil" }
    /// What a scroll or a press at `p` meets, for a failure to say: the panels (the focused and zoomed ones too), the
    /// viewer's place and how much of it shows (a video's page scroll and picture layer: without either it passes a scroll
    /// on), the media views there, where a click goes as the app has it, AppKit's own hit test there, and the panel the
    /// press focuses.
    @MainActor func metAt(_ viewer: NSView, _ p: NSPoint) -> String {
        func fmt(_ r: CGRect) -> String { "\(Int(r.minX)),\(Int(r.minY)) \(Int(r.width))×\(Int(r.height))" }
        let room: CGSize = nav.panels.room
        let frames: [UUID: CGRect] = nav.panels.tree.frames(in: CGRect(origin: .zero, size: room), gap: PanelsView.gap)
        var laid: [String] = []
        for leaf in nav.panels.tree.leaves {
            let place: String = frames[leaf.id].map(fmt) ?? "?"
            laid.append("\(kindName(leaf.id)) \(place)")
        }
        var at: [String] = []
        for v in views(window.contentView!) where v is ZoomingPlayerView || v is MediaCatcher.CatcherView {
            if !v.isHiddenOrHasHiddenAncestor && v.convert(v.bounds, to: nil).contains(p) {
                let showing: Bool = v.visibleRect.contains(v.convert(p, from: nil))
                at.append("\(typeName(v)) \(showing ? "showing" : "hidden") there")
            }
        }
        let pressed: UUID? = PanelKeys.panel(at: p, in: window)
        var under = ""
        if let id = pressed, let f = PanelKeys.frames[id], let inPanels = PanelKeys.point(p, in: window) {
            under = ", \(Int(inPanels.y - f.minY)) points under its top"
        }
        var parts: [String] = [
            "window \(Int(window.frame.width))×\(Int(window.frame.height)), panels in \(Int(room.width))×\(Int(room.height)): \(laid.joined(separator: ", ")); focused \(kindName(nav.panels.focused)), zoomed \(kindName(nav.panels.zoomed))",
            "viewer \(fmt(viewer.convert(viewer.bounds, to: nil))) in the window, \(fmt(viewer.visibleRect)) of it showing",
        ]
        if let video = viewer as? ZoomingPlayerView {
            parts.append("page scrolled \(video.pageScrolled), picture layer \(hasPicture(video.layer)), keys here \(video.keysHere)")
        }
        parts.append("at the pointer \(at.isEmpty ? "no media view" : at.joined(separator: ", ")), a click goes to \(typeName(ZoomedClicks.target(at: p, in: window))), AppKit's hit test \(typeName(window.contentView?.superview?.hitTest(p)))")
        parts.append("a press there focuses \(kindName(pressed))\(under)")
        return parts.joined(separator: "; ")
    }

    // the image: a wheel's clicks zoom in at the pointer, 30% across and halfway down, where the image runs edge to edge
    // across the viewer, so no edge holds it; a spot 15% further across moves away
    await openFile(90)
    var imageZooms: [String] = []
    for z in [1.0, 1.5, 0.75] {
        UserDefaults.standard.set(z, forKey: AppZoom.key)
        await settle(1.5)
        guard let viewer = imageViewer() else { imageZooms.append("at \(Int(z * 100))% no image viewer"); continue }
        let r = viewer.convert(viewer.bounds, to: nil)
        let p = NSPoint(x: r.minX + r.width * 0.3, y: r.midY), q = NSPoint(x: r.minX + r.width * 0.45, y: r.midY)
        let fitted = await steady(window, [p, q]), pageScroll = viewer.enclosingScrollView.map(ObjectIdentifier.init)
        let handed = pageScroll.map { scrollsTo[$0, default: 0] } ?? 0
        let met = metAt(viewer, p)
        await wheel(window, p, 4)
        let zoomed = capture(window), leaked = (pageScroll.map { scrollsTo[$0, default: 0] } ?? 0) - handed
        let zoomedAt = "zoomed in, a click there goes to \(typeName(ZoomedClicks.target(at: p, in: window)))"
        // the double-click's presses and releases as the app's event monitors get them: AppKit sends a held-back press
        // again at the place ZoomedClicks moved it to (`moved`), which can lie over another panel
        var presses: [String] = []
        let watcher = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .leftMouseUp]) { e in
            let at = e.locationInWindow
            presses.append("\(e.type == .leftMouseDown ? "down" : "up") \(e.clickCount) at \(Int(at.x)),\(Int(at.y))\(ZoomedClicks.isMoved(e) ? " moved" : "") over \(kindName(PanelKeys.panel(at: at, in: window))), keys in \(kindName(nav.panels.focused))")
            return e
        }
        await click(window, p, 2)
        if let watcher { NSEvent.removeMonitor(watcher) }
        let refitted = await steady(window, [p, q])
        keep(fitted, "image-\(Int(z * 100))-1-fit")
        keep(zoomed, "image-\(Int(z * 100))-2-scrolled-in")
        keep(refitted, "image-\(Int(z * 100))-3-double-clicked")
        let held = apart(colour(fitted, window, p), colour(zoomed, window, p))
        let grew = apart(colour(fitted, window, q), colour(zoomed, window, q))
        let back = apart(colour(fitted, window, q), colour(refitted, window, q))
        if !(held <= 6 && grew >= 15 && back <= 6 && leaked == 0 && pageScroll != nil) {
            let (p0, p1, q0, q1, q2) = (colour(fitted, window, p), colour(zoomed, window, p), colour(fitted, window, q),
                                        colour(zoomed, window, q), colour(refitted, window, q))
            imageZooms.append("at \(Int(z * 100))%: under the pointer \(p0) → \(p1), beside it \(q0) → \(q1), double-clicked \(q2), the page handed \(leaked) of the zoom's scrolls; \(met); \(zoomedAt); the double-click: \(presses.joined(separator: ", ")); after it the focused panel is \(kindName(nav.panels.focused))")
        }
    }
    UserDefaults.standard.removeObject(forKey: AppZoom.key)
    await settle(1)
    check("a scroll over a file's image zooms it at the pointer (the page under it doesn't scroll), at 100%, 150% and 75% app zoom, and a double-click fits it again",
          imageZooms.isEmpty, imageZooms.joined(separator: "; "))

    // ⌘+ and ⌘0 are the image's while its file has the focus, and leave the app at 100%
    if let viewer = imageViewer() {
        let r = viewer.convert(viewer.bounds, to: nil)
        let q = NSPoint(x: r.minX + r.width * 0.1, y: r.midY)
        let fitted = capture(window)
        await press("cmd+=", window: window)
        await settle(0.8)
        let stepped = capture(window)
        await press("cmd+0", window: window)
        await settle(0.8)
        let refitted = capture(window)
        let (q0, q1, q2) = (colour(fitted, window, q), colour(stepped, window, q), colour(refitted, window, q))
        let responder = window.firstResponder.map { String(describing: type(of: $0)) } ?? "nil"
        let stepOK = apart(q0, q1) >= 15 && apart(q0, q2) <= 6 && AppZoom.current == 1
        check("⌘+ zooms the file's image and ⌘0 fits it, the app's zoom untouched", stepOK,
              "\(q0) → ⌘+ \(q1) → ⌘0 \(q2), app \(AppZoom.current), first responder \(responder), keys here \(viewer.keysHere)")
    } else {
        check("⌘+ zooms the file's image and ⌘0 fits it, the app's zoom untouched", false, "no image viewer")
    }

    // at fit, fingers up the trackpad (zooming out, which it can't) go to the page, to scroll it down to the notes, and the
    // image stays fit; with the page scrolled down a little, fingers down over the image go to the page too, no zoom
    if let viewer = imageViewer(), let page = viewer.enclosingScrollView {
        var r = viewer.convert(viewer.bounds, to: nil)
        var q = NSPoint(x: r.minX + r.width * 0.45, y: r.midY)
        let fitted = capture(window), top = page.contentView.bounds.origin
        let handed = scrollsTo[ObjectIdentifier(page), default: 0]
        await swipe(window, NSPoint(x: r.minX + r.width * 0.3, y: r.midY), dy: -25)
        let outGoesOn = scrollsTo[ObjectIdentifier(page), default: 0] - handed, outLeft = apart(colour(fitted, window, q), colour(capture(window), window, q))
        page.contentView.scroll(to: NSPoint(x: top.x, y: top.y + 120))
        page.reflectScrolledClipView(page.contentView)
        await settle(1)
        r = viewer.convert(viewer.bounds, to: nil)
        q = NSPoint(x: r.minX + r.width * 0.45, y: r.midY)
        let scrolledDown = capture(window), handedAgain = scrollsTo[ObjectIdentifier(page), default: 0]
        await swipe(window, NSPoint(x: r.minX + r.width * 0.3, y: r.midY), dy: 25)
        let inGoesOn = scrollsTo[ObjectIdentifier(page), default: 0] - handedAgain
        let inLeft = apart(colour(scrolledDown, window, q), colour(capture(window), window, q))
        page.contentView.scroll(to: top)
        page.reflectScrolledClipView(page.contentView)
        await settle(0.6)
        let pageOK: Bool = outGoesOn >= 6 && outLeft <= 6 && inGoesOn >= 6 && inLeft <= 6
        check("at fit a scroll the zoom-out way goes to the page (to the notes), and with the page scrolled one goes to it too, neither zooming",
              pageOK, "the page was handed \(outGoesOn) of the zoom-out swipe's events (image changed by \(outLeft)), then \(inGoesOn) of the zoom-in swipe's with the page down 120 (image changed by \(inLeft))")
    } else {
        check("at fit a scroll the zoom-out way goes to the page (to the notes), and with the page scrolled one goes to it too, neither zooming",
              false, "no image viewer in a scroll view (\(imageViewer() == nil ? "no viewer" : "no scroll view"))")
    }

    // a video's frame, paused: zooms at the pointer as the image does, and a double-click on the picture fits it
    await openFile(91, seek: 0.5)
    @MainActor func playerView() -> ZoomingPlayerView? { views(window.contentView!).lazy.compactMap { $0 as? ZoomingPlayerView }.first }
    for _ in 0..<40 where (playerView()?.player?.currentItem?.status ?? .unknown) != .readyToPlay { await settle(0.25) }
    await settle(1)
    var videoZooms: [String] = []
    for z in [1.0, 1.5] {
        UserDefaults.standard.set(z, forKey: AppZoom.key)
        await settle(1.5)
        guard let video = playerView(), video.videoBounds.width > 0 else { videoZooms.append("at \(Int(z * 100))% no video shown"); continue }
        let r = video.convert(video.videoBounds, to: nil)
        let p = NSPoint(x: r.minX + r.width * 0.3, y: r.midY), q = NSPoint(x: r.minX + r.width * 0.45, y: r.midY)
        let fitted = await steady(window, [p, q])
        let met = metAt(video, p)
        await wheel(window, p, 4)
        let zoomed = capture(window), scale = video.zoom.scale
        let inside = video.superview.map { typeName(video.hitTest($0.convert(p, from: nil))) } ?? "no superview"
        let zoomedAt = "zoomed in, a click there goes to \(typeName(ZoomedClicks.target(at: p, in: window))), the player's own hit test \(inside)"
        await click(window, p, 2)
        let refitted = await steady(window, [p, q])
        keep(fitted, "video-\(Int(z * 100))-1-fit")
        keep(zoomed, "video-\(Int(z * 100))-2-scrolled-in")
        let held = apart(colour(fitted, window, p), colour(zoomed, window, p))
        let grew = apart(colour(fitted, window, q), colour(zoomed, window, q))
        let back = apart(colour(fitted, window, q), colour(refitted, window, q))
        let gap = apart(colour(fitted, window, q), colour(fitted, window, p)), left = apart(colour(zoomed, window, q), colour(fitted, window, p))
        if !(scale > 2 && held <= 8 && gap >= 8 && left <= gap / 2 && grew >= 6 && back <= 10 && video.zoom == ImageZoom()) {
            let (p0, p1, q0, q1, q2) = (colour(fitted, window, p), colour(zoomed, window, p), colour(fitted, window, q),
                                        colour(zoomed, window, q), colour(refitted, window, q))
            let (was, now) = (String(format: "%.2f", scale), String(format: "%.2f", video.zoom.scale))
            videoZooms.append("at \(Int(z * 100))%: \(was)×, under the pointer \(p0) → \(p1), beside it \(q0) → \(q1), double-clicked \(q2) at \(now)×; \(met); \(zoomedAt)")
        }
    }
    UserDefaults.standard.removeObject(forKey: AppZoom.key)
    await settle(1)
    check("a scroll over a file's video zooms its frame at the pointer, at 100% and 150% app zoom, and a double-click on it fits it",
          videoZooms.isEmpty, videoZooms.joined(separator: "; "))

    // a PDF scrolls; ⌘-scroll zooms it at the pointer, from fit to 12 times, and ⌘0 fits it again
    let pdfData = NSMutableData()
    var pdfBox = CGRect(x: 0, y: 0, width: 612, height: 792)
    if let consumer = CGDataConsumer(data: pdfData), let ctx = CGContext(consumer: consumer, mediaBox: &pdfBox, nil), let art = gradient(612, 792) {
        for _ in 0..<3 { ctx.beginPDFPage(nil); ctx.draw(art, in: pdfBox); ctx.endPDFPage() }
        ctx.closePDF()
    }
    let pdfWindow = SmokeWindow(contentRect: NSRect(x: -9000, y: 1200, width: 600, height: 500), styleMask: [.borderless],
                                backing: .buffered, defer: false)
    pdfWindow.isReleasedWhenClosed = false
    if let doc = PDFDocument(data: pdfData as Data) {
        pdfWindow.contentView = NSHostingView(rootView: PDFKitView(document: doc).frame(width: 600, height: 500))
    }
    pdfWindow.orderFrontRegardless()
    await settle(1.5)
    if let pdf = views(pdfWindow.contentView!).lazy.compactMap({ $0 as? ZoomingPDFView }).first, let firstPage = pdf.document?.page(at: 0) {
        let fit = pdf.scaleFactor
        let at = NSPoint(x: 400, y: 300)                                        // window points, on the first page
        let local = pdf.convert(at, from: nil), spot = pdf.convert(local, to: firstPage)
        let pdfScroll = pdf.documentView?.enclosingScrollView.map(ObjectIdentifier.init)
        let handed = pdfScroll.map { scrollsTo[$0, default: 0] } ?? 0
        await wheel(pdfWindow, at, 3, command: true)                            // ⌘: zoomed at the pointer
        let zoomed = pdf.scaleFactor, now = pdf.convert(pdf.convert(spot, from: firstPage), to: nil)
        let leaked = (pdfScroll.map { scrollsTo[$0, default: 0] } ?? 0) - handed
        await wheel(pdfWindow, at, 60, command: true)
        let most = pdf.scaleFactor
        let fitted = MediaZoom.zoom(0, in: pdfWindow)
        await settle(0.6)
        let refitScale = pdf.scaleFactor, refitAuto = pdf.autoScales
        let clip = pdf.documentView?.enclosingScrollView?.contentView
        let top = clip?.bounds.origin ?? .zero
        await wheel(pdfWindow, at, -3)                                          // a plain scroll: the pages move, no zoom
        let scrolled = clip?.bounds.origin ?? .zero, plainScale = pdf.scaleFactor
        let scrolledNotZoomed: Bool = abs(plainScale - fit) < 0.001 && scrolled != top
        let zoomedAtPointer: Bool = zoomed > fit * 1.5 && abs(now.x - at.x) < 3 && abs(now.y - at.y) < 3 && leaked == 0 && pdfScroll != nil
        let heldAtMost: Bool = abs(most - fit * ImageZoom.most) < 0.01
        let refit: Bool = fitted && refitAuto && abs(refitScale - fit) < 0.001
        check("a PDF scrolls; ⌘-scroll zooms it at the pointer, up to 12 times its fit, and ⌘0 fits it",
              scrolledNotZoomed && zoomedAtPointer && heldAtMost && refit,
              String(format: "fit %.3f, plain scroll %.3f (moved %@), ⌘-scroll %.3f with the spot at %.1f,%.1f (wanted %.0f,%.0f), its pages handed %ld of the ⌘-scrolls, most %.3f, ⌘0 %.3f",
                     fit, plainScale, "\(scrolled != top)", zoomed, now.x, now.y, at.x, at.y, leaked, most, refitScale))
    } else {
        check("a PDF scrolls; ⌘-scroll zooms it at the pointer, up to 12 times its fit, and ⌘0 fits it", false, "no PDF view")
    }
    pdfWindow.orderOut(nil)

    // in a thread, a scroll over an inline image scrolls the thread (no zoom there): the image found by its colour
    nav.closeRoutes()
    nav.show(thread: 107)
    await settle(1.5)
    MacActions(model: model, nav: nav).run("thread.jump_latest")             // it may open where it was last read
    await settle(1.5)
    @MainActor func threadScroll() -> NSScrollView? {
        func scrolls(_ v: NSView) -> [NSScrollView] { ((v as? NSScrollView).map { [$0] } ?? []) + v.subviews.flatMap(scrolls) }
        return scrolls(window.contentView!).max { ($0.documentView?.frame.height ?? 0) < ($1.documentView?.frame.height ?? 0) }
    }
    var inline: NSPoint?
    let threadShot = capture(window)
    keep(threadShot, "thread")
    if let shot = threadShot {
        let rep = NSBitmapImageRep(cgImage: shot), scale = Double(shot.width) / window.frame.width
        var found: [NSPoint] = []
        for y in stride(from: 0, to: shot.height, by: 6) { for x in stride(from: 0, to: shot.width, by: 6) {
            guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
            if c.redComponent > 0.8 && c.greenComponent < 0.35 && c.blueComponent > 0.8 {           // drawn about 235, 50, 235
                found.append(NSPoint(x: Double(x) / scale, y: window.frame.height - Double(y) / scale))
            }
        } }
        if found.count > 20 {
            inline = NSPoint(x: found.map(\.x).reduce(0, +) / Double(found.count), y: found.map(\.y).reduce(0, +) / Double(found.count))
        }
    }
    if let inline, let thread = threadScroll() {
        let handed = scrollsTo[ObjectIdentifier(thread), default: 0]
        await swipe(window, inline, dy: 30)
        let goesOn = scrollsTo[ObjectIdentifier(thread), default: 0] - handed
        check("over a thread's inline image a scroll goes to the thread, and nothing there zooms",
              goesOn >= 6 && imageViewer() == nil && playerView() == nil,
              "the thread was handed \(goesOn) of the swipe's 8 events, over the image at \(Int(inline.x)),\(Int(inline.y))")
    } else {
        check("over a thread's inline image a scroll goes to the thread, and nothing there zooms", false,
              inline == nil ? "the inline image isn't on screen" : "no thread scroll view")
    }
    for file in [imageFile, inlineFile, videoFile] { try? FileManager.default.removeItem(at: file) }
}

/// A node's direct listener as a video pane's stand-in (docs/dev/video.md): on 127.0.0.1, it says hello, checks the app's
/// `video_attach` and proves itself, then sends a generated test pattern (colour bars, a moving block, the frame's number)
/// sealed as the node seals frames, `fps` a second, whatever the hints say; with `sound`, a tone too, as AAC in direction-2
/// frames 64 ms apart, until the app says it doesn't want it. What the app says after attaching is kept.
final class VideoStandIn: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "keys-smoke-video")
    private let key: SymmetricKey
    private let pane: String
    private let size: (width: Int, height: Int)
    private let lock = NSLock()
    private var heardFrames: [[String: Any]] = []
    private var attachedCount = 0
    private var connections: [NWConnection] = []
    private var seq: UInt64 = 0
    /// ADTS-wrapped AAC packets of a tone (48 kHz, mono), sent round and round, and how far it's got
    private var sound: [Data] = []
    private var soundSeq: UInt64 = 0
    private var soundSent = 0
    private var soundStart: Double = 0
    private var soundOff = false

    var port: UInt16 { listener.port?.rawValue ?? 0 }
    var heard: [[String: Any]] { lock.withLock { heardFrames } }
    var hints: [[String: Any]] { heard.filter { $0["t"] as? String == "video_ctl" } }
    var attaches: Int { lock.withLock { attachedCount } }
    /// the paths attached now: one the app closes is gone from here
    var paths: Int { lock.withLock { connections.count } }

    private init(key: SymmetricKey, pane: String, size: (Int, Int)) throws {
        self.key = key
        self.pane = pane
        self.size = size
        let parameters = NWParameters.tcp
        let websocket = NWProtocolWebSocket.Options()
        websocket.autoReplyPing = true
        parameters.defaultProtocolStack.applicationProtocols.insert(websocket, at: 0)
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
    }

    static func start(key: SymmetricKey, pane: String, size: (Int, Int), fps: Double, sound: [Data] = []) async -> VideoStandIn? {
        guard let node = try? VideoStandIn(key: key, pane: pane, size: size) else { return nil }
        node.sound = sound
        node.listener.newConnectionHandler = { [node] c in node.take(c) }
        let ready = AsyncStream<Bool> { go in
            node.listener.stateUpdateHandler = { state in
                switch state {
                case .ready: go.yield(true); go.finish()
                case .failed, .cancelled: go.yield(false); go.finish()
                default: break
                }
            }
        }
        node.listener.start(queue: node.queue)
        for await ok in ready {
            guard ok else { return nil }
            node.beat(every: 1 / fps)
            if !sound.isEmpty { node.soundBeat() }
            return node
        }
        return nil
    }

    func stop() {
        listener.cancel()
        dropPaths()
    }

    /// the attached paths go, as when Wi-Fi drops or the node restarts
    func dropPaths() {
        let all = lock.withLock { () -> [NWConnection] in defer { connections = [] }; return connections }
        all.forEach { $0.cancel() }
    }

    private func beat(every: Double) {
        queue.asyncAfter(deadline: .now() + every) { [weak self] in
            guard let self else { return }
            let paths = self.lock.withLock { self.connections }
            if !paths.isEmpty {
                let n = self.lock.withLock { () -> UInt64 in defer { self.seq += 1 }; return self.seq }
                if let wire = self.frame(n) {
                    let context = NWConnection.ContentContext(identifier: "frame", metadata: [NWProtocolWebSocket.Metadata(opcode: .binary)])
                    for c in paths { c.send(content: wire, contentContext: context, isComplete: true, completion: .idempotent) }
                }
            }
            if self.listener.state != .cancelled { self.beat(every: every) }
        }
    }

    /// every 64 ms, the tone's packets since the last (a sound frame of whole ADTS frames, its first sample's moment)
    private func soundBeat() {
        queue.asyncAfter(deadline: .now() + 0.064) { [weak self] in
            guard let self, self.listener.state != .cancelled else { return }
            let now = Date().timeIntervalSince1970
            let (paths, off) = self.lock.withLock { (self.connections, self.soundOff) }
            if paths.isEmpty || off {
                self.soundStart = 0
            } else {
                if self.soundStart == 0 { self.soundStart = now - 0.064; self.soundSent = 0 }
                let due = Int((now - self.soundStart) * 48000 / 1024)
                if due > self.soundSent {
                    let captured = UInt64((self.soundStart + Double(self.soundSent) * 1024 / 48000) * 1000)
                    let adts = (self.soundSent..<due).reduce(Data()) { $0 + self.sound[$1 % self.sound.count] }
                    let n = self.lock.withLock { () -> UInt64 in defer { self.soundSeq += 1 }; return self.soundSeq }
                    self.soundSent = due
                    if let wire = try? SoundFrame.seal(.init(capturedMs: captured, seq: n, adts: adts), key: self.key) {
                        let context = NWConnection.ContentContext(identifier: "sound", metadata: [NWProtocolWebSocket.Metadata(opcode: .binary)])
                        for c in paths { c.send(content: wire, contentContext: context, isComplete: true, completion: .idempotent) }
                    }
                }
            }
            self.soundBeat()
        }
    }

    /// frame `n` of the pattern, sealed
    private func frame(_ n: UInt64) -> Data? {
        let (w, h) = size
        guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                  space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { return nil }
        let bars: [(CGFloat, CGFloat, CGFloat)] = [(0.75, 0.75, 0.75), (0.75, 0.75, 0), (0, 0.75, 0.75), (0, 0.75, 0),
                                                   (0.75, 0, 0.75), (0.75, 0, 0), (0, 0, 0.75)]
        let barWidth = CGFloat(w) / CGFloat(bars.count)
        for (i, c) in bars.enumerated() {
            ctx.setFillColor(CGColor(srgbRed: c.0, green: c.1, blue: c.2, alpha: 1))
            ctx.fill(CGRect(x: CGFloat(i) * barWidth, y: CGFloat(h) * 0.25, width: barWidth + 1, height: CGFloat(h) * 0.75))
        }
        ctx.setFillColor(CGColor(srgbRed: 0.08, green: 0.08, blue: 0.1, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: w, height: h / 4))
        ctx.setFillColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 1))
        let block = CGFloat(h) / 8
        ctx.fill(CGRect(x: CGFloat(n % 60) / 60 * (CGFloat(w) - block), y: CGFloat(h) / 16, width: block, height: block))
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: false)
        ("Pointman test pattern · frame \(n)" as NSString).draw(at: NSPoint(x: CGFloat(w) * 0.04, y: CGFloat(h) * 0.82), withAttributes: [
            .font: NSFont.monospacedSystemFont(ofSize: CGFloat(h) / 16, weight: .bold), .foregroundColor: NSColor.black])
        NSGraphicsContext.restoreGraphicsState()
        let out = NSMutableData()
        guard let image = ctx.makeImage(), let dest = CGImageDestinationCreateWithData(out, "public.jpeg" as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: 0.8] as CFDictionary)
        guard CGImageDestinationFinalize(dest) else { return nil }
        return try? VideoFrame.seal(VideoFrame.Opened(capturedMs: UInt64(Date().timeIntervalSince1970 * 1000), seq: n,
                                                      width: w, height: h, jpeg: out as Data), key: key)
    }

    private func take(_ c: NWConnection) {
        c.start(queue: queue)
        let challenge = TermAttach.challenge()
        text(["t": "hello", "v": 1, "challenge": challenge.base64EncodedString()], on: c)
        read(c, challenge: challenge, attached: false)
    }

    private func read(_ c: NWConnection, challenge: Data, attached: Bool) {
        c.receiveMessage { [weak self] data, context, _, error in
            let meta = context?.protocolMetadata(definition: NWProtocolWebSocket.definition) as? NWProtocolWebSocket.Metadata
            if error == nil, let meta, meta.opcode != .text, meta.opcode != .binary {
                if meta.opcode != .close { self?.read(c, challenge: challenge, attached: attached); return }
                // the app closed the path: gone from `paths` now, not only if the socket drops before this is read
                c.cancel()
                self?.lock.withLock { self?.connections.removeAll { $0 === c } }
                return
            }
            guard let self, error == nil, let data, let frame = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else {
                c.cancel()
                self?.lock.withLock { self?.connections.removeAll { $0 === c } }
                return
            }
            if attached {
                self.lock.withLock {
                    self.heardFrames.append(frame)
                    if let audio = frame["audio"] as? Bool { self.soundOff = !audio }     // the speaker's hint
                }
            } else {
                let attachKey = TermAttach.key(self.key, .video)
                guard frame["t"] as? String == "video_attach", frame["id"] as? String == self.pane,
                      let proof = (frame["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
                      TermAttach.verify(proof, "app", challenge: challenge, id: self.pane, key: attachKey),
                      let theirs = (frame["challenge"] as? String).flatMap({ Data(base64Encoded: $0) })
                else { c.cancel(); return }
                self.text(["t": "video_attached", "id": self.pane,
                           "proof": TermAttach.proof("node", challenge: theirs, id: self.pane, key: attachKey).base64EncodedString()], on: c)
                self.lock.withLock {
                    self.attachedCount += 1
                    self.connections.append(c)
                }
            }
            self.read(c, challenge: challenge, attached: true)
        }
    }

    private func text(_ frame: [String: Any], on c: NWConnection) {
        guard let data = try? JSONSerialization.data(withJSONObject: frame) else { return }
        let context = NWConnection.ContentContext(identifier: "text", metadata: [NWProtocolWebSocket.Metadata(opcode: .text)])
        c.send(content: data, contentContext: context, isComplete: true, completion: .idempotent)
    }
}

/// 15. a video pane (docs/dev/video.md; #extensions "Cam", thread 11576) against a stand-in for this Mac's node: the pane's
/// view in a window of its own, attached on 127.0.0.1 with `video_attach`, the pattern's frames drawn aspect-fit, the header's
/// line, the hints (its width; `max_fps: 0` out of sight, its place hidden too), a dropped path attached again, and "No direct path" when nothing
/// listens. No core and no Keychain: the pane is made as the hub makes one from core's answer, with its key.
/// a step of the video checks, printed as it starts (`·`), to see where one stops
func videoStep(_ what: String) { print("·", Date().formatted(.iso8601.time(includingFractionalSeconds: true)), what) }

/// The node's `opened` for a video pane: a 640×360 test pattern at 15 fps (with AAC sound if `sound`), reached on this
/// Mac's listener at `port`.
func videoOpened(_ id: String, port: UInt16, title: String = "Test pattern", sound: Bool = false) -> Frame {
    Frame(paneCtl: .init(opened: .init(
        direct: .init(addrs: ["127.0.0.1"], port: Int32(port)), format: "PANE_FORMAT_VIDEO", title: title,
        video: .init(audio: sound ? Components.Schemas.PaneCtlFrameOpenedAudio(channels: 1, codec: "aac", rate: 48000) : nil,
                     codec: "mjpeg", fps: 15, height: 360, width: 640)), pane: .init(id)))
}

@MainActor func videoChecks() async {
    videoStep("video: starting the stand-in")
    let key = SymmetricKey(size: .bits256)
    guard let node = await VideoStandIn.start(key: key, pane: "pane_31", size: (640, 360), fps: 15) else { stop("the video stand-in didn't start") }
    defer { node.stop() }
    func pane(_ id: String) -> PaneSession {
        var opened = PaneOpened(id: id, extension: "cam", open: "live", machine: "mac-m4", state: "opening")
        opened.video = VideoKey(raw: key.withUnsafeBytes { Data($0) }, machine: "mac-m4")
        return PaneSession(opened, request: PaneRequest(ext: "cam", open: "live", target: .object(["device": .string("test")])), link: nil)
    }
    func keep(_ image: CGImage?, _ name: String) {
        guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let image,
              let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: dir).appendingPathComponent("\(name).png") as CFURL,
                                                         "public.png" as CFString, 1, nil) else { return }
        CGImageDestinationAddImage(dest, image, nil)
        CGImageDestinationFinalize(dest)
    }
    /// 0…255 each, at `p` (window points from the top left) in a capture of `w`
    func colour(_ image: CGImage?, _ w: NSWindow, _ x: Double, _ y: Double) -> [Double] {
        guard let image, let c = NSBitmapImageRep(cgImage: image).colorAt(x: Int(x * Double(image.width) / w.frame.width),
                                                                          y: Int(y * Double(image.height) / w.frame.height))?
            .usingColorSpace(.sRGB) else { return [-1, -1, -1] }
        return [c.redComponent, c.greenComponent, c.blueComponent].map { ($0 * 255).rounded() }
    }

    let session = pane("pane_31"), place = SmokePlace()
    let rect = NSRect(x: -9000, y: 300, width: 800, height: 600)            // 4:3 for a 16:9 picture: bars above and below
    let window = SmokeWindow(contentRect: rect, styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.inSight = true                                                    // as if on screen: off at −9000 it's covered
    // and its scene active, as a panel's is in the app's WindowGroup: a bare NSHostingView's scenePhase is .background
    window.contentView = NSHostingView(rootView: PlacedPane(pane: session, place: place).frame(width: rect.width, height: rect.height)
        .environment(\.scenePhase, .active))
    window.setFrame(rect, display: true)
    window.orderFrontRegardless()
    await settle(0.3)
    videoStep("video: opened, attaching")
    session.receive(videoOpened("pane_31", port: node.port))
    for _ in 0..<80 where session.video?.shown == nil { await settle(0.1) }
    let feed = session.video
    check("a video pane attaches to this Mac's listener with video_attach and its proof", feed?.path == .thisMac && node.attaches == 1,
          "path \(String(describing: feed?.path)), attaches \(node.attaches)")
    check("its frames are opened and drawn", feed?.shown != nil && feed?.image?.width == 640, "shown \(String(describing: feed?.shown))")
    await settle(2.2)
    let first = feed?.shown?.seq ?? 0
    await settle(0.6)
    check("the newest frame keeps coming", (feed?.shown?.seq ?? 0) > first, "seq \(first) → \(feed?.shown?.seq ?? 0)")
    let line = feed?.line ?? ""
    check("its header says direct, the frames a second and their age", line.hasPrefix("direct · ") && line.contains(" fps · ")
          && (feed?.rate.fps ?? 0) >= 5, line)
    let shot = capture(window)
    keep(shot, "video-pane")
    let middle = colour(shot, window, 400, 300), top = colour(shot, window, 400, 40), bottom = colour(shot, window, 400, 560)
    check("drawn aspect-fit: the picture in the middle, black above and below", middle.max() ?? 0 > 60 && (top.max() ?? 99) < 20
          && (bottom.max() ?? 99) < 20, "middle \(middle), top \(top), bottom \(bottom)")
    for _ in 0..<20 where node.hints.isEmpty { await settle(0.1) }
    let hint = node.hints.last
    check("its size goes to the node as a hint, no wider than the picture, at the picture's own rate",
          hint?["op"] as? String == "hint" && hint?["max_width"] as? Int == 640 && hint?["max_fps"] as? Int == 15
          && hint?["id"] as? String == "pane_31", "\(hint ?? [:])")
    window.inSight = false                                                   // covered, minimised, another Space
    for _ in 0..<30 where node.hints.last?["max_fps"] as? Int != 0 { await settle(0.1) }
    check("out of sight, it asks for no frames (max_fps 0)", node.hints.last?["max_fps"] as? Int == 0,
          "\(node.hints.map { $0["max_fps"] ?? "?" })")
    window.inSight = true
    for _ in 0..<30 where node.hints.last?["max_fps"] as? Int != 15 { await settle(0.1) }
    check("back in sight, it asks for its rate again", node.hints.last?["max_fps"] as? Int == 15, "\(node.hints.map { $0["max_fps"] ?? "?" })")
    place.hidden = true                                                      // its place hidden behind a zoomed panel
    for _ in 0..<30 where node.hints.last?["max_fps"] as? Int != 0 { await settle(0.1) }
    check("its place hidden in the layout (another panel zoomed), it asks for no frames and keeps its path",
          node.hints.last?["max_fps"] as? Int == 0 && feed?.path == .thisMac, "\(node.hints.map { $0["max_fps"] ?? "?" })")
    place.hidden = false
    for _ in 0..<30 where node.hints.last?["max_fps"] as? Int != 15 { await settle(0.1) }
    check("shown again, it asks for its rate again", node.hints.last?["max_fps"] as? Int == 15, "\(node.hints.map { $0["max_fps"] ?? "?" })")

    videoStep("video: dropping the path")
    node.dropPaths()                                                         // the path goes: found again, the seq goes on
    let before = feed?.shown?.seq ?? 0
    for _ in 0..<60 where node.attaches < 2 || (feed?.shown?.seq ?? 0) <= before { await settle(0.1) }
    check("a path that drops attaches again and the frames go on", node.attaches >= 2 && (feed?.shown?.seq ?? 0) > before,
          "attaches \(node.attaches), seq \(before) → \(feed?.shown?.seq ?? 0)")
    session.close()
    await settle(0.3)
    check("closed, its path goes and nothing more is drawn", feed?.path == nil, "path \(String(describing: feed?.path))")

    videoStep("video: no path")
    // nothing listening where the node said: "No direct path to mac-m4", and it keeps trying
    VideoFeed.noPathAfter = .seconds(1)
    defer { VideoFeed.noPathAfter = .seconds(10) }
    let away = pane("pane_32")
    window.contentView = NSHostingView(rootView: PaneView(pane: away).frame(width: rect.width, height: rect.height).environment(\.scenePhase, .active))
    await settle(0.3)
    away.receive(videoOpened("pane_32", port: 9))                            // the discard port: nothing there
    for _ in 0..<30 where away.video?.noPath != true { await settle(0.1) }
    await settle(0.3)
    keep(capture(window), "video-no-path")
    check("no path within its time says so, and keeps trying", away.video?.noPath == true && away.video?.line == "No direct path to mac-m4",
          away.video?.line ?? "")
    away.close()
    window.close()
}

/// A pane in its place in a layout, which can be hidden but kept (the Mac's panels with another zoomed: PanelsView).
@Observable final class SmokePlace { var hidden = false }

struct PlacedPane: View {
    let pane: PaneSession
    let place: SmokePlace
    var body: some View { PaneView(pane: pane).environment(\.paneHidden, place.hidden) }
}

/// 17. a video pane leaving the panels (screenext, thread 11576 [12422]: Screen's pane went on capturing for half an hour under
/// the thread put in its slot): a screen pane in a panel of the main window, through a hub of the smoke's own whose open
/// answers with the stand-in's key, as core's does with this app's. Out of sight but still in the panels (another one zoomed),
/// it stays open and attached; a thread dropped in its slot, its panel closed (⌘W) or another layout put up, its path closes
/// at both ends and the pane closes on core.
@MainActor func videoLeavesChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    videoStep("leaves: starting the stand-in")
    let key = SymmetricKey(size: .bits256)
    guard let node = await VideoStandIn.start(key: key, pane: "pane_51", size: (640, 360), fps: 15) else { stop("the video stand-in didn't start") }
    defer { node.stop() }
    var closedOnCore: [String] = []                                          // DELETE …/panes/{id}
    let hub = PaneHub(connect: { QuietSocket() }, open: { r in
        // only the screen's: a pane left open by an earlier part (rota's, in another window) asks this hub too
        guard r.ext == "screen" else { throw URLError(.resourceUnavailable) }
        var opened = PaneOpened(id: "pane_51", extension: r.ext, open: r.open, machine: "mac-m4", state: "opening", format: .video)
        opened.video = VideoKey(raw: key.withUnsafeBytes { Data($0) }, machine: "mac-m4")
        return opened
    }, close: { @MainActor id in closedOnCore.append(id) })
    let keptHub = model.paneHubFor, keptSight = window.inSight
    model.paneHubFor = (model.api?.token ?? "", hub)
    window.inSight = true                                                    // as if on screen: off at −9000 it's covered
    PaneHub.parkFor = .milliseconds(300)
    defer {
        PaneHub.parkFor = .seconds(2)
        model.paneHubFor = keptHub
        window.inSight = keptSight
    }
    for leaf in nav.panels.tree.leaves where leaf.content != .thread(100) { nav.panels.close(leaf.id) }
    nav.show(thread: 100)
    await settle(0.4)
    let screen = PanelContent(kind: .pane, pane: .ext("screen", open: "live", target: .object(["display": .string("main")])))
    /// a screen pane in a new panel, once its frames come on a path from the stand-in
    func openScreen() async -> (slot: UUID, pane: PaneSession, feed: VideoFeed)? {
        let before = Set(nav.panels.tree.leaves.map(\.id))
        nav.panels.open(screen)
        guard let slot = nav.panels.tree.leaves.first(where: { !before.contains($0.id) })?.id else { return nil }
        for _ in 0..<50 where hub.session(slot) == nil { await settle(0.1) }
        guard let pane = hub.session(slot), let feed = pane.video else { return nil }
        hub.take(videoOpened("pane_51", port: node.port, title: "Screen"))
        for _ in 0..<80 where feed.shown == nil || node.paths == 0 { await settle(0.1) }
        return (slot, pane, feed)
    }
    /// how the pane and its path ended: "" when both ends of the path closed and core heard the close
    func gone(_ open: (slot: UUID, pane: PaneSession, feed: VideoFeed), closes: Int) async -> String {
        for _ in 0..<40 where open.feed.path != nil || node.paths > 0 || closedOnCore.count < closes { await settle(0.1) }
        let closed = if case .closed = open.pane.phase { true } else { false }
        if open.feed.path == nil, node.paths == 0, closed, hub.session(open.slot) == nil, closedOnCore.count == closes { return "" }
        return "path \(String(describing: open.feed.path)), the stand-in's paths \(node.paths), phase \(open.pane.phase), " +
            "in its slot \(hub.session(open.slot) != nil), closed on core \(closedOnCore)"
    }

    videoStep("leaves: a thread in its slot")
    guard let first = await openScreen() else { check("a screen pane in a panel attaches to the stand-in", false, "no pane in the panel"); return }
    check("a screen pane in a panel attaches to the stand-in", first.feed.path == .thisMac && node.paths == 1,
          "path \(String(describing: first.feed.path)), the stand-in's paths \(node.paths)")
    // the main window's scenePhase is .background (a bare NSHostingView), so here the pane always asks for no frames:
    // its place hidden asking for none is checked in the pane's own window (videoChecks)
    if let thread = nav.panels.tree.leaves.first(where: { $0.content == .thread(100) })?.id {
        nav.panels.focus(thread)
        nav.panels.toggleZoom()                                              // the thread fills the window: the pane's hidden
    }
    await settle(1.5)
    check("another panel zoomed, still in the panels: its pane stays open and its path attached",
          nav.panels.zoomed != nil && first.feed.path != nil && node.paths == 1 && first.pane.phase == .live && closedOnCore.isEmpty,
          "zoomed \(nav.panels.zoomed != nil), path \(String(describing: first.feed.path)), the stand-in's paths \(node.paths), " +
          "phase \(first.pane.phase), closed on core \(closedOnCore)")
    nav.panels.toggleZoom()
    await settle(0.3)
    nav.panels.drop(.thread(101), on: first.slot, .middle)                  // as in [12422]: a thread put in the pane's slot
    let replaced = await gone(first, closes: 1)
    check("a thread put in its slot: its path closes at both ends, and the pane on core", replaced.isEmpty, replaced)

    videoStep("leaves: its panel closed")
    await settle(0.5)
    if let second = await openScreen() {
        nav.panels.close(second.slot)                                        // ⌘W
        let closed = await gone(second, closes: 2)
        check("its panel closed: its path closes at both ends, and the pane on core", closed.isEmpty, closed)
    } else {
        check("its panel closed: its path closes at both ends, and the pane on core", false, "no pane in the panel")
    }

    videoStep("leaves: another layout")
    await settle(0.5)
    if let third = await openScreen(), let chat = nav.panels.layouts.firstIndex(where: { $0.tree.paneSlots.isEmpty }) {
        nav.panels.use(chat)                                                 // ⌃1–9
        let switched = await gone(third, closes: 3)
        check("another layout put up: its path closes at both ends, and the pane on core", switched.isEmpty, switched)
    } else {
        check("another layout put up: its path closes at both ends, and the pane on core", false, "no pane, or no layout without one")
    }
    for leaf in nav.panels.tree.leaves where leaf.content != .thread(100) { nav.panels.close(leaf.id) }
    nav.show(thread: 100)
    await settle(0.4)
}

/// `seconds` of a 440 Hz tone at 48 kHz, mono, as ADTS-wrapped AAC-LC packets from the system's encoder; [] if it can't.
func aacTone(seconds: Double) -> [Data] {
    let rate = 48000.0
    var asbd = AudioStreamBasicDescription(mSampleRate: rate, mFormatID: kAudioFormatMPEG4AAC, mFormatFlags: 2, mBytesPerPacket: 0,
                                           mFramesPerPacket: 1024, mBytesPerFrame: 0, mChannelsPerFrame: 1, mBitsPerChannel: 0, mReserved: 0)
    guard let pcm = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: 1, interleaved: false),
          let aac = AVAudioFormat(streamDescription: &asbd), let encoder = AVAudioConverter(from: pcm, to: aac),
          let tone = AVAudioPCMBuffer(pcmFormat: pcm, frameCapacity: AVAudioFrameCount(rate * seconds)) else { return [] }
    tone.frameLength = tone.frameCapacity
    for i in 0..<Int(tone.frameLength) { tone.floatChannelData![0][i] = 0.3 * sin(2 * .pi * 440 * Float(i) / Float(rate)) }
    var given = false
    var out: [Data] = []
    while true {
        let packets = AVAudioCompressedBuffer(format: aac, packetCapacity: 8, maximumPacketSize: max(encoder.maximumOutputPacketSize, 1536))
        var error: NSError?
        let status = encoder.convert(to: packets, error: &error) { _, state in
            if given { state.pointee = .endOfStream; return nil }
            given = true
            state.pointee = .haveData
            return tone
        }
        for i in 0..<Int(packets.packetCount) {
            guard let d = packets.packetDescriptions?[i] else { continue }
            let payload = Data(bytes: packets.data.advanced(by: Int(d.mStartOffset)), count: Int(d.mDataByteSize))
            let length = payload.count + 7
            out.append(Data([0xFF, 0xF1, 0x4C, 0x40 | UInt8(length >> 11 & 0x03), UInt8(length >> 3 & 0xFF),
                             UInt8((length & 0x07) << 5 | 0x1F), 0xFC]) + payload)
        }
        if status != .haveData || error != nil || packets.packetCount == 0 { break }
    }
    return out
}

/// 16. a video pane with sound (docs/dev/video.md, "Sound"; James, thread 11576 [11837]) against the stand-in sending a tone:
/// the sound plays (at volume 0, so nothing's heard on the Mac) and its clock runs, the pictures show in step with it, and
/// the speaker off sends `audio: false`, after which pictures go on as they come.
@MainActor func videoSoundChecks() async {
    videoStep("sound: encoding the tone")
    SoundPlayer.volume = 0
    defer { SoundPlayer.volume = 1 }
    let key = SymmetricKey(size: .bits256)
    let tone = aacTone(seconds: 4)
    videoStep("sound: \(tone.count) packets; starting the stand-in")
    guard !tone.isEmpty else { stop("the system's AAC encoder made nothing") }
    guard let node = await VideoStandIn.start(key: key, pane: "pane_41", size: (640, 360), fps: 15, sound: tone) else {
        stop("the video stand-in with sound didn't start")
    }
    defer { node.stop() }
    var opened = PaneOpened(id: "pane_41", extension: "cam", open: "live", machine: "mac-m4", state: "opening")
    opened.video = VideoKey(raw: key.withUnsafeBytes { Data($0) }, machine: "mac-m4")
    let session = PaneSession(opened, request: PaneRequest(ext: "cam", open: "live", target: .object(["device": .string("test")])), link: nil)
    let rect = NSRect(x: -9000, y: 300, width: 800, height: 450)
    let window = SmokeWindow(contentRect: rect, styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.inSight = true
    window.contentView = NSHostingView(rootView: PaneView(pane: session).frame(width: rect.width, height: rect.height).environment(\.scenePhase, .active))
    window.setFrame(rect, display: true)
    window.orderFrontRegardless()
    await settle(0.3)
    session.receive(videoOpened("pane_41", port: node.port, sound: true))
    let feed = session.video
    videoStep("sound: opened, waiting for its clock")
    for _ in 0..<60 where feed?.soundClock == nil { await settle(0.1) }
    check("a pane with sound plays it, and the sound's clock runs", feed?.hasSound == true && feed?.soundClock != nil,
          "clock \(String(describing: feed?.soundClock)), hints \(node.hints.map { $0["audio"] ?? $0["max_fps"] ?? "?" })")
    await settle(1.5)
    var gaps: [Int] = []
    for _ in 0..<10 {
        if let clock = feed?.soundClock, let shown = feed?.shown { gaps.append(Int(Int64(shown.capturedMs) - Int64(clock))) }
        await settle(0.1)
    }
    // in step is the usual gap, the median: one sample can be a frame or three behind where a picture came late (the
    // smoke's main thread draws the whole app; the sound waits 150 ms for its own lateness, pictures don't), 17 Oct
    let sorted = gaps.sorted(), median = sorted.isEmpty ? Int.max : (sorted[(sorted.count - 1) / 2] + sorted[sorted.count / 2]) / 2
    check("its pictures show in step with the sound, within 150 ms", gaps.count >= 8 && abs(median) <= 150,
          "picture − sound, ms: median \(median) of \(gaps)")
    if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let image = capture(window),
       let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: dir).appendingPathComponent("video-sound.png") as CFURL,
                                                  "public.png" as CFString, 1, nil) {
        CGImageDestinationAddImage(dest, image, nil)
        CGImageDestinationFinalize(dest)
    }
    videoStep("sound: the speaker off")
    feed?.setSpeaker(false)
    await settle(0.5)
    let seq = feed?.shown?.seq ?? 0
    await settle(1)
    check("the speaker off: the node hears audio false, the sound stops and the pictures go on",
          node.hints.last?["audio"] as? Bool == false && feed?.soundClock == nil && (feed?.shown?.seq ?? 0) > seq,
          "last hint \(node.hints.last ?? [:]), seq \(seq) → \(feed?.shown?.seq ?? 0)")
    videoStep("sound: closing")
    session.close()
    window.close()
    videoStep("sound: done")
}

/// The extensions marketplace's index, in this process (URLSession's protocols): the stand-in's fixture
/// (ios/MessageBoardTests/marketplace-fixture.json), searched by words, tier and kind, at http://market.smoke.
final class MarketSmoke: URLProtocol {
    nonisolated(unsafe) static var index: [[String: Any]] = []
    nonisolated(unsafe) static var asked: [String] = []
    static let lock = NSLock()

    static func fill() {
        let repo = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let file = repo.appending(path: "ios/MessageBoardTests/marketplace-fixture.json")
        guard let text = try? String(contentsOf: file, encoding: .utf8),
              let json = try? JSONSerialization.jsonObject(with: Data(text.replacingOccurrences(of: "{base}", with: "http://market.smoke").utf8)),
              let all = (json as? [String: Any])?["extensions"] as? [[String: Any]] else { stop("no marketplace fixture at \(file.path)") }
        index = all
    }

    static func saw(_ part: String) -> Bool { lock.withLock { asked.contains { $0.contains(part) } } }

    override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "market.smoke" }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url else { return }
        Self.lock.withLock { Self.asked.append(url.absoluteString) }
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        func value(_ name: String) -> String { items.first { $0.name == name }?.value ?? "" }
        let parts = url.path.split(separator: "/").map(String.init)
        var status = 404
        var body: Any = ["message": "Not a marketplace route."]
        if parts == ["v1", "marketplace", "extensions"] {
            let words = value("q").lowercased(), tiers = Set(value("tier").split(separator: ",").map(String.init)), kind = value("kind")
            let found = Self.index.filter { e in
                let text = "\(e["id"] ?? "") \(e["name"] ?? "") \(e["summary"] ?? "")".lowercased()
                let kinds = (e["kinds"] as? [String] ?? []) + [e["kind"] as? String ?? ""]
                return (words.isEmpty || text.contains(words)) && (tiers.isEmpty || tiers.contains(e["tier"] as? String ?? ""))
                    && (kind.isEmpty || kinds.contains(kind))
            }
            let cards = found.prefix(30).map { e in e.filter { !["readme", "manifest", "versions", "license", "homepage", "keywords"].contains($0.key) } }
            status = 200
            body = ["items": Array(cards), "next": NSNull()]
        } else if parts.count == 4, parts[2] == "publishers" {             // installed ones' cards (EXT-89)
            let cards = Self.index.filter { $0["publisher"] as? String == parts[3] }
                .map { e in e.filter { !["readme", "manifest", "versions", "license", "homepage", "keywords"].contains($0.key) } }
            status = 200
            body = ["publisher": parts[3], "extensions": cards]
        } else if parts.count == 5, parts[2] == "extensions",
                  let e = Self.index.first(where: { $0["publisher"] as? String == parts[3] && $0["id"] as? String == parts[4] }) {
            status = 200
            body = e
        }
        let data = (try? JSONSerialization.data(withJSONObject: body)) ?? Data()
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }
}

/// The extensions manager by keys (James, thread 9921 [12540]; keyboard-only, 5179 [5994]): its panel opens typing into
/// the search, on what's installed and asking the marketplace for no list (EXT-89, [21896]), Return opens the first
/// result's page, I installs it through core, h goes back, T filters by tier, / is the search again, the website's link
/// opens a page in the panel there is, and a community one installs nothing; with the app back in front, it reads
/// everything again; Esc clears the search back to the installed list, B browses, and ↓ Return opens an installed one.
@MainActor func marketplaceChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    MarketSmoke.fill()
    URLProtocol.registerClass(MarketSmoke.self)
    UserDefaults.standard.set("http://market.smoke", forKey: "MarketplaceURL")
    ExtensionsProbe.on = true
    defer {
        URLProtocol.unregisterClass(MarketSmoke.self)
        UserDefaults.standard.removeObject(forKey: "MarketplaceURL")
        ExtensionsProbe.on = false
        ExtensionsProbe.seen = nil
    }
    func lists() -> [String] {                                      // the marketplace lists asked for, as asked
        MarketSmoke.lock.withLock { MarketSmoke.asked.filter { URL(string: $0)?.path == "/v1/marketplace/extensions" } }
    }
    let sent = Locked<[String]>([])
    let bodies = Locked<[String]>([])                                           // the catalogue adds', as sent
    let pomodoroOn = Locked(false)                                             // the community one, once installed
    guard let api = model.api else { stop("no API") }
    BoardV1.answer(api, with: SmokeBodyStub(bodies: bodies) { method, path in
        sent.withLock { $0.append("\(method) \(path)") }
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", path.components(separatedBy: "?")[0].hasSuffix("/workspaces/ws_1/extensions") {           // ListExtensions
            guard pomodoroOn.withLock({ $0 }) else { return (200, Data("{}".utf8)) }
            return (200, Data(#"{"extensions": [{"id": "pomodoro", "name": "Pomodoro", "version": "0.3.0", "kind": "KIND_EXTENSION", "state": "STATE_READY", "source": {"repo": "jdoe/pointman-pomodoro"}, "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "state": "running", "version": "0.3.0"}]}]}"#.utf8))
        }
        if method == "POST", path.hasSuffix("/extensions/pomodoro:install") {
            pomodoroOn.withLock { $0 = true }
            return (200, Data(#"{"extension": {"id": "pomodoro"}, "scope": {"all": true}, "jobs": [{"machine": {"name": "mac-m4"}, "job": {"id": "job_2"}}]}"#.utf8))
        }
        if method == "POST", path.hasSuffix("/extensions/pomodoro:uninstall") {
            return (200, Data(#"{"extension": {"id": "pomodoro"}, "scope": {"all": true}, "jobs": [{"machine": {"name": "mac-m4"}, "job": {"id": "job_3"}}]}"#.utf8))
        }
        if method == "POST", path.hasSuffix("/workspaces/ws_1/extensions") {            // CreateExtension
            return (201, Data(#"{"extension": {"id": "cam", "name": "Camera", "version": "0.1.1"}}"#.utf8))
        }
        if method == "POST", path.hasSuffix(":install") {
            return (200, Data(#"{"extension": {"id": "cam"}, "scope": {"all": true}, "jobs": [{"machine": {"name": "mac-m4"}, "job": {"id": "job_1"}}]}"#.utf8))
        }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    await model.refreshExtensions()
    func posts() -> [String] { sent.withLock { $0.filter { $0.hasPrefix("POST") && $0.contains("/extensions") } } }   // not the engagement log's
    func listing() -> String? { nav.panels.focusedPanel?.content?.listing }

    window.makeFirstResponder(nil)
    let listsBefore = lists().count
    nav.panels.openExtensions(nil)
    await settle(1.2)
    let kind = nav.panels.focusedPanel?.content?.kind
    check("Extensions opens as a panel, typing into its search", kind == .extensions && window.firstResponder is NSTextView,
          "kind \(String(describing: kind)), first responder \(String(describing: window.firstResponder))")
    let opened = ExtensionsProbe.seen
    check("with nothing searched it lists only what's installed (here nothing), and asks the marketplace for no list",
          opened?.searching == false && opened?.rows == [] && lists().count == listsBefore,
          "seen \(String(describing: opened)), lists asked \(lists().dropFirst(listsBefore))")

    await press("c", "a", "m", window: window)
    for _ in 0..<20 where !MarketSmoke.saw("q=cam") { await settle(0.25) }
    await settle(0.6)
    await press("enter", window: window)
    for _ in 0..<12 where listing() != "pointman-ai/cam" { await settle(0.25) }
    check("typing searches the marketplace, and Return opens the first result's page",
          MarketSmoke.saw("q=cam") && listing() == "pointman-ai/cam",
          "asked \(MarketSmoke.lock.withLock { MarketSmoke.asked.suffix(3) }), listing \(listing() ?? "none")")

    await settle(0.8)                                                           // its page loads
    await press("i", window: window)
    for _ in 0..<20 where !posts().contains("POST \(TypedJSON.path("/extensions/cam:install"))") { await settle(0.25) }
    check("I on its page installs it: its repo into the catalogue, then onto every machine",
          posts() == ["POST \(TypedJSON.path("/extensions"))", "POST \(TypedJSON.path("/extensions/cam:install"))"],
          "posts \(posts()), first responder \(String(describing: window.firstResponder))")

    await press("h", window: window)
    for _ in 0..<12 where listing() != nil { await settle(0.25) }
    check("h goes back from the page to the list", listing() == nil, "listing \(listing() ?? "none")")

    await settle(0.4)
    await press("t", window: window)
    for _ in 0..<12 where !MarketSmoke.saw("tier=official") { await settle(0.25) }
    check("T on the list filters by tier, official first", MarketSmoke.saw("tier=official"),
          "asked \(MarketSmoke.lock.withLock { MarketSmoke.asked.suffix(2) })")

    await press("/", window: window)
    await settle(0.4)
    check("/ goes back to typing in the search", window.firstResponder is NSTextView,
          "first responder \(String(describing: window.firstResponder))")

    let panelsBefore = nav.panels.tree.leaves.count
    _ = nav.handle(URL(string: "pointman://extensions/jdoe/pomodoro")!)
    for _ in 0..<12 where listing() != "jdoe/pomodoro" { await settle(0.25) }
    check("pointman://extensions/{publisher}/{id} opens that page in the Extensions panel there is",
          listing() == "jdoe/pomodoro" && nav.panels.tree.leaves.count == panelsBefore
          && nav.panels.tree.leaves.filter { $0.content?.kind == .extensions }.count == 1,
          "listing \(listing() ?? "none"), panels \(panelsBefore) → \(nav.panels.tree.leaves.count)")

    // a community one (James, thread 9921 [12616]): I asks with the unverified publisher's warning; Esc leaves it,
    // Return installs it with allow_unverified
    await settle(1.0)
    let postsBefore = posts().count, bodiesBefore = bodies.withLock { $0.count }
    await press("i", window: window)
    await settle(1.0)
    let warned = window.attachedSheet
    if let warned { await press("escape", window: warned, gap: 1.0) }
    let leftAlone = posts().count == postsBefore && window.attachedSheet == nil
    await press("i", window: window)
    await settle(1.0)
    let warnedAgain = window.attachedSheet
    if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] {     // the page, and the warning over it
        for (name, shot) in [("market-community", capture(window)), ("market-warning", warnedAgain.flatMap(capture))] {
            guard let shot, let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: dir).appendingPathComponent("\(name).png") as CFURL,
                                                                    "public.png" as CFString, 1, nil) else { continue }
            CGImageDestinationAddImage(dest, shot, nil)
            CGImageDestinationFinalize(dest)
        }
    }
    if let warnedAgain { await press("enter", window: warnedAgain, gap: 1.0) }
    for _ in 0..<20 where posts().count < postsBefore + 2 { await settle(0.25) }
    let added = bodies.withLock { Array($0.dropFirst(bodiesBefore)) }
    check("I on a community extension's page asks first (unverified publisher): Esc installs nothing, Return installs it with allow_unverified",
          warned != nil && leftAlone && warnedAgain != nil && added.count == 1 && added.first?.contains(#""allowUnverified":true"#) == true
          && posts().count == postsBefore + 2,
          "asked \(warned != nil), left alone \(leftAlone), asked again \(warnedAgain != nil), sent \(added), posts \(posts())")

    // installed now (its node runs it): ⌫ asks, and Return removes it from every machine
    for _ in 0..<40 where model.extensions?.contains(where: { $0.id == "pomodoro" }) != true { await settle(0.25) }
    await settle(0.6)
    await press("delete", window: window)
    await settle(1.0)
    let removeAsked = window.attachedSheet
    if let removeAsked { await press("enter", window: removeAsked, gap: 1.0) }
    for _ in 0..<20 where !posts().contains("POST \(TypedJSON.path("/extensions/pomodoro:uninstall"))") { await settle(0.25) }
    check("⌫ on an installed one's page asks, and Return removes it from every machine", removeAsked != nil
          && posts().last == "POST \(TypedJSON.path("/extensions/pomodoro:uninstall"))" && window.attachedSheet == nil,
          "asked \(removeAsked != nil), posts \(posts()), sheet left \(window.attachedSheet != nil)")

    // the app back in front (James, thread 9921 [14478]: resolve 0.3.0 in the panel with 0.4.1 out): the panel reads the
    // marketplace's list, its page and the workspace's extensions again
    func coreReads() -> Int { sent.withLock { $0.filter { $0.hasPrefix("GET") && $0.components(separatedBy: "?")[0].hasSuffix("/workspaces/ws_1/extensions") }.count } }
    func indexReads(_ path: String) -> Int { MarketSmoke.lock.withLock { MarketSmoke.asked.filter { URL(string: $0)?.path == path }.count } }
    let list = "/v1/marketplace/extensions", page = "/v1/marketplace/extensions/jdoe/pomodoro"
    await settle(1.0)
    let readsBefore = (coreReads(), indexReads(list), indexReads(page))
    NotificationCenter.default.post(name: AppActivity.becameActive, object: NSApp)
    for _ in 0..<20 where coreReads() == readsBefore.0 || indexReads(list) == readsBefore.1 || indexReads(page) == readsBefore.2 {
        await settle(0.25)
    }
    check("the app back in front, the Extensions panel reads the marketplace, its page and the workspace's extensions again",
          coreReads() > readsBefore.0 && indexReads(list) > readsBefore.1 && indexReads(page) > readsBefore.2,
          "core \(readsBefore.0) → \(coreReads()), list \(readsBefore.1) → \(indexReads(list)), page \(readsBefore.2) → \(indexReads(page))")

    // VS Code's way (EXT-89, James [21896]): Esc in the search clears it, and the list is what's installed again (Pomodoro,
    // its card's from its publisher's); B browses the marketplace without words, Esc back; ↓ and Return open an installed one
    await press("h", window: window)                                         // from Pomodoro's page to the list
    for _ in 0..<12 where listing() != nil { await settle(0.25) }
    await press("/", window: window)
    await settle(0.4)
    if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let shot = capture(window),
       let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: dir).appendingPathComponent("market-search.png") as CFURL, "public.png" as CFString, 1, nil) {
        CGImageDestinationAddImage(dest, shot, nil)
        CGImageDestinationFinalize(dest)
    }
    await press("escape", window: window)
    for _ in 0..<12 where ExtensionsProbe.seen?.searching != false { await settle(0.25) }
    await settle(0.6)
    let cleared = ExtensionsProbe.seen
    check("Esc in the search clears it, words and filters, and the list is what's installed again",
          cleared?.searching == false && cleared?.rows == ["installed:pomodoro"] && window.firstResponder is NSTextView && listing() == nil,
          "seen \(String(describing: cleared)), first responder \(String(describing: window.firstResponder)), listing \(listing() ?? "none")")
    if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let shot = capture(window),
       let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: dir).appendingPathComponent("market-installed.png") as CFURL, "public.png" as CFString, 1, nil) {
        CGImageDestinationAddImage(dest, shot, nil)
        CGImageDestinationFinalize(dest)
    }

    let browseBefore = lists().count
    await press("escape", window: window)                                     // nothing searched: the keys to the list
    await settle(0.4)
    await press("b", window: window)
    for _ in 0..<20 where (ExtensionsProbe.seen?.rows.count ?? 0) < 2 { await settle(0.25) }
    let browsed = ExtensionsProbe.seen
    let browseAsked = Array(lists().dropFirst(browseBefore))
    check("B on the installed list browses the marketplace without words, its results in the list's place",
          browsed?.browsing == true && browsed?.rows.allSatisfy { $0.hasPrefix("market:") } == true && (browsed?.rows.count ?? 0) > 1
          && browseAsked.last.map { !$0.contains("q=") } == true,
          "seen \(String(describing: browsed.map { ($0.browsing, $0.rows.prefix(3)) })), asked \(browseAsked)")

    await press("escape", window: window)
    for _ in 0..<12 where ExtensionsProbe.seen?.searching != false { await settle(0.25) }
    await press("down", window: window, gap: 0.3)
    await press("enter", window: window)
    for _ in 0..<12 where listing() != "jdoe/pomodoro" { await settle(0.25) }
    check("Esc from Browse is the installed list again, and ↓ Return opens an installed one's page",
          ExtensionsProbe.seen?.searching == false && listing() == "jdoe/pomodoro",
          "seen \(String(describing: ExtensionsProbe.seen)), listing \(listing() ?? "none")")
}

/// The sidebar's panels (James, thread 5179 [12954]), in the main window: ⇧⌘X opens Extensions in a panel typing into its
/// search, from in it puts the keys back there, and brings it forward with Extensions left out of the sidebar; in the
/// sidebar J and K go onto Needs you and Extensions opening nothing, and Return opens Needs you's panel (its list with
/// the keys, the middle column as it was) and brings it forward rather than opening another; Machines and Telemetry open
/// theirs too. Each a panel the window has, the Inbox panel's list or the Extensions panel.
@MainActor func sidebarPanelChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    MarketSmoke.fill()
    URLProtocol.registerClass(MarketSmoke.self)
    UserDefaults.standard.set("http://market.smoke", forKey: "MarketplaceURL")
    let configBefore = model.config
    /// back to one thread panel, channel 3 open
    func onePanel() async {
        while nav.panels.count > 1, let other = nav.panels.tree.leaves.first(where: { $0.content?.kind != .thread }) ?? nav.panels.tree.leaves.last {
            nav.panels.close(other.id)
        }
        nav.sidebar = .channel(3)
        nav.show(thread: 100)
        await settle(0.8)
    }
    defer {
        URLProtocol.unregisterClass(MarketSmoke.self)
        UserDefaults.standard.removeObject(forKey: "MarketplaceURL")
        model.config = configBefore
    }
    /// the extensions manager's search has the keys (not the board's search, nor the sidebar)
    func inSearch() -> Bool {
        ((window.firstResponder as? NSTextView)?.delegate as? NSTextField)?.placeholderString == "Search the marketplace"
    }
    func said() -> String {
        let r = window.firstResponder
        let field = ((r as? NSTextView)?.delegate as? NSTextField)?.placeholderString
        return "sidebar \(String(describing: nav.sidebar)), focused panel \(nav.panels.focusedPanel?.content?.label ?? "-") of \(nav.panels.count), first responder \(r.map { "\(type(of: $0))" } ?? "nil")\(field.map { " (\($0))" } ?? ""), keys in \(String(describing: nav.keysIn))"
    }
    func showing(_ kind: PanelKind, _ list: PanelList? = nil) -> Int {
        nav.panels.tree.leaves.filter { $0.content?.kind == kind && (list == nil || $0.content?.shownList == list) }.count
    }
    func focusedShows(_ kind: PanelKind, _ list: PanelList? = nil) -> Bool {
        nav.panels.focusedPanel?.content?.kind == kind && (list == nil || nav.panels.focusedPanel?.content?.shownList == list)
    }

    await onePanel()
    window.makeFirstResponder(nil)
    await press("shift+cmd+x", window: window)
    for _ in 0..<12 where !inSearch() { await settle(0.25) }
    let opened = focusedShows(.extensions) && showing(.extensions) == 1 && nav.sidebar == .channel(3) && inSearch(), openedSaid = said()
    await press("c", "a", "m", window: window)
    for _ in 0..<20 where !MarketSmoke.saw("q=cam") { await settle(0.25) }
    check("⇧⌘X opens Extensions in a panel, typing into its search, the middle column as it was", opened && MarketSmoke.saw("q=cam"),
          "\(openedSaid), searched \(MarketSmoke.saw("q=cam"))")

    await press("escape", window: window, gap: 0.4)                        // the field's words cleared, then Tab to the list
    await press("tab", window: window, gap: 0.4)
    let leftField = !inSearch()
    await press("shift+cmd+x", window: window)
    for _ in 0..<12 where !inSearch() { await settle(0.25) }
    check("⇧⌘X in the Extensions panel puts the keys back in its search, and opens no other", leftField && inSearch() && showing(.extensions) == 1,
          "left the field \(leftField), then \(said())")

    // left out of the sidebar: ⇧⌘X from the thread panel brings the one there is forward
    var hidden = configBefore ?? AppConfig()
    hidden.values[SidebarLayout.itemsKey] = .array([.string("today"), .string("board")])
    model.config = hidden
    if let thread = nav.panels.tree.leaves.first(where: { $0.content?.kind == .thread }) { nav.panels.focus(thread.id) }
    await settle(0.6)
    window.makeFirstResponder(nil)
    await press("shift+cmd+x", window: window)
    for _ in 0..<12 where !inSearch() { await settle(0.25) }
    check("⇧⌘X brings the Extensions panel forward when the sidebar doesn't show Extensions", !SidebarLayout(model.config).shows(.extensions)
          && focusedShows(.extensions) && showing(.extensions) == 1 && inSearch(), said())
    model.config = configBefore

    // the sidebar: gg (Today), J onto Needs you and Extensions opens nothing; K back and Return opens Needs you's panel
    await onePanel()
    await press("opt+cmd+1", window: window, gap: 0.6)
    await press("g", "g", window: window, gap: 0.2)
    await press("j", "j", "k", window: window, gap: 0.4)
    let walkedPast = nav.panels.count == 1 && nav.sidebar == .today
    await press("enter", window: window, gap: 1.2)
    let needsOpened = focusedShows(.inbox, .needsYou) && nav.panels.count == 2 && nav.sidebar == .today
    let needsKeys = nav.keysIn == nil && window.firstResponder is NSTableView, needsSaid = said()
    await press("opt+cmd+1", window: window, gap: 0.6)
    await press("g", "g", "j", window: window, gap: 0.3)
    await press("enter", window: window, gap: 1.2)
    check("J and K go onto Needs you and Extensions opening nothing; Return opens Needs you's panel, its list with the keys, and brings it forward again",
          walkedPast && needsOpened && needsKeys && focusedShows(.inbox, .needsYou) && showing(.inbox, .needsYou) == 1 && nav.panels.count == 2,
          "past them \(walkedPast); opened \(needsOpened), keys \(needsKeys) (\(needsSaid)); again \(said())")

    // your own order with Machines and Telemetry: Return on each opens its panel, the Inbox panel's list
    var own = configBefore ?? AppConfig()
    own.values[SidebarLayout.itemsKey] = .array([.string("machines"), .string("usage"), .string("board")])
    model.config = own
    await onePanel()
    await press("opt+cmd+1", window: window, gap: 0.6)
    await press("g", "g", window: window, gap: 0.3)
    await press("enter", window: window, gap: 1.2)
    let machines = focusedShows(.inbox, .machines)
    await press("opt+cmd+1", window: window, gap: 0.6)
    await press("g", "g", "j", window: window, gap: 0.3)
    await press("enter", window: window, gap: 1.2)
    let title = window.title
    check("Machines and Telemetry open as Inbox panels showing them, Telemetry's title its panel's, not the window's",
          machines && focusedShows(.inbox, .usage) && showing(.inbox, .machines) == 1 && showing(.inbox, .usage) == 1
          && nav.sidebar == .channel(3) && !title.contains("Telemetry"),
          "machines \(machines), then \(said()), window title \(title.debugDescription)")
    model.config = configBefore

    // What goes here? offers the six lists, Inbox's beside it: 8 is Needs you, 9 Machines, "tele" Return Telemetry,
    // "pinn" Return Pinned (MB-624) and "workf" Return Workflows (FLOW-6)
    await onePanel()
    var chosen: [String] = []
    for keys in [["8"], ["9"], ["t", "e", "l", "e", "enter"], ["p", "i", "n", "n", "enter"], ["w", "o", "r", "k", "f", "enter"]] {
        nav.panels.open(nil)
        await settle(0.8)
        let asking = nav.panels.focused
        for k in keys { await press(k, window: window, gap: 0.2) }
        await settle(0.6)
        chosen.append(nav.panels.tree.leaves.first { $0.id == asking }?.content?.label ?? "nothing")
    }
    check("What goes here? offers Needs you, Machines, Telemetry, Pinned and Workflows beside Inbox",
          chosen == ["Needs you", "Machines", "Telemetry", "Pinned", "Workflows"], "\(chosen)")
    await onePanel()
}

/// The stand-in core's answers for a project's panel (James, thread 2141 [15646]): you, the project PFE and its cards
/// (held back while `hold` says so), a card's own, ERR's board failing, and nothing else; as the typed calls answer.
func projectAnswer(_ method: String, _ path: String, hold: Locked<Bool>) async -> (Int, Data) {
    // days around today, so the Roadmap has bars to draw (google.type.Date)
    let day = { (offset: Int) -> [String: Any] in
        let c = Calendar.current.dateComponents([.year, .month, .day], from: Date(timeIntervalSinceNow: Double(offset) * 86_400))
        return ["year": c.year ?? 0, "month": c.month ?? 0, "day": c.day ?? 0]
    }
    func card(_ n: Int, _ title: String, _ state: String, _ category: String, rank: String, level: String = "task", parent: Int? = nil,
              from: Int, to: Int) -> [String: Any] {
        let work: [String: Any] = ["start": day(from), "target": day(to), "owner": TypedJSON.id("mem", 5), "ready": true]
        if level == "epic" { return TypedJSON.epic(n, title, state, category, rank: rank, work: work) }
        return TypedJSON.task(n, title, state, category, rank: rank, work: work, extra: parent.map { ["epic": TypedJSON.id("epic", $0)] } ?? [:])
    }
    let tasks = [card(12, "Ship the Singapore relay", "In progress", "active", rank: "a", parent: 21, from: -10, to: 6),
                 card(13, "Relay costs on the dashboard", "Todo", "todo", rank: "b", parent: 21, from: 4, to: 18),
                 card(14, "Cost guard for stuck streams", "Todo", "todo", rank: "c", parent: 22, from: 12, to: 30),
                 card(15, "Relay registry picks by latency", "In review", "review", rank: "d", parent: 21, from: -6, to: 2),
                 card(11, "Relays for the editors' Macs", "Done", "done", rank: "e", parent: 22, from: -24, to: -9)]
    let epics = [card(21, "Relays near every editor", "In progress", "active", rank: "f", level: "epic", from: -14, to: 24),
                 card(22, "Costs we can see", "Todo", "todo", rank: "g", level: "epic", from: -24, to: 40)]
    let linked = TypedJSON.linked(epics: [TypedJSON.epicSummary(21, "Relays near every editor", "In progress", "active"),
                                          TypedJSON.epicSummary(22, "Costs we can see", "Todo", "todo")],
                                  projects: [TypedJSON.projectSummary(1, key: "PFE", title: "Pointman for Editors")])
    let bare = path.split(separator: "?").first.map(String.init) ?? path
    if path.hasSuffix("/me") {
        return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
    }
    if method == "GET", bare == TypedJSON.path("/projects") {
        if path.contains("archived=true") { return (200, Data("{}".utf8)) }          // none archived (ListProjects' query)
        return (200, TypedJSON.data(["projects": [TypedJSON.project(1, key: "PFE", title: "Pointman for Editors")], "linked": linked]))
    }
    for (list, items) in [("tasks", tasks), ("epics", epics)] where method == "GET" && bare == TypedJSON.path("/" + list) {
        if path.contains("project=ERR") {
            return (500, Data(#"{"error": {"code": "internal", "message": "The board couldn't be read."}}"#.utf8))
        }
        guard path.contains("project=PFE") else { return (200, Data("{}".utf8)) }
        while hold.withLock({ $0 }) { try? await Task.sleep(for: .milliseconds(100)) }
        return (200, TypedJSON.data([list: items, "linked": linked]))
    }
    if method == "GET", ["/posts", "/moves", "/sprints", "/milestones"].contains(where: { bare == TypedJSON.path($0) }) {
        return (200, Data("{}".utf8))
    }
    for (level, items) in [("task", tasks), ("epic", epics)] where method == "GET" && bare.hasPrefix(TypedJSON.path("/\(level)s/")) {
        let name = String(bare.dropFirst(TypedJSON.path("/\(level)s/").count))
        if let item = items.first(where: { $0["id"] as? String == name || $0["ref"] as? String == name }) {
            return (200, TypedJSON.data([level: item, "linked": linked]))
        }
    }
    return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
}

/// 13d. A project picked in the sidebar opens its board in a Project panel (James, thread 2141 [15646]), as a thread
/// picked in the list goes: K onto a project opens nothing; Return puts its board in the thread panel's place, the
/// middle column as it was, with the keys on its cards once they're drawn (↓ and Return open a card beside the board);
/// Return on it again from another panel brings it forward rather than opening another; a thread picked next takes the
/// place back. With KEYS_SMOKE_SHOTS set, the flow by day and by night.
@MainActor func projectPanelChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("projects: an API", false); return }
    let configBefore = model.config
    let sent = Locked<[String]>([]), hold = Locked(false)
    BoardV1.answer(api, with: StubTransport { method, path, _ in
        sent.withLock { $0.append("\(method) \(path)") }
        return await projectAnswer(method, path, hold: hold)
    })
    _ = try? await model.workspaceID(BoardV1(api))
    var own = configBefore ?? AppConfig()
    own.values[SidebarLayout.itemsKey] = .array([.string("today"), .string("projects"), .string("board")])
    model.config = own
    await model.projects.loadProjects(api, ws: "ws_1")
    UserDefaults.standard.set(ProjectView.board.rawValue, forKey: "projectView")   // the Roadmap (zoomChecks) leaves it on the Timeline
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    window.makeFirstResponder(nil)
    await settle(1.0)
    let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] != nil
    let board = PanelContent(kind: .project, project: "PFE")
    func said() -> String {
        let panels = nav.panels.tree.leaves.map { $0.content?.project ?? $0.content?.label ?? "·" }
        let focused = nav.panels.focusedPanel?.content?.project ?? nav.panels.focusedPanel?.content?.label ?? "-"
        let responder = window.firstResponder.map { "\(type(of: $0))" } ?? "nil"
        return "sidebar \(String(describing: nav.sidebar)), thread \(String(describing: nav.thread)), panels \(panels), focused \(focused), keys in \(String(describing: nav.keysIn)), first responder \(responder)"
    }

    /// ⌥⌘1, then until the sidebar has the keys: a panel's list opened just before can take them a beat later (its ask,
    /// answered once it's drawn), and K and Return then went to it
    @MainActor func toSidebar() async {
        for _ in 0..<3 {
            await press("opt+cmd+1", window: window, gap: 0.6)
            for _ in 0..<8 where nav.keysIn != .sidebar { await settle(0.25) }
            if nav.keysIn == .sidebar { return }
        }
    }

    // K from c3: Board's heading, then PFE, opening nothing; Return: its board in the thread's place, the keys on its cards
    await toSidebar()
    await press("k", "k", window: window, gap: 0.4)
    let pointedOnly = nav.panels.count == 1 && nav.panels.focusedPanel?.content == .thread(100) && nav.sidebar == .channel(3)
    let pointedSaid = said()
    if shots { await projectShoot("project-flow-pointed", window) }
    hold.withLock { $0 = true }
    await press("enter", window: window, gap: 0.8)
    let opened = nav.panels.count == 1 && nav.panels.focusedPanel?.content == board && nav.thread == nil && nav.sidebar == .channel(3)
    let openedSaid = said()
    if shots { await projectShoot("project-flow-loading", window) }
    hold.withLock { $0 = false }
    for _ in 0..<20 where model.projects.boards["PFE"] == nil { await settle(0.25) }
    await settle(0.8)
    let asked = nav.boardFocus, keysOut = nav.keysIn == nil
    check("K onto a project in the sidebar opens nothing; Return opens its board in the thread panel's place, the middle column as it was",
          pointedOnly && opened && keysOut, "pointed: \(pointedSaid); opened: \(openedSaid); then \(said())")
    await press("down", window: window, gap: 0.4)
    await press("enter", window: window, gap: 0.4)
    @MainActor func cardAsked() -> Bool {
        sent.withLock { $0 }.contains { r in r.hasPrefix("GET") && (11...15).contains { r.hasSuffix(TypedJSON.path("/tasks/task_\($0)")) } }
    }
    for _ in 0..<12 where !cardAsked() { await settle(0.25) }
    await settle(0.8)
    check("the board's cards have the keys once drawn: ↓ and Return open a card beside the board", !asked && cardAsked(),
          "ask left \(asked), card asked \(cardAsked()), \(said()), sent \(sent.withLock { $0 }.filter { $0.contains("/tasks/") })")
    if shots { await projectShoot("project-flow-card", window) }
    await press("escape", window: window, gap: 0.4)

    // from another panel, Return on PFE again: its panel brought forward, no other
    nav.openList(.inbox)
    await settle(1.0)
    for _ in 0..<12 where nav.panelListFocus { await settle(0.25) }       // its list's ask answered
    await settle(0.5)
    let inboxFocused = nav.panels.focusedPanel?.content?.kind == .inbox
    await toSidebar()
    await press("k", "k", window: window, gap: 0.4)
    await press("enter", window: window, gap: 0.8)
    let projects = nav.panels.tree.leaves.filter { $0.content?.kind == .project }.count
    check("Return on a project whose panel is open brings that panel forward, opening no other",
          inboxFocused && nav.panels.count == 2 && projects == 1 && nav.panels.focusedPanel?.content == board, said())

    // a thread picked in the list next: back in that panel's place
    let place = nav.panels.focused
    nav.show(thread: 101)
    await settle(0.8)
    check("a thread picked in the list next takes the board's place back",
          nav.panels.tree.panel(place)?.content == .thread(101) && nav.panels.count == 2
          && !nav.panels.tree.leaves.contains { $0.content?.kind == .project }, said())

    // the Roadmap (2141 [16126]): K K K from c3 onto its row opens nothing; Return opens it in the thread's place, in the
    // window as it was (no layout of its own), and it leaves a project's board on Board
    await toSidebar()
    await press("k", "k", "k", window: window, gap: 0.4)
    let roadmapPointed = nav.panels.count == 2 && nav.panels.tree.panel(place)?.content == .thread(101)
    await press("enter", window: window, gap: 1.0)
    for _ in 0..<20 where model.projects.boards["PFE"] == nil { await settle(0.25) }
    await settle(0.8)
    check("K onto the Roadmap opens nothing; Return opens it as a panel in the thread's place, the middle column as it was",
          roadmapPointed && nav.panels.focused == place && nav.panels.focusedPanel?.content == .roadmap && nav.panels.count == 2
          && nav.sidebar == .channel(3) && nav.thread == nil, said())
    if shots { await projectShoot("roadmap-flow-opened", window) }
    nav.panels.open(board)                                                // a project's board beside it
    await settle(1.5)
    check("the Roadmap beside a project's board leaves that board on Board (each keeps its own view)",
          nav.panels.tree.leaves.contains { $0.content == .roadmap } && nav.panels.tree.leaves.contains { $0.content == board }
          && UserDefaults.standard.string(forKey: "projectView") == ProjectView.board.rawValue,
          "\(said()), projectView \(UserDefaults.standard.string(forKey: "projectView") ?? "none")")
    if shots { await projectShoot("roadmap-beside-board", window) }

    while nav.panels.count > 1, let other = nav.panels.tree.leaves.first(where: { $0.content?.kind != .thread }) { nav.panels.close(other.id) }
    nav.show(thread: 100)
    model.config = configBefore
    await settle(0.6)
}

/// A window by day, then by night, into KEYS_SMOKE_SHOTS as `<name>-day.png` and `-night.png`.
@MainActor func projectShoot(_ name: String, _ window: NSWindow) async {
    guard let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
    let theme = UserDefaults.standard.string(forKey: Look.key), appearance = window.appearance
    for (look, named) in [("day", NSAppearance.Name.aqua), ("night", .darkAqua)] {
        UserDefaults.standard.set(look, forKey: Look.key)
        ActiveLook.shared.reload()
        window.appearance = NSAppearance(named: named)
        await settle(0.9)
        if let image = capture(window), let dest = CGImageDestinationCreateWithURL(
            URL(fileURLWithPath: shots).appendingPathComponent("\(name)-\(look).png") as CFURL, "public.png" as CFString, 1, nil) {
            CGImageDestinationAddImage(dest, image, nil)
            CGImageDestinationFinalize(dest)
        }
    }
    UserDefaults.standard.set(theme, forKey: Look.key)
    ActiveLook.shared.reload()
    window.appearance = appearance
    await settle(0.4)
}

/// A stand-in core that takes each connection and never answers: core's list of projects (asked outside the generated
/// client) stays loading, as on a slow network.
final class SilentCore: @unchecked Sendable {
    private let listener: NWListener
    private let lock = NSLock()
    private var held: [NWConnection] = []

    var port: UInt16 { listener.port?.rawValue ?? 0 }

    init?() {
        guard let l = try? NWListener(using: .loopbackTCP) else { return nil }
        listener = l
        listener.newConnectionHandler = { [self] c in
            c.start(queue: .global())
            lock.withLock { held.append(c) }
        }
        listener.start(queue: .global())
    }

    func stop() {
        listener.cancel()
        lock.withLock {
            for c in held { c.cancel() }
            held = []
        }
    }
}

/// Renders of a project's board in its panel (James, thread 2141 [15646]: "the loading screen for projects always goes
/// grey"), by day and by night into KEYS_SMOKE_SHOTS: the Roadmap loading, core's list of projects loading, the board
/// loading, loaded, its board failing, a project core hasn't got, beside a thread, and the Roadmap beside it ([16126]). A window of its own on a core that never answers
/// what isn't the generated client's, so the first loading stays.
@MainActor func projectPanelShots(model base: AppModel) async {
    guard ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] != nil else { return }
    guard let silent = SilentCore() else { check("the project shots' silent core started", false); return }
    for _ in 0..<50 where silent.port == 0 { await settle(0.1) }
    let api = API(baseURL: URL(string: "http://127.0.0.1:\(silent.port)")!, token: "keys-smoke-projects")
    let hold = Locked(true)
    BoardV1.answer(api, with: StubTransport { method, path, _ in await projectAnswer(method, path, hold: hold) })
    let model = AppModel(api: api)
    model.me = base.me
    model.members = base.members
    model.channels = base.channels
    model.channelCache = base.channelCache
    model.threadCache = base.threadCache
    var config = AppConfig(version: 1)
    config.values[SidebarLayout.itemsKey] = .array([.string("today"), .string("projects"), .string("board")])
    model.config = config
    _ = try? await model.workspaceID(BoardV1(api))
    await model.projects.loadProjects(api, ws: "ws_1")
    let nav = Navigator()
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    let window = SmokeWindow(contentRect: NSRect(x: -9000, y: 200, width: 1400, height: 860),
                             styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("project-shots")      // not "main": PanelKeys leaves it alone
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: Zoomed(minSize: CGSize(width: 900, height: 560)) {
        MainWindow().environment(model).environment(nav).lookScheme()
    })
    window.orderFrontRegardless()
    await settle(1.5)
    func open(_ key: String) { nav.show(project: key) }

    nav.showRoadmap()                                                // the Roadmap, its boards held back (2141 [16126])
    await settle(1.5)
    await projectShoot("roadmap-loading", window)
    open("PFE")
    await settle(1.5)
    await projectShoot("project-loading-list", window)               // core's list of projects not in yet
    model.connectedProjects.take([ConnectedProject(key: "PFE", name: "Pointman for Editors", source: .native),
                                  ConnectedProject(key: "ERR", name: "Errand", source: .native)])
    await settle(1.0)
    await projectShoot("project-loading-board", window)              // the list in, the board not yet
    hold.withLock { $0 = false }
    for _ in 0..<20 where model.projects.boards["PFE"] == nil { await settle(0.25) }
    await projectShoot("project-loaded", window)
    open("ERR")
    await settle(1.5)
    await projectShoot("project-failed", window)
    open("ZZZ")
    await settle(1.5)
    await projectShoot("project-unknown", window)
    open("PFE")
    nav.panels.open(.thread(101))
    await settle(1.5)
    await projectShoot("project-beside-thread", window)
    nav.showRoadmap()                                                // in the thread's place, beside the project's board
    await settle(2.0)
    await projectShoot("roadmap-loaded", window)
    window.orderOut(nil)
    window.contentView = nil
    silent.stop()
    await settle(0.5)
}

/// Core for the marketplace checks: StubTransport's answers, and each catalogue add's body kept (its JSON, keys sorted).
struct SmokeBodyStub: ClientTransport {
    let bodies: Locked<[String]>
    let answer: @Sendable (_ method: String, _ path: String) async throws -> (Int, Data)

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let path = baseURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).isEmpty
            ? request.path ?? "" : baseURL.path + (request.path ?? "")
        if operationID == "createExtension", let body, let data = try? await Data(collecting: body, upTo: 1 << 16),
           let value = try? JSONSerialization.jsonObject(with: data),
           let sorted = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) {
            bodies.withLock { $0.append(String(decoding: sorted, as: UTF8.self)) }
        }
        let (status, data) = try await answer(request.method.rawValue, path)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

/// This Mac's node from the download (James, thread 9793 [12816]: "Operation not permitted" on its switch): an app
/// outside Applications (macOS's translocated copy, the disk image, Downloads; MB-557) says to open it from Applications and
/// asks macOS for nothing; one in Applications goes on. Fake bundles carrying the node, so nothing registers.
@MainActor func thisMacDownloadChecks(model: AppModel) async {
    let root = URL(filePath: NSTemporaryDirectory()).appending(path: "smoke-thismac")
    try? FileManager.default.removeItem(at: root)
    defer { try? FileManager.default.removeItem(at: root) }
    func app(_ path: String) -> URL {
        let bundle = root.appending(path: path)
        let program = ThisMacNode.program(in: bundle), plist = ThisMacNode.plist(in: bundle)
        for dir in [program, plist] { try? FileManager.default.createDirectory(at: dir.deletingLastPathComponent(), withIntermediateDirectories: true) }
        FileManager.default.createFile(atPath: program.path, contents: Data("#!/bin/sh\nexit 0\n".utf8), attributes: [.posixPermissions: 0o755])
        FileManager.default.createFile(atPath: plist.path, contents: Data("<plist/>".utf8))
        return bundle
    }
    let put = app("Applications/Pointman.app"), translocated = app("AppTranslocation/7A1B2C3D/d/Pointman.app")
    let folders = [root.appending(path: "Applications")]
    let inPut = ThisMacNode.inApplications(put, folders: folders), inTranslocated = ThisMacNode.inApplications(translocated, folders: folders)
    check("an app in Applications registers its node; anywhere else, macOS's translocated copy of one included, it doesn't",
          ThisMacNode.carries(put) && inPut && !inTranslocated,
          "carried \(ThisMacNode.carries(put)), put \(inPut), translocated \(inTranslocated)")
    guard let api = model.api else { check("This Mac from the download says to move Pointman first", false, "no API"); return }
    let node = ThisMacNode(bundle: translocated)
    await node.turnOn(api: api, name: "smoke", pin: .this("ab"))
    // the first time on a Mac, register() says "Operation not permitted" as it makes the item and waits for your OK
    // (thread 9793 [13240]): that's waiting, not a no, and a setup that fails leaves a waiting item in place
    let waitingIsNotANo = !ThisMacNode.registerRefused(.requiresApproval) && !ThisMacNode.registerRefused(.enabled)
        && ThisMacNode.registerRefused(.notFound) && ThisMacNode.registerRefused(.notRegistered)
    let onlyARunningJobGoes = ThisMacNode.takesOutAfterFailing(.enabled) && !ThisMacNode.takesOutAfterFailing(.requiresApproval)
        && !ThisMacNode.takesOutAfterFailing(.notFound) && !ThisMacNode.takesOutAfterFailing(.notRegistered)
    check("register's \"Operation not permitted\" with its item waiting for your OK isn't a no, and a failed setup takes out only a running job",
          waitingIsNotANo && onlyARunningJobGoes, "waiting isn't a no \(waitingIsNotANo), only a running job goes \(onlyARunningJobGoes)")
    check("turned on outside Applications, This Mac says to open Pointman from Applications",
          node.problem == ThisMacNode.moveFirst && !node.problemIsLoginItems, "problem \(node.problem ?? "none")")
}

/// This Mac's node on by default (James, thread 1018 [13711]). At launch it turns on as the switch does, unless the
/// build doesn't carry it, it's on or waiting for Login Items already, a node is set up here (agent.toml), app.mac.node is
/// off for this Mac, or the app runs outside Applications. It's tried once a launch. Its name is the Mac's, cut to 32 and
/// numbered on core's 409, and the switch's setting goes on this Mac's own layer. Nothing registers: the decision is
/// checked as it's made, and the setting against a stand-in core. KEYS_SMOKE_SHOTS gets Settings › This Mac and the
/// Login Items prompt, day and night.
@MainActor func thisMacOnByDefaultChecks(model: AppModel) async {
    typealias N = ThisMacNode
    func at(carried: Bool = true, _ status: N.Status = .off, setUp: Bool = false, wanted: Bool = true,
            download: Bool = false) -> N.AtLaunch {
        N.atLaunch(carried: carried, status: status, setUpHere: setUp, wanted: wanted, inApplications: !download)
    }
    let decided: [(String, N.AtLaunch, N.AtLaunch)] = [
        ("a new Mac", at(), .turnOn),
        ("its job running with no agent.toml (the app quit mid-setup)", at(.on), .turnOn),
        ("a build without the node", at(carried: false), .nothing),
        ("a build without the node, by its status", at(.notCarried), .nothing),
        ("on already", at(.on, setUp: true), .nothing),
        ("waiting for Login Items", at(.needsApproval), .waitForLoginItems),
        ("opted out", at(wanted: false), .nothing),
        ("opted out, waiting for Login Items", at(.needsApproval, wanted: false), .nothing),
        ("set up by pointman init", at(setUp: true), .nothing),
        ("outside Applications", at(download: true), .moveFirst),
        ("outside Applications, opted out", at(wanted: false, download: true), .nothing),
    ]
    let wrong = decided.filter { $0.1 != $0.2 }.map { "\($0.0): \($0.1), not \($0.2)" }
    check("at launch the node turns on for a new Mac: not without it in the build, on or waiting already, set up by pointman init, opted out, or outside Applications",
          wrong.isEmpty, wrong.joined(separator: "; "))
    // a new Pointman over the old one, or a node launchd won't run: registered again once (MB-557; the flows are
    // MessageBoardMacTests' ThisMacNodeHealTests)
    let old = "202610190213", new = "202610190752", refused = LaunchdJob.failed, running = LaunchdJob(running: true)
    func heal(_ status: N.Status = .on, setUp: Bool = true, for registered: String? = new, said: LaunchdJob? = running,
              gaveUp: Bool = false) -> N.Heal {
        N.heal(carried: status != .notCarried, status: status, setUpHere: setUp, inApplications: true,
               bundle: URL(filePath: "/Applications/Pointman.app"), build: new, registeredFor: registered, job: said, gaveUp: gaveUp)
    }
    let heals: [(String, N.Heal, N.Heal)] = [
        ("on, registered by an older build", heal(for: old), .reRegister(.newBuild)),
        ("on, never recorded", heal(for: nil), .reRegister(.newBuild)),
        ("on, this build's, running", heal(), .nothing),
        ("on, this build's, launchd refuses it", heal(said: refused), .reRegister(.notRunning)),
        ("still refused after registering again", heal(said: refused, gaveUp: true), .tell),
        ("running another copy's node", heal(said: LaunchdJob(running: true, program: "/Users/j/Downloads/Pointman.app/Contents/MacOS/pointman-node")),
         .reRegister(.otherCopy)),
        ("running this copy's node", heal(said: LaunchdJob(running: true, program: "/Applications/Pointman.app/Contents/MacOS/pointman-node")),
         .nothing),
        ("off", heal(.off, for: old, said: refused), .nothing),
        ("off, set up by pointman init", heal(.off, for: nil, said: refused), .nothing),
        ("waiting for Login Items", heal(.needsApproval, for: old, said: refused), .nothing),
        ("a build without the node", heal(.notCarried, for: old, said: refused), .nothing),
    ]
    let wrongHeals = heals.filter { $0.1 != $0.2 }.map { "\($0.0): \($0.1), not \($0.2)" }
    check("the node's job is registered again for a new build or when launchd won't run it, once, and only with This Mac on",
          wrongHeals.isEmpty, wrongHeals.joined(separator: "; "))

    // a fake bundle carrying the node, and a stand-in agent.toml (never this Mac's own)
    let root = URL(filePath: NSTemporaryDirectory()).appending(path: "smoke-nodeon")
    try? FileManager.default.removeItem(at: root)
    defer { try? FileManager.default.removeItem(at: root) }
    let bundle = root.appending(path: "Applications/Pointman.app")
    for file in [N.program(in: bundle), N.plist(in: bundle)] {
        try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    }
    FileManager.default.createFile(atPath: N.program(in: bundle).path, contents: Data("#!/bin/sh\nexit 0\n".utf8),
                                   attributes: [.posixPermissions: 0o755])
    FileManager.default.createFile(atPath: N.plist(in: bundle).path, contents: Data("<plist/>".utf8))
    let toml = root.appending(path: "config/pointman/agent.toml")
    let node = N(bundle: bundle, toml: toml, applications: [root.appending(path: "Applications")])
    let once = [node.firstAtLaunch(), node.firstAtLaunch(), node.firstAtLaunch()]
    check("on at launch is tried once a launch", once == [true, false, false], "\(once)")
    let fresh = node.atLaunch(wanted: true), optedOut = node.atLaunch(wanted: false)
    try? FileManager.default.createDirectory(at: toml.deletingLastPathComponent(), withIntermediateDirectories: true)
    FileManager.default.createFile(atPath: toml.path, contents: Data("server = \"http://127.0.0.1:9\"\ntoken = \"t\"\n".utf8))
    let setUp = node.atLaunch(wanted: true)
    if let api = model.api {
        await node.startAtLaunch(api: api, name: "smoke", pin: .this("ab"), wanted: true)       // set up: left alone
    }
    check("This Mac with no agent.toml turns on at launch; with one (pointman init's) it's left as it is, and so is one opted out",
          fresh == .turnOn && optedOut == .nothing && setUp == .nothing && node.problem == nil && !node.busy && node.status == .off,
          "fresh \(fresh), opted out \(optedOut), set up \(setUp), problem \(node.problem ?? "none"), status \(node.status)")
    try? FileManager.default.removeItem(at: toml)

    // its name: the Mac's, as a machine's is written, at most 32; on core's 409 the next number, to -9
    let names: [(String?, String)] = [
        ("James\u{2019}s MacBook Air", "jamess-macbook-air"), ("James's Mac mini", "jamess-mac-mini"), ("Café Studio", "cafe-studio"),
        ("The Very Long Name Of A Shared Studio Mac Pro", "the-very-long-name-of-a-shared-s"),
        ("abcdefghij abcdefghij abcdefghi xyz", "abcdefghij-abcdefghij-abcdefghi"), ("  ", "mac"), (nil, "mac"),
    ]
    let misnamed = names.filter { N.suggestedName($0.0) != $0.1 }.map { "\($0.0 ?? "nil") → \(N.suggestedName($0.0))" }
    check("This Mac's name is its own, lowercased, apostrophes and accents dropped, cut to 32", misnamed.isEmpty,
          misnamed.joined(separator: "; "))
    /// the name taken after `k` machine_exists answers, and every name asked for
    func taken(_ k: Int, code: String = "machine_exists") async -> (String, [String]) {
        var asked: [String] = []
        do {
            let (got, _) = try await N.numbered("jamess-macbook-air") { (name: String) -> Int in
                asked.append(name)
                if asked.count <= k { throw N.Problem("A machine called \(name) is in this workspace already.", code: code) }
                return 1
            }
            return (got, asked)
        } catch {
            return ("refused: \(LoadFailure(error).message)", asked)
        }
    }
    let first = await taken(0), second = await taken(1), ninth = await taken(8), none = await taken(9)
    let other = await taken(1, code: "machine_limit")
    let long = N.withNumber(String(repeating: "a", count: 32), 9), dashed = N.withNumber("abcdefghij-abcdefghij-abcdefg-xyz", 2)
    check("a name core says is taken (409 machine_exists) gets -2 to -9, within 32; past -9, or any other no, it stops",
          first.0 == "jamess-macbook-air" && second.0 == "jamess-macbook-air-2" && ninth.0 == "jamess-macbook-air-9"
          && ninth.1.count == 9 && none.0.hasPrefix("refused:") && none.1.count == 9 && other.1.count == 1
          && long.count == 32 && long.hasSuffix("aaa-9") && dashed == "abcdefghij-abcdefghij-abcdefg-2",
          "\(first.0), \(second.0), \(ninth.0) after \(ninth.1.count), \(none.0) after \(none.1.count), other no after \(other.1.count), \(long) (\(long.count)), \(dashed)")

    // the setting: listed in settings/app.toml as AppConfig reads it, and its change on this Mac's own layer
    var listed = "not in settings/app.toml"
    if let folder = Bundle.main.url(forResource: "settings", withExtension: nil),
       let text = try? String(contentsOf: folder.appending(path: "app.toml"), encoding: .utf8),
       case .array(let all)? = (try? TOML.parse(text))?["setting"] {
        for case .table(let t) in all {
            if case .string(AppConfig.macNodeKey)? = t["key"], case .string(let type)? = t["type"], case .bool(let on)? = t["default"] {
                listed = "\(type) \(on)"
            }
        }
    }
    let c = AppConfig(values: [AppConfig.macNodeKey: .bool(false)], device: "studio",
                      from: [AppConfig.macNodeKey: "app.toml", AppConfig.vimKey: "app.toml"])
    check("app.mac.node is a bool, on by default, and its change goes on this Mac's own layer whatever file it reads from; other settings keep theirs",
          listed == "bool true" && AppConfig.reads[AppConfig.macNodeKey]?(AppConfig()) == .bool(true)
          && !c.macNode && c.layer(AppConfig.macNodeKey) == "studio" && c.layer(AppConfig.vimKey) == nil
          && AppConfig().layer(AppConfig.macNodeKey) == nil,
          "listed \(listed), layer \(c.layer(AppConfig.macNodeKey) ?? "every device"), vim's \(c.layer(AppConfig.vimKey) ?? "every device")")
    guard let core = await SidebarCore.start(names: [:], device: "studio"), let bare = await SidebarCore.start(names: [:]) else {
        check("This Mac's setting against a stand-in core", false, "the stand-in core didn't start")
        return
    }
    defer {
        core.stop()
        bare.stop()
    }
    let mine = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:\(core.port)")!, token: "keys-smoke-nodeon"))
    await mine.refreshConfig(force: true)
    let same = await mine.setMacNode(true), off = await mine.setMacNode(false)
    let put = core.saves.last, sent = (put?["values"] as? [String: Any])?[AppConfig.macNodeKey] as? Bool
    check("This Mac's switch turned off saves app.mac.node = false on this Mac's own layer (on: studio); on, as it reads already, sends nothing",
          same == nil && off == nil && core.saves.count == 1 && put?["on"] as? String == "studio" && sent == false
          && mine.config?.macNode == false,
          "said \(same ?? "nil")/\(off ?? "nil"), saves \(core.saves.count), on \(put?["on"] ?? "none"), sent \(sent.map(String.init) ?? "none")")
    let unnamed = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:\(bare.port)")!, token: "keys-smoke-nodeon"))
    await unnamed.refreshConfig(force: true)
    let unsent = await unnamed.setMacNode(false)
    check("with no name for this device from core, the switch's setting isn't sent (it would go to every device)",
          unsent != nil && bare.saves.isEmpty && unnamed.config?.macNode == true, "said \(unsent ?? "nil"), saves \(bare.saves.count)")

    guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
    let thisMac = MyDevice(id: "dev_1", name: "James's MacBook Air", key: "BMac", fingerprint: "CA7B-1CD5-F5D4-94AD",
                           current: true, state: .root, kind: "desktop")
    mine.myDevices = [thisMac]
    unnamed.myDevices = [thisMac]
    func shoot(_ name: String, size: CGSize, titled: Bool, _ view: some View) async {
        let looks: [(String, NSAppearance.Name)] = [("day", .aqua), ("night", .darkAqua)]
        for (look, appearance) in looks {
            let window = NSWindow(contentRect: CGRect(x: -9000, y: 300, width: size.width, height: size.height),
                                  styleMask: titled ? [.titled] : [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: appearance)
            window.backgroundColor = .windowBackgroundColor
            window.contentView = NSHostingView(rootView: view)
            window.orderFrontRegardless()
            await settle(1.0)
            if let image = capture(window), let dest = CGImageDestinationCreateWithURL(
                URL(fileURLWithPath: dir).appendingPathComponent("\(name)-\(look).png") as CFURL, "public.png" as CFString, 1, nil) {
                CGImageDestinationAddImage(dest, image, nil)
                CGImageDestinationFinalize(dest)
            }
            window.orderOut(nil)
        }
    }
    let shown = N(bundle: bundle, toml: toml)
    await shoot("this-mac", size: CGSize(width: 620, height: 300), titled: true,
                Form { ThisMacSection(node: shown) }.formStyle(.grouped).environment(unnamed))
    await shoot("this-mac-off", size: CGSize(width: 620, height: 300), titled: true,
                Form { ThisMacSection(node: shown) }.formStyle(.grouped).environment(mine))
    await shoot("login-items", size: CGSize(width: 460, height: 190), titled: false, LoginItemsPrompt(node: shown) {})
}

/// The App Sandbox's settings carried over once (James, thread 1018 [13712]: out of the sandbox, UserDefaults reads
/// ~/Library/Preferences): the container's keys this Mac hasn't got, not one set since, and only the first time. In a
/// home and a defaults suite of its own, never the real container.
func leftTheSandboxCheck() {
    let home = FileManager.default.temporaryDirectory.appending(path: "left-sandbox-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: home) }
    let bundle = "ai.aurelio.keyssmoke.left"
    let file = LeftTheSandbox.containerSettings(home: home, bundle: bundle)
    try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    let kept: [String: Any] = ["appZoom": 1.25, "look": "pulse", "machinesSeenAt": 5.0]
    _ = try? PropertyListSerialization.data(fromPropertyList: kept, format: .binary, options: 0).write(to: file)
    let suite = "ai.aurelio.keyssmoke.left.\(UUID().uuidString)"
    guard let defaults = UserDefaults(suiteName: suite) else { check("the sandbox's settings carried over once", false, "no suite"); return }
    defer { defaults.removePersistentDomain(forName: suite) }
    defaults.set("blacklight", forKey: "look")                               // set since: it stays
    let first = LeftTheSandbox.carryOver(into: defaults, domain: suite, home: home, bundle: bundle)
    let second = LeftTheSandbox.carryOver(into: defaults, domain: suite, home: home, bundle: bundle)
    check("the sandbox's settings carried over once: the keys this Mac hasn't got, not one set since",
          first == ["appZoom", "machinesSeenAt"] && second.isEmpty && defaults.double(forKey: "appZoom") == 1.25
          && defaults.string(forKey: "look") == "blacklight" && defaults.bool(forKey: LeftTheSandbox.doneKey),
          "first \(first), second \(second), look \(defaults.string(forKey: "look") ?? "none")")
}

/// The console's link goes to the browser, never a page panel (James, thread 9793 [12814]: on the sign-in screen the
/// panel was out of sight, so Open console.pointman.ai did nothing): `handle` says no, and openURL's caller gives it to
/// the system.
@MainActor func consoleLinkCheck(nav: Navigator) {
    let panels = nav.panels.tree.leaves.count
    let kept = nav.handle(AccountsConfig.console)
    check("the console's link goes to the browser, never a page panel", !kept && nav.panels.tree.leaves.count == panels,
          "handled in the app \(kept), panels \(panels) → \(nav.panels.tree.leaves.count)")
}

/// Core for the replies' checks: a side thread's posts, a reply (its body kept), follows and reads, each request noted.
struct ReplySmokeStub: ClientTransport {
    let sent: Locked<[String]>
    let bodies: Locked<[String]>
    let answer: @Sendable (_ method: String, _ path: String) -> (Int, Data)

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let path = baseURL.path + (request.path ?? "")
        sent.withLock { $0.append("\(request.method.rawValue) \(path)") }
        if ["createPost", "createFollow"].contains(operationID), let body,   // compact, keys sorted
           let data = try? await Data(collecting: body, upTo: 1 << 16),
           let value = try? JSONSerialization.jsonObject(with: data),
           let sorted = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) {
            bodies.withLock { $0.append(String(decoding: sorted, as: UTF8.self)) }
        }
        let (status, data) = answer(request.method.rawValue, path)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

/// Replies and side threads by keys (docs/dev/replies.md; keyboard-only, 5179 [5994]): Return on a post opens its side
/// thread beside the thread, typing into its reply box, and a reply there goes in that side thread; Q quotes a post in
/// the thread itself; F follows a post's side thread.
/// /spawn's suggestions take Tab in the reply box (MB-403, AP5; the Mac is keyboard-first): the first suggestion for the
/// word being typed goes in, the `--profile` flag once there's a name (James, thread 7431 [13557]), then an agent profile.
@MainActor func spawnTabChecks(model: AppModel, nav: Navigator, window: NSWindow) async {
    let keptMenu = model.commandMenu, keptAt = model.commandMenuAt, keptList = model.extensions
    model.commandMenu = [BoardCommand(
        name: "spawn", usage: "/spawn <name> [claude|codex] [machine] [~/folder] [--profile <profile>]", summary: "Start a new agent",
        args: [.init(name: "name", hint: "a new handle", choices: nil, optional: nil, rest: nil, prefixes: nil, choicesBy: nil),
               .init(name: "type", hint: nil, choices: ["claude", "codex", "claude:opus"], optional: true, rest: nil,
                     prefixes: nil, choicesBy: nil),
               .init(name: "machine", hint: nil, choices: ["mac-m4"], optional: true, rest: true, prefixes: nil, choicesBy: nil),
               .init(name: "folder", hint: "where it works", choices: [], optional: true, rest: nil, prefixes: ["~", "/"], choicesBy: nil),
               .init(name: "profile", hint: "the agent profile it's made from", choices: ["loupe"], optional: true, rest: nil,
                     prefixes: nil, choicesBy: nil, flag: "--profile")])]
    model.commandMenuAt = Date()
    let profile = #"{"extensions": [{"id": "loupe", "name": "Loupe", "version": "0.3.0", "kind": "KIND_PROFILE", "adds": ["ADDS_AGENT"], "#
        + #""profile": {"description": "Designer.", "clients": [{"id": "claude"}, {"id": "codex"}], "client": {"id": "claude"}}}]}"#
    model.extensions = (try? BoardV1.decode(Components.Schemas.ListExtensionsResponse.self, from: Data(profile.utf8))).map(BoardV1.Extension.listed)
    nav.replyFocus = true
    await settle(0.6)
    let before = textView(window)?.string ?? ""
    textView(window)?.string = "/spawn ux2 --p"
    await press("r", "tab", window: window)
    let flagTaken = textView(window)?.string ?? "-"
    check("Tab in the reply box takes /spawn's --profile flag", flagTaken == "/spawn ux2 --profile ",
          "text \(flagTaken.debugDescription)")
    await press("l", "tab", window: window)
    let profileTaken = textView(window)?.string ?? "-"
    check("Tab after --profile takes an agent profile", profileTaken == "/spawn ux2 --profile loupe ",
          "text \(profileTaken.debugDescription), extensions \(model.extensions?.count ?? -1)")
    textView(window)?.string = ""
    await press("x", "delete", window: window)                              // the box's text, as the binding has it
    textView(window)?.string = before
    model.commandMenu = keptMenu
    model.commandMenuAt = keptAt
    model.extensions = keptList
}

/// The vim cursor's cell in the reply box, as the window server draws it: normal mode's block if there is one (its frame
/// in the field editor), the cell (`range`'s rect, a caret's 6 points wide), its lightness (mean, darkest, lightest, 0 to
/// 1), and whether the box's caret is hidden. AppKit draws no caret in a window that isn't key, as the smoke's never is,
/// so a line's render shows only that there's no block. With KEYS_SMOKE_SHOTS set, the box is kept as `<shot>.png`.
struct VimCell {
    var block: NSRect?
    var cell: NSRect
    var caretHidden: Bool
    var mean = 0.0, darkest = 1.0, lightest = 0.0
}

@discardableResult
@MainActor func vimCell(_ window: NSWindow, _ range: NSRange, shot: String? = nil) async -> VimCell? {
    guard let editor = window.firstResponder as? NSTextView, editor.isFieldEditor, let root = window.contentView?.superview else { return nil }
    await settle(0.3)
    var cell = editor.convert(window.convertFromScreen(editor.firstRect(forCharacterRange: range, actualRange: nil)), from: nil)
    if cell.width < 1 { cell.size.width = 6 }
    var found = VimCell(block: editor.subviews.first { String(describing: type(of: $0)) == "VimBlock" }?.frame, cell: cell,
                        caretHidden: (editor.insertionPointColor.usingColorSpace(.sRGB)?.alphaComponent ?? 1) == 0)
    guard let image = capture(window) else { return found }
    let rep = NSBitmapImageRep(cgImage: image), scale = Double(image.width) / root.bounds.width
    let inWindow = editor.convert(cell, to: nil).insetBy(dx: 1, dy: 1)        // window points, from the bottom
    var sum = 0.0, count = 0.0
    for y in stride(from: inWindow.minY, to: inWindow.maxY, by: 0.5) {
        for x in stride(from: inWindow.minX, to: inWindow.maxX, by: 0.5) {
            guard let c = rep.colorAt(x: Int(x * scale), y: Int((root.bounds.height - y) * scale))?.usingColorSpace(.sRGB) else { continue }
            let l = 0.2126 * c.redComponent + 0.7152 * c.greenComponent + 0.0722 * c.blueComponent
            sum += l
            count += 1
            found.darkest = min(found.darkest, l)
            found.lightest = max(found.lightest, l)
        }
    }
    found.mean = count > 0 ? sum / count : 0
    if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let shot {
        let field = (editor.delegate as? NSView) ?? editor
        var box = field.convert(field.bounds, to: nil).insetBy(dx: -14, dy: -10)
        box.size.width = min(box.width, 220)                                   // the words, not the box's empty rest
        let crop = CGRect(x: box.minX * scale, y: (root.bounds.height - box.maxY) * scale, width: box.width * scale, height: box.height * scale)
        if let part = image.cropping(to: crop), let dest = CGImageDestinationCreateWithURL(
            URL(fileURLWithPath: dir).appendingPathComponent("\(shot).png") as CFURL, "public.png" as CFString, 1, nil) {
            CGImageDestinationAddImage(dest, part, nil)
            CGImageDestinationFinalize(dest)
        }
    }
    return found
}

/// 1b's cursor shapes (James, thread 649 [14590]), on the run's own theme (Pulse, dark): in normal mode a block on the
/// cursor's letter with the letter showing over it, at a line's end on its last letter, on an empty line one letter wide;
/// a line again in insert mode, and visual mode's selection as before. The box holds "hello world" in normal mode with
/// the cursor on the d, and is left so.
@MainActor func vimCursorChecks(_ window: NSWindow) async {
    @MainActor func box() -> NSTextView? { textView(window).flatMap { $0.isFieldEditor ? $0 : nil } }
    func said(_ c: VimCell?) -> String {
        guard let c else { return "no reply box" }
        let lightness = String(format: "%.2f (%.2f to %.2f)", c.mean, c.darkest, c.lightest)
        return "block \(c.block.map { NSStringFromRect($0) } ?? "none"), cell \(NSStringFromRect(c.cell)), lightness \(lightness), caret hidden \(c.caretHidden)"
    }
    /// a block over the cell, with the caret hidden
    func blocked(_ c: VimCell?) -> Bool {
        guard let c, let b = c.block else { return false }
        return abs(b.minX - c.cell.minX) < 1 && abs(b.minY - c.cell.minY) < 1 && abs(b.height - c.cell.height) < 1 && b.width > 3 && c.caretHidden
    }
    let d = NSRange(location: 10, length: 1)
    let first = await vimCell(window, d)
    check("vim: Esc at the line's end makes the cursor a block on its last letter, the d showing over it",
          blocked(first) && abs((first?.block?.width ?? 0) - (first?.cell.width ?? -9)) < 1 && box()?.selectedRange() == d
          && (first?.mean ?? 0) > 0.5 && (first?.darkest ?? 1) < 0.3,
          "\(said(first)); TextKit \(box()?.textLayoutManager == nil ? 1 : 2), the editor's views \(box()?.subviews.map { String(describing: type(of: $0)) } ?? [])")

    await press("v", "h", window: window)
    let visual = await vimCell(window, NSRange(location: 9, length: 2))
    let tint = (box()?.selectedTextAttributes[.backgroundColor] as? NSColor).map { $0.usingColorSpace(.sRGB)?.alphaComponent ?? 0 }
    check("v h: visual mode's selection as before (its tint back), no block",
          visual?.block == nil && box()?.selectedRange() == NSRange(location: 9, length: 2) && tint != 0,
          "\(said(visual)), selection \(String(describing: box()?.selectedRange())), tint alpha \(tint.map { "\($0)" } ?? "the editor's own")")
    await press("escape", "shift+4", window: window)

    await press("shift+a", window: window)
    let end = NSRange(location: 11, length: 0)
    let line = await vimCell(window, end)
    check("A: typing at the line's end, the cursor a line again (no block, the caret back)",
          line?.block == nil && line?.caretHidden == false && box()?.selectedRange() == end && (line?.mean ?? 1) < 0.4, said(line))
    await press("escape", window: window)
    let back = await vimCell(window, d)
    check("Esc after A: the block back on the last letter, not past it", blocked(back) && box()?.selectedRange() == d,
          "\(said(back)), selection \(String(describing: box()?.selectedRange()))")

    await press("o", "escape", window: window)
    let empty = await vimCell(window, NSRange(location: 12, length: 0))
    check("o then Esc: on the empty line a block one letter wide, under the first line",
          blocked(empty) && (empty?.cell.minY ?? 0) > (first?.cell.minY ?? .infinity) && (empty?.mean ?? 0) > 0.5
          && box()?.string == "hello world\n", "\(said(empty)); text \(String(describing: box()?.string.debugDescription))")
    await press("u", window: window)
    check("u: the empty line goes, the block on the d", box()?.string == "hello world" && box()?.selectedRange() == d,
          "\(String(describing: box()?.string.debugDescription)) \(String(describing: box()?.selectedRange()))")
}

/// With KEYS_SMOKE_SHOTS set, renders of the vim cursor's shapes in the reply box by day and by night (James, thread
/// 649 [14590]): vim-block-, vim-line- and vim-empty-line-day/-night.png. Last in the run, as the Day and Night themes
/// stand in for its own: Pulse is dark either way, and a theme changed mid-run changed a later section (1c's heights).
@MainActor func vimCursorShots(model: AppModel, nav: Navigator, window: NSWindow) async {
    guard ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] != nil else { return }
    let theme = UserDefaults.standard.string(forKey: Look.key), appearance = window.appearance
    model.adoptConfig(AppConfig(version: 9000, values: [AppConfig.vimKey: .bool(true)]))
    for (look, name) in [("day", NSAppearance.Name.aqua), ("night", .darkAqua)] {
        UserDefaults.standard.set(look, forKey: Look.key)
        ActiveLook.shared.reload()
        window.appearance = NSAppearance(named: name)
        nav.replyFocus = true
        await settle(0.8)
        guard let box = textView(window), box.isFieldEditor else {
            print("vim shots: no reply box by \(look)")
            break
        }
        box.selectAll(nil)
        box.insertText("hello world", replacementRange: box.selectedRange())
        await press("escape", window: window)
        await vimCell(window, NSRange(location: 10, length: 1), shot: "vim-block-\(look)")
        await press("shift+a", window: window)
        await vimCell(window, NSRange(location: 11, length: 0), shot: "vim-line-\(look)")
        await press("escape", "o", "escape", window: window)
        await vimCell(window, NSRange(location: 12, length: 0), shot: "vim-empty-line-\(look)")
        await press("u", "escape", window: window)                           // normal mode's Esc leaves the box
        await settle(0.6)
    }
    UserDefaults.standard.set(theme, forKey: Look.key)
    ActiveLook.shared.reload()
    window.appearance = appearance
    model.adoptConfig(AppConfig(version: 9001, values: [AppConfig.vimKey: .bool(false)]))
}

/// Answers as ReplySmokeStub does, keeping each PATCH's body (keys sorted) too.
struct TaskSmokeStub: ClientTransport {
    let sent: Locked<[String]>
    let bodies: Locked<[String]>
    let answer: @Sendable (_ method: String, _ path: String) -> (Int, Data)

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let path = baseURL.path + (request.path ?? "")
        var said = ""
        if let body, let data = try? await Data(collecting: body, upTo: 1 << 16),
           let value = try? JSONSerialization.jsonObject(with: data),
           let sorted = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) {
            said = String(decoding: sorted, as: UTF8.self)
        }
        // a search's words are in its body (SearchPosts, TYPES-11): kept with its request
        sent.withLock { $0.append("\(request.method.rawValue) \(path)" + (operationID == "searchPosts" ? " \(said)" : "")) }
        if request.method == .patch, !said.isEmpty { bodies.withLock { $0.append(said) } }
        let (status, data) = answer(request.method.rawValue, path)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

/// Posts linked to tasks by keys (MB-527, thread 14876; keyboard-only, 5179 [5994]): T on a post about a task opens its card
/// over the thread with its Posts taking the keys, and Return there opens the newest at its place in its thread (another
/// thread's); T on a post about none says so; ⌘I on a project's board opens its settings, Space turns Auto mode on (core's
/// `auto`), Esc closes them. With KEYS_SMOKE_SHOTS set, the thread's chips, the card with its Posts and the settings, by day
/// and by night.
@MainActor func taskChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("tasks: an API", false); return }
    model.adoptConfig(AppConfig(version: 950, values: [AppConfig.vimKey: .bool(false)]))
    let sent = Locked<[String]>([]), bodies = Locked<[String]>([])
    // the threads as the typed GetThread answers them (TYPES-11): each post's task in `tasks` (EXT-83), its summary in Linked
    @Sendable func typedPost(_ id: Int, thread: Int, _ text: String, by: Int, task: Int? = nil) -> [String: Any] {
        var p: [String: Any] = ["id": "post_\(id)", "thread": ["id": "thr_\(thread)"], "author": ["id": "mem_\(by)"],
                                "createdAt": ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_400_000 + Double(id % 1000) * 60)),
                                "blocks": [["text": ["markdown": text]]]]
        if let task { p["tasks"] = [["id": "task_\(task)"]] }
        return p
    }
    let typedLinked: [String: Any] = [
        "members": [["id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "KIND_PERSON"],
                    ["id": "mem_5", "handle": "configurate", "name": "Configurate", "kind": "KIND_AGENT"]],
        "threads": [["id": "thr_120", "channel": ["id": "ch_3"], "title": "Relays"],
                    ["id": "thr_130", "channel": ["id": "ch_3"], "title": "Terminals away from home"]],
        "tasks": [["id": "task_12", "ref": "PFE-12", "title": "Ship the Singapore relay",
                   "state": ["name": "In progress", "category": "CATEGORY_ACTIVE"]],
                  ["id": "task_13", "ref": "PFE-13", "title": "Relay costs on the dashboard",
                   "state": ["name": "Todo", "category": "CATEGORY_TODO"]]]]
    let head120: [String: Any] = [
        "thread": ["id": "thr_120", "channel": ["id": "ch_3"], "title": "Relays", "createdAt": "2026-10-19T14:00:00Z", "replies": 3],
        "posts": [typedPost(1200, thread: 120, "Relays for the editors' Macs: where are we?", by: 9),
                  typedPost(1201, thread: 120, "The Singapore relay is up on the staging cell, 38 ms from Bali.", by: 5, task: 12),
                  typedPost(1202, thread: 120, "Next: the cost guard, so a stuck stream can't run up the bill.", by: 5, task: 13),
                  typedPost(1203, thread: 120, "Good. Ship it once the guard's in.", by: 9)],
        "linked": typedLinked]
    let head130: [String: Any] = [
        "thread": ["id": "thr_130", "channel": ["id": "ch_3"], "title": "Terminals away from home",
                   "createdAt": "2026-10-19T13:00:00Z", "replies": 1],
        "posts": [typedPost(1300, thread: 130, "Terminals from Bali feel slow.", by: 9),
                  typedPost(1301, thread: 130, "Terminals over the Singapore relay feel local from Bali.", by: 5, task: 12)],
        "linked": typedLinked]
    let json = { (o: [String: Any]) in (try? JSONSerialization.data(withJSONObject: o)) ?? Data() }
    // PFE-12's card, its posts elsewhere (newest first: 1301 in thread 130, 1201 in 120) and PFE, as the typed calls answer
    let card = json(["task": TypedJSON.task(12, "Ship the Singapore relay", "In progress", "active", revision: 4,
                                            work: ["owner": TypedJSON.id("mem", 5), "postCount": 2, "ready": true]),
                     "linked": typedLinked])
    let elsewhere = json(["posts": [typedPost(1301, thread: 130, "Terminals over the Singapore relay feel local from Bali.", by: 5, task: 12),
                                    typedPost(1201, thread: 120, "The Singapore relay is up on the staging cell, 38 ms from Bali.", by: 5, task: 12)],
                          "linked": typedLinked])
    let board = json(["tasks": [TypedJSON.task(12, "Ship the Singapore relay", "In progress", "active", revision: 4,
                                               work: ["owner": TypedJSON.id("mem", 5), "postCount": 2, "ready": true])],
                      "linked": typedLinked])
    @Sendable func project(auto: Bool) -> Data {
        json(["project": TypedJSON.project(1, key: "PFE", title: "Pointman for Editors", extra: auto ? ["auto": true] : [:])])
    }
    BoardV1.answer(api, with: TaskSmokeStub(sent: sent, bodies: bodies) { method, path in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", path.contains("/threads/thr_120") { return (200, json(head120)) }
        if method == "GET", path.contains("/threads/thr_130") { return (200, json(head130)) }
        let bare = path.split(separator: "?").first.map(String.init) ?? path
        if method == "GET", bare == TypedJSON.path("/posts"), path.contains("task=task_12") { return (200, elsewhere) }
        if method == "GET", bare == TypedJSON.path("/tasks/PFE-12") || bare == TypedJSON.path("/tasks/task_12") { return (200, card) }
        if method == "GET", bare == TypedJSON.path("/projects") {
            if path.contains("archived=true") { return (200, Data("{}".utf8)) }      // none archived (ListProjects' query)
            return (200, json(["projects": [TypedJSON.project(1, key: "PFE", title: "Pointman for Editors")]]))
        }
        if method == "GET", bare == TypedJSON.path("/tasks"), path.contains("project=PFE") { return (200, board) }
        if method == "PATCH", bare == TypedJSON.path("/projects/project_1") { return (200, project(auto: true)) }
        if method == "GET", path.contains("/follows") || bare == TypedJSON.path("/epics") || bare == TypedJSON.path("/moves")
            || bare == TypedJSON.path("/sprints") || bare == TypedJSON.path("/milestones") { return (200, Data("{}".utf8)) }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, Data("{}".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    if let head = try? BoardV1.decode(Components.Schemas.GetThreadResponse.self, from: json(head120)) {
        model.threadCache[120] = V1Models.detail(head)
    }
    let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"]
    @MainActor func shoot(_ name: String, _ of: NSWindow) async {
        guard let shots else { return }
        let theme = UserDefaults.standard.string(forKey: Look.key), appearance = of.appearance
        for (look, named) in [("day", NSAppearance.Name.aqua), ("night", .darkAqua)] {
            UserDefaults.standard.set(look, forKey: Look.key)
            ActiveLook.shared.reload()
            of.appearance = NSAppearance(named: named)
            await settle(0.9)
            if let image = capture(of), let dest = CGImageDestinationCreateWithURL(
                URL(fileURLWithPath: shots).appendingPathComponent("\(name)-\(look).png") as CFURL, "public.png" as CFString, 1, nil) {
                CGImageDestinationAddImage(dest, image, nil)
                CGImageDestinationFinalize(dest)
            }
        }
        UserDefaults.standard.set(theme, forKey: Look.key)
        ActiveLook.shared.reload()
        of.appearance = appearance
        await settle(0.4)
    }
    let sidebarBefore = nav.sidebar
    nav.sidebar = .today
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    nav.panels.show(thread: 120)
    nav.show(thread: 120)
    window.makeFirstResponder(nil)
    await settle(1.5)
    await shoot("task-chips", window)

    // T on a post about a task: its card over the thread, its Posts with the keys; Return there opens the newest, in thread 130
    nav.postsFocus = true
    await settle(0.5)
    await press("k", "k", window: window)                                    // from the newest (1203) up to 1201, about PFE-12
    await press("t", window: window)
    @MainActor func cardOpen() -> Bool { nav.lastRoute == .item("PFE-12") }
    for _ in 0..<20 where !cardOpen() { await settle(0.25) }
    @Sendable func postsAsked(_ r: String) -> Bool {
        r.hasPrefix("GET \(TypedJSON.path("/posts"))?") && r.contains("task=task_12") && r.contains("elsewhere=true")
    }
    let asked = sent.withLock { $0 }.contains(where: postsAsked)
    for _ in 0..<12 where !sent.withLock({ $0 }).contains(where: postsAsked) { await settle(0.25) }
    check("T on a post about a task opens its card over the thread, which asks core for its posts elsewhere",
          cardOpen() && (asked || sent.withLock { $0 }.contains(where: postsAsked)),
          "path \(nav.routes), asked \(sent.withLock { $0 }.filter { $0.contains("/tasks/") || $0.contains("/posts?") })")
    await settle(1.2)
    await shoot("task-card", window)
    await press("enter", window: window)
    for _ in 0..<20 where nav.thread != 130 { await settle(0.25) }
    check("the card's Posts have the keys after T: Return opens the newest at its place in its thread",
          nav.thread == 130 && nav.focus == 1301 && nav.routes.isEmpty,
          "thread \(String(describing: nav.thread)), focus \(String(describing: nav.focus)), path \(nav.routes), first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")

    // T on a post about no task says so, and opens nothing
    nav.show(thread: 120)
    window.makeFirstResponder(nil)
    await settle(1.0)
    model.notice = nil
    nav.postsFocus = true
    await settle(0.5)
    await press("shift+g", "t", window: window)                              // the newest: James's, about no task
    await settle(0.6)
    check("T on a post about no task says so, and opens nothing",
          model.notice == "That post isn't about a task" && nav.routes.isEmpty,
          "notice \(model.notice ?? "none"), path \(nav.routes)")

    // ⌘I on a project's board, in its panel (2141 [15646]): its settings; Space turns Auto mode on in core; Esc closes them
    nav.show(project: "PFE")
    window.makeFirstResponder(nil)
    await settle(2.0)
    await press("cmd+i", window: window)
    for _ in 0..<20 where window.attachedSheet == nil { await settle(0.25) }
    check("⌘I on a project's board opens its settings", window.attachedSheet != nil)
    if let sheet = window.attachedSheet {
        await settle(0.6)
        await shoot("project-settings", sheet)
        await press("space", window: sheet)
        // the project's change, of the PATCHes sent (a thread read, PATCH …/readState, is one too since the typed calls, and the
        // layout's save names the project's pane)
        @Sendable func changed() -> [String] { bodies.withLock { $0 }.filter { $0.contains(#""project":{"id":"#) } }
        for _ in 0..<20 where changed().isEmpty { await settle(0.25) }
        let patched = sent.withLock { $0 }.contains { $0.hasPrefix("PATCH") && $0.hasSuffix(TypedJSON.path("/projects/project_1")) }
        await settle(0.5)
        check("Space there turns Auto mode on: `auto` sent to the project, and the switch shows core's answer",
              patched && changed() == [#"{"changes":{"auto":true},"project":{"id":"project_1"},"updateMask":"auto"}"#]
              && model.projects.projects.first { $0.ref == "PFE" }?.auto == true,
              "patched \(patched), bodies \(changed()), auto \(String(describing: model.projects.projects.first?.auto))")
        await press("escape", window: sheet)
        for _ in 0..<12 where window.attachedSheet != nil { await settle(0.25) }
        check("Esc closes the project's settings", window.attachedSheet == nil)
    }
    // (a core without auto mode, loupe 14876 [15015], isn't one with the typed API: its projects' false is left out of the
    // JSON as every core's is, so the apps can't tell them apart, and every core with the typed calls has auto mode. TYPES-11.)
    nav.sidebar = sidebarBefore
    nav.show(thread: 120)                                             // the board's panel a thread's again
    await settle(0.6)
}

@MainActor func replyChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    let now = Date().timeIntervalSince1970
    model.adoptConfig(AppConfig(version: 900, values: [AppConfig.vimKey: .bool(false)]))   // Return sends
    let james = member(9, "james", "James Briggs", kind: "human"), agent = member(5, "configurate", "Configurate")
    let thread = decode(ForumThread.self, ["id": 107, "channel_id": 3, "title": "Side threads", "author": james,
                                           "created_at": now - 86_400, "kind": "thread", "last_post_at": now, "reply_count": 2,
                                           "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
    func post(_ id: Int, _ by: [String: Any], _ body: String, _ extra: [String: Any] = [:]) -> [String: Any] {
        var p: [String: Any] = ["id": id, "channel_id": 3, "thread_id": 107, "author": by, "body": body, "kind": "message", "meta": [:],
                                "created_at": now - 300 + Double(id - 1070), "deleted": false, "reply_count": 0, "attachments": [],
                                "attachment_count": 0, "reactions": [], "mentions": []]
        p.merge(extra) { _, new in new }
        return p
    }
    let root = post(1070, agent, "Should the inbox show every post?",
                    ["side": ["count": 1, "last_at": now - 60, "last_id": 1075, "people": ["james"], "unread": 1]])
    let quoted = post(1071, james, "No: what's for you.",
                      ["reply_to": 1070, "reply_quote": ["id": 1070, "handle": "configurate", "name": "Configurate", "text": "Should the inbox show every post?"]])
    model.threadCache[107] = ThreadDetail(thread: thread, posts: [decode(Message.self, root), decode(Message.self, quoted)])
    let sent = Locked<[String]>([]), bodies = Locked<[String]>([])
    // the typed calls' answers (TYPES-11): posts by their ids, the people and the thread in Linked
    @Sendable func typedPost(_ id: Int, _ text: String, by: Int, extra: [String: Any] = [:]) -> [String: Any] {
        var p: [String: Any] = ["id": "post_\(id)", "thread": ["id": "thr_107"], "author": ["id": "mem_\(by)"],
                                "createdAt": "2026-10-18T06:00:00Z", "blocks": [["text": ["markdown": text]]]]
        p.merge(extra) { _, new in new }
        return p
    }
    let linked: [String: Any] = [
        "members": [["id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "KIND_PERSON"],
                    ["id": "mem_5", "handle": "configurate", "name": "Configurate", "kind": "KIND_AGENT"]],
        "threads": [["id": "thr_107", "channel": ["id": "ch_3"], "title": "Side threads"]]]
    let json = { (o: [String: Any]) in (try? JSONSerialization.data(withJSONObject: o)) ?? Data() }
    guard let api = model.api else { check("replies: an API", false); return }
    BoardV1.answer(api, with: ReplySmokeStub(sent: sent, bodies: bodies) { method, path in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_107"), path.contains("side_of=post_1070") {
            let posts = [typedPost(1070, "Should the inbox show every post?", by: 5),
                         typedPost(1075, "Only what's for you.", by: 9, extra: ["sideOf": ["id": "post_1070"], "replyTo": ["id": "post_1070"]])]
            return (200, json(["posts": posts, "linked": linked]))
        }
        if method == "POST", path.hasSuffix(TypedJSON.path("/posts")) {
            return (201, json(["post": typedPost(1080, "sent", by: 9), "linked": linked]))
        }
        if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
        if method == "POST", path.hasSuffix(TypedJSON.path("/follows")) {
            return (201, json(["follow": ["post": ["id": "post_1070"], "thread": ["id": "thr_107"], "reason": "REASON_MANUAL",
                                          "followedAt": "2026-10-18T06:00:00Z"], "linked": linked]))
        }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, Data("{}".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    nav.panels.show(thread: 107)
    nav.show(thread: 107)
    window.makeFirstResponder(nil)
    await settle(1.2)
    /// open inside the thread's panel, beside it, with the keys (James, thread 649 [18017])
    @MainActor func sideOpen() -> Bool {
        nav.panels.focusedSide == SideRef(thread: 107, root: 1070) && nav.panels.sides.side(in: nav.panels.focused) != nil
    }
    @MainActor func replyBox() -> NSTextView? { textView(window).flatMap { $0.isFieldEditor ? $0 : nil } }
    @MainActor func typeText(_ text: String) async {
        for c in text { await press(c == " " ? "space" : String(c), window: window, gap: 0.05) }
    }

    // Return on the root: its side thread opens beside the thread inside its panel, asks core for it, and takes the typing
    nav.postsFocus = true
    await settle(0.5)
    await press("k", window: window)                                         // from the newest post up to the root
    await press("enter", window: window)
    for _ in 0..<20 where !sideOpen() { await settle(0.25) }
    for _ in 0..<12 where replyBox() == nil { await settle(0.25) }
    let asked = sent.withLock { $0 }.contains { $0.hasPrefix("GET") && $0.contains("side_of=post_1070") }
    check("Return on a post opens its side thread beside the thread, its reply box typing",
          sideOpen() && asked && replyBox() != nil,
          "focused \(String(describing: nav.panels.focusedPanel?.content)), panels \(nav.panels.count), asked \(asked), first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")

    // a reply typed there goes in that side thread, answering its root
    await typeText("on it")
    await press("enter", window: window)
    for _ in 0..<20 where bodies.withLock({ $0.isEmpty }) { await settle(0.25) }
    let sideBody = bodies.withLock { $0.first } ?? ""
    check("a reply in the side thread is posted in it, answering its root",
          sideBody.contains(#""sideOf":{"id":"post_1070"}"#) && sideBody.contains(#""replyTo":{"id":"post_1070"}"#)
          && sideBody.contains("on it"),
          "body \(sideBody)")

    // Q on a post in the thread: the thread's reply box answers it there, with its quote (the keys to the thread's half)
    if let main = nav.panels.tree.leaves.first(where: { $0.content == .thread(107) }) { nav.panels.focus(main.id, side: false) }
    window.makeFirstResponder(nil)
    await settle(0.6)
    nav.postsFocus = true
    await settle(0.5)
    // the newest post, James's: G, as the thread keeps its selection (the root Return was on) now the side thread opens in
    // its panel; a second panel used to draw the panels again, which dropped it
    await press("shift+g", window: window)
    await press("q", window: window)
    for _ in 0..<12 where replyBox() == nil { await settle(0.25) }
    await typeText("quoted")
    await press("enter", window: window)
    for _ in 0..<20 where bodies.withLock({ $0.count < 2 }) { await settle(0.25) }
    let quoteBody = bodies.withLock { $0.count > 1 ? $0[1] : "" }
    check("Q quotes the selected post in the thread itself, not in a side thread",
          quoteBody.contains(#""replyTo":{"id":"post_1071"}"#) && !quoteBody.contains("sideOf") && quoteBody.contains("quoted"),
          "body \(quoteBody), focused \(String(describing: nav.panels.focusedPanel?.content))")

    // F on the root follows its side thread
    window.makeFirstResponder(nil)
    await settle(0.4)
    nav.postsFocus = true
    await settle(0.5)
    await press("k", window: window)
    await press("f", window: window)
    @Sendable func follows(_ list: [String]) -> Bool { list.contains { $0.hasPrefix("POST") && $0.hasSuffix(TypedJSON.path("/follows")) } }
    for _ in 0..<20 where !sent.withLock({ follows($0) }) { await settle(0.25) }
    let followed = sent.withLock { follows($0) } && bodies.withLock { $0.contains { $0.contains(#""post":{"id":"post_1070"}"#) } }
    check("F follows the selected post's side thread", followed,
          "sent \(sent.withLock { $0.filter { $0.contains("follow") } })")
}

/// Jumps to a post (James, thread 649 [14218]: "they don't always take me to the message … even worse when I've clicked one
/// of those alerts, then I scroll, lose the message, then click again"): a link to a post lands on it, on screen in its
/// scroll view, in each way one didn't. In the thread that's open; the same link again after scrolling away (the target
/// unchanged, nothing happened); a post further back than the loaded page; a post in a side thread (its side thread opens
/// at it); a post in another panel's thread; a post that's gone (a line says so). The post
/// it lands on has the highlight's bar on its leading edge, and a side thread's panel is named for its post, ⌥⌘U going
/// to that post in the thread (649 [14224]). A core of its own: thread 5000 of 300 posts (5000 its first, 5299 its newest)
/// paged newest first as core pages them, a side thread under 5255 with 5400 in it, 5401 gone, and thread 6000 of 30.
/// With KEYS_SMOKE_SHOTS set, the landed post and the side thread's panel beside its thread, by day and by night, go there.
@MainActor func jumpChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("jumps: an API", false); return }
    let sent = Locked<[String]>([]), bodies = Locked<[String]>([])
    @Sendable func at(_ id: Int) -> String {
        ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_300_000 + Double(id % 1000) * 60))
    }
    // the typed calls' answers (TYPES-11): each post by its ids, its side thread in its activity, the people in Linked
    @Sendable func typedPost(_ id: Int) -> [String: Any] {
        let thread = id >= 6000 ? 6000 : 5000, side = id == 5400 ? 5255 : nil
        var p: [String: Any] = ["id": "post_\(id)", "thread": ["id": "thr_\(thread)"],
                                "author": ["id": id % 2 == 0 ? "mem_9" : "mem_5"], "createdAt": at(id),
                                "blocks": [["text": ["markdown": side == nil ? "Post \(id) of the long thread." : "Reply \(id) in the side thread."]]]]
        if let side { p["sideOf"] = ["id": "post_\(side)"]; p["replyTo"] = ["id": "post_\(side)"] }
        return p
    }
    let activity: [[String: Any]] = [["post": ["id": "post_5255"],
                                      "side": ["count": 1, "lastAt": at(5400), "last": ["id": "post_5400"], "people": [["id": "mem_9"]]]]]
    @Sendable func linked(_ threads: [Int] = [5000, 6000]) -> [String: Any] {
        ["members": [["id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "KIND_PERSON"],
                     ["id": "mem_5", "handle": "configurate", "name": "Configurate", "kind": "KIND_AGENT"]],
         "threads": threads.map { ["id": "thr_\($0)", "channel": ["id": "ch_3"], "title": $0 == 5000 ? "Jumps" : "Another thread"] }]
    }
    @Sendable func head(_ thread: Int, posts: [Int], earlier: String?) -> [String: Any] {
        var t: [String: Any] = ["thread": ["id": "thr_\(thread)", "channel": ["id": "ch_3"],
                                           "title": thread == 5000 ? "Jumps" : "Another thread", "createdAt": at(thread),
                                           "replies": thread == 5000 ? 299 : 29, "lastPostAt": at(posts.last ?? thread)],
                                "posts": posts.map(typedPost), "activity": activity, "linked": linked()]
        if let earlier { t["earlier"] = earlier }
        return t
    }
    let json = { (o: [String: Any]) in (try? JSONSerialization.data(withJSONObject: o)) ?? Data() }
    BoardV1.answer(api, with: ReplySmokeStub(sent: sent, bodies: bodies) { method, path in
        let query = Dictionary((URLComponents(string: "http://core" + path)?.queryItems ?? []).map { ($0.name, $0.value ?? "") },
                               uniquingKeysWith: { a, _ in a })
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", path.contains("/posts?"), query["thread"] == "thr_5000" {
            if query["side_of"] == "post_5255" { return (200, json(["posts": [typedPost(5255), typedPost(5400)], "linked": linked()])) }
            guard let cursor = query["after"], cursor.hasPrefix("c"), let before = Int(cursor.dropFirst()) else {
                return (200, Data("{}".utf8))                                // after the newest: nothing new
            }
            let limit = Int(query["limit"] ?? "") ?? 200, from = max(5000, before - limit)
            var page: [String: Any] = ["posts": Array((from..<before).reversed()).map(typedPost), "linked": linked()]   // newest first
            if from > 5000 { page["page"] = ["next": "c\(from)"] }
            return (200, json(page))
        }
        if method == "GET", path.contains("/posts?"), query["thread"] == "thr_6000" { return (200, Data("{}".utf8)) }
        if method == "GET", path.contains("/threads/thr_5000") { return (200, json(head(5000, posts: Array(5250...5299), earlier: "c5250"))) }
        if method == "GET", path.contains("/threads/thr_6000") { return (200, json(head(6000, posts: Array(6000...6029), earlier: nil))) }
        if method == "GET", path.contains("/posts/post_5401") { return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8)) }
        if method == "GET", let r = path.range(of: "/posts/post_"), let id = Int(path[r.upperBound...].prefix { $0.isNumber }) {
            return (200, json(["post": typedPost(id), "linked": linked([id >= 6000 ? 6000 : 5000])]))   // GetPost, its thread in Linked
        }
        if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, Data("{}".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    nav.placeOf = { [weak model] in await model?.place(of: $0, thread: $1) }      // as the app's window sets it
    model.threadCache[5000] = nil
    model.threadCache[6000] = nil

    // one panel, on thread 5000, at its newest post
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    for p in nav.panels.tree.leaves where p.id != nav.panels.focused { nav.panels.close(p.id) }
    nav.show(thread: 5000)
    window.makeFirstResponder(nil)
    await settle(2.0)

    @MainActor func field(_ text: String) -> NSTextField? { selectableTexts(window.contentView!).first { $0.stringValue.contains(text) } }
    /// drawn, and inside the visible part of its scroll view
    @MainActor func visible(_ f: NSTextField) -> Bool {
        guard let scroll = f.enclosingScrollView else { return false }
        return scroll.contentView.bounds.insetBy(dx: 0, dy: 12).intersects(f.convert(f.bounds, to: scroll.contentView))
    }
    @MainActor func shown(_ text: String) -> Bool { field(text).map(visible) ?? false }
    /// in the thread's own panel, not in its side thread's (whose root is drawn there too)
    @MainActor func inThread(_ text: String) -> Bool {
        let fields = selectableTexts(window.contentView!)
        let side = fields.first { $0.stringValue.contains("Reply 5400 in") }?.enclosingScrollView
        return fields.contains { $0.stringValue.contains(text) && $0.enclosingScrollView !== side && visible($0) }
    }
    @MainActor func lands(_ text: String, within seconds: Double = 6) async -> Bool {
        for _ in 0..<Int(seconds / 0.25) where !shown(text) { await settle(0.25) }
        return shown(text)
    }
    @MainActor func link(_ thread: Int, _ post: Int) { _ = nav.handle(URL(string: "pointman://thread/\(thread)?post=\(post)")!) }
    @MainActor func away() async {                                  // ⌘J: to the newest post, the jumped-to one out of sight
        await settle(1.0)                                           // once the jump has stopped placing itself
        MacActions(model: model, nav: nav).run("thread.jump_latest")
        await settle(1.2)
    }
    @MainActor func state() -> String {
        "focused \(nav.panels.focusedPanel?.content.map { "\($0.kind.rawValue) \($0.thread ?? 0) root \($0.root ?? 0)" } ?? "-"), "
            + "nav \(nav.thread ?? 0) at \(nav.focus ?? 0), panels \(nav.panels.count), asked \(sent.withLock { $0.filter { $0.contains("5000") || $0.contains("posts/post_") }.suffix(4) })"
    }

    // a link to a post in the open thread, not on screen: there
    link(5000, 5262)
    let there = await lands("Post 5262 of")
    check("jump: a link to a post in the open thread scrolls to it", there, state())

    // scrolled away, the same link again: back to it (the same target did nothing)
    await away()
    let gone = !shown("Post 5262 of")
    link(5000, 5262)
    let back = await lands("Post 5262 of")
    check("jump: the same link again, after scrolling away, goes back to it", gone && back, "scrolled away: \(gone), \(state())")

    // the post it lands on is marked: the highlight's bar on its leading edge, which a post beside it hasn't
    await settle(1.0)
    let marked = leadingEdge("Post 5262 of", window), beside = leadingEdge("Post 5263 of", window)
    var apart = 0.0
    if let m = marked, let b = beside {
        let dr: Double = abs(m.r - b.r), dg: Double = abs(m.g - b.g), db: Double = abs(m.b - b.b)
        apart = dr + dg + db
    }
    let edges = "leading edge \(String(describing: marked)) vs the next post's \(String(describing: beside))"
    check("jump: the post it lands on has a bar on its leading edge", apart > 0.3, edges)
    await shots("landed", window)

    // a post further back than the loaded page (the newest 50): loaded back to it, there
    link(5000, 5010)
    let further = await lands("Post 5010 of", within: 10)
    check("jump: a post further back than what's loaded loads back to it and lands", further, state())

    // a post in a side thread: its side thread opens beside the thread inside its panel (James, thread 649 [18017]), at the post
    let sideRef = SideRef(thread: 5000, root: 5255)
    link(5000, 5400)
    for _ in 0..<24 where nav.panels.focusedSide != sideRef { await settle(0.25) }
    let sideOpen = nav.panels.focusedSide == sideRef && nav.panels.sides.side(in: nav.panels.focused) == sideRef
    let inSide = await lands("Reply 5400 in")
    check("jump: a post in a side thread opens its side thread at it", sideOpen && inSide, state())

    // ⌥⌘U in the side thread: to its post in the thread itself, the thread's half with the keys (the thread at its newest first)
    await away()
    nav.panels.focus(nav.panels.focused, side: true)
    await settle(0.4)
    let fromSide = nav.panels.focusedSide == sideRef, rootAway = !inThread("Post 5255 of")
    window.makeFirstResponder(nil)
    await press("opt+cmd+u", window: window)
    for _ in 0..<12 where nav.panels.focusedSide != nil { await settle(0.25) }
    for _ in 0..<24 where !inThread("Post 5255 of") { await settle(0.25) }
    let toRoot = nav.panels.focusedPanel?.content == .thread(5000) && nav.panels.focusedSide == nil, rootShown = inThread("Post 5255 of")
    check("⌥⌘U in a side thread goes to its post in the thread", fromSide && rootAway && toRoot && rootShown,
          "from the side thread \(fromSide), its post out of sight \(rootAway), \(state())")
    await shots("side-beside", window)                                      // by day and by night: it draws its views again

    // moved to a panel of its own (⇧⌘O): named for its post, with its own symbol
    if let main = nav.panels.tree.leaves.first(where: { $0.content == .thread(5000) }) { nav.panels.moveSideOut(main.id) }
    await settle(0.6)
    let sidePanel = nav.panels.tree.leaves.first { $0.content == .side(5000, root: 5255) }
    check("a side thread's panel is named for its post, with its own symbol",
          PanelTitles.title(sidePanel?.content, model: model) == "Side thread · @configurate's post"
            && sidePanel?.content?.symbol != PanelContent.thread(5000).symbol,
          "title \(PanelTitles.title(sidePanel?.content, model: model)), symbol \(sidePanel?.content?.symbol ?? "-")")

    // a post in another panel's thread: that panel focused, at the post
    if let side = nav.panels.tree.leaves.first(where: { $0.content?.root != nil }) { nav.panels.close(side.id) }
    nav.panels.open(.thread(6000))
    await settle(1.5)
    if let main = nav.panels.tree.leaves.first(where: { $0.content == .thread(5000) }) { nav.panels.focus(main.id) }
    await settle(0.6)
    link(6000, 6003)
    for _ in 0..<12 where nav.panels.focusedPanel?.content != .thread(6000) { await settle(0.25) }
    let otherFocused = nav.panels.focusedPanel?.content == .thread(6000), otherShown = await lands("Post 6003 of")
    check("jump: a post in another panel's thread focuses that panel, at the post", otherFocused && otherShown, state())
    if let other = nav.panels.tree.leaves.first(where: { $0.content == .thread(6000) }) { nav.panels.close(other.id) }
    await settle(0.5)

    // a post that's gone: a line says so
    model.notice = nil
    link(5000, 5401)
    for _ in 0..<20 where model.notice == nil { await settle(0.25) }
    check("jump: a post that's gone says so", model.notice?.contains("5401") == true, "notice \(model.notice ?? "none")")
    model.notice = nil

}

/// The colour on the leading edge of a post's row, beside its text: where a jump's bar is (0 to 1 each).
@MainActor func leadingEdge(_ text: String, _ window: NSWindow) -> (r: Double, g: Double, b: Double)? {
    guard let f = selectableTexts(window.contentView!).first(where: { $0.stringValue.contains(text) }),
          let scroll = f.enclosingScrollView, let root = window.contentView?.superview, let image = capture(window) else { return nil }
    let edge = scroll.convert(scroll.bounds, to: nil), row = f.convert(f.bounds, to: nil)
    let rep = NSBitmapImageRep(cgImage: image), scale = Double(image.width) / root.bounds.width
    guard let c = rep.colorAt(x: Int((edge.minX + 1.5) * scale), y: Int((root.bounds.height - row.midY) * scale))?.usingColorSpace(.sRGB)
    else { return nil }
    return (Double(c.redComponent), Double(c.greenComponent), Double(c.blueComponent))
}

/// The window as it is, by day and by night (Automatic's themes), into KEYS_SMOKE_SHOTS/mac-<name>-light|dark.png.
@MainActor func shots(_ name: String, _ window: NSWindow) async {
    guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
    let look = UserDefaults.standard.string(forKey: Look.key)
    UserDefaults.standard.removeObject(forKey: Look.key)
    let keptApp = NSApp.appearance
    for (scheme, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
        NSApp.appearance = NSAppearance(named: appearance)
        window.appearance = NSAppearance(named: appearance)
        ActiveLook.shared.reload()
        await settle(1.2)
        if let image = capture(window), let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) {
            try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("mac-\(name)-\(scheme).png"))
        }
    }
    NSApp.appearance = keptApp                                                 // what it found: the smoke's pin (above)
    window.appearance = nil
    if let look { UserDefaults.standard.set(look, forKey: Look.key) }
    ActiveLook.shared.reload()
    await settle(0.6)
}

Task { @MainActor in
    let now = Date().timeIntervalSince1970
    // its own settings only, and none from the last run (a draft kept in the reply box, panels, yours)
    if let id = Bundle.main.bundleIdentifier { UserDefaults.standard.removePersistentDomain(forName: id) }
    UserDefaults.standard.set("pulse", forKey: Look.key)
    // Pulse is dark: the app's own windows are WindowGroups, whose `preferredColorScheme` makes them so (`.lookScheme()`); the
    // smoke builds its windows itself, which keep the Mac's own appearance (the Air runs Light: a light sidebar, near-black row text)
    NSApp.appearance = NSAppearance(named: .darkAqua)
    UserDefaults.standard.removeObject(forKey: Panels.key)
    LocalFiles.shared.reveal = { _ in }                         // never Finder on the screen (Finder.swift records its own)
    ActiveLook.shared.reload()
    WrappingFields.install()
    PostTextMenus.install()

    let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))
    let james = member(9, "james", "James Briggs", kind: "human")
    model.me = decode(Member.self, james)
    model.members = [james, member(5, "configurate", "Configurate")].map { decode(Member.self, $0) }
    Directory.shared.learn(members: model.members)
    model.channels = [3, 4, 5].map { id in
        decode(Channel.self, ["id": id, "name": "c\(id)", "kind": "channel", "created_at": now - 86_400, "unread": 0,
                              "last_read": 0, "mentions": 0, "title": "channel \(id)"])
    }
    let threads = (0..<6).map { i in
        decode(ForumThread.self, ["id": 100 + i, "channel_id": 3, "title": "Thread \(i)", "author": james,
                                  "created_at": now - 86_400, "kind": "thread", "last_post_at": now - Double(i * 60), "reply_count": 1,
                                  "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
    }
    model.channelCache[3] = threads
    for t in threads {
        let post = decode(Message.self, ["id": t.id * 10, "channel_id": 3, "thread_id": t.id, "author": james, "body": "post in \(t.title)",
                                         "kind": "message", "meta": [:], "created_at": now - 600, "deleted": false, "reply_count": 0,
                                         "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []])
        model.threadCache[t.id] = ThreadDetail(thread: t, posts: [post])
    }

    let nav = Navigator()
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    PanelKeys.install { model } nav: { nav }

    let size = CGSize(width: 1400, height: 860)
    let rect = NSRect(x: -9000, y: 200, width: size.width, height: size.height)
    let window = SmokeWindow(contentRect: rect, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("main-smoke")        // PanelKeys takes the main window's keys
    window.isReleasedWhenClosed = false
    let host = NSHostingView(rootView: Zoomed(minSize: CGSize(width: 900, height: 560)) {               // as the app's window
        MainWindow().environment(model).environment(nav).lookScheme()
    }.frame(maxWidth: .infinity, maxHeight: .infinity))
    let box = NSView(frame: NSRect(origin: .zero, size: size))
    host.frame = box.bounds
    host.autoresizingMask = [.width, .height]                                // it follows the window, for the resize checks
    box.addSubview(host)
    let terminal = AppTerminalView(frame: NSRect(x: 0, y: 0, width: 300, height: 120))   // under the window's own content
    let bytes = SentBytes()
    terminal.controller = TerminalEngine.controller
    terminal.configuration = TerminalSurfaceOptions(backend: .inMemory(InMemoryTerminalSession(write: { bytes.add($0) }, resize: { _ in })))
    box.addSubview(terminal, positioned: .below, relativeTo: host)
    box.addSubview(NSHostingView(rootView: InFrontProbe()), positioned: .below, relativeTo: terminal)
    window.contentView = box
    window.setFrame(rect, display: true)
    mainWindowHome = (window, rect.origin)
    window.orderFrontRegardless()
    window.makeKey()
    await settle(1.5)
    print("active:", NSApp.isActive, "key window is ours:", NSApp.keyWindow === window, "panels:", nav.panels.count)

    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "newest" {        // just these: KEYS_SMOKE_ONLY=newest
        await newestChecks(model: model, nav: nav, window: window, size: size)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "drop" {          // just these: KEYS_SMOKE_ONLY=drop
        pulse.start()
        await dropsOnPages(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "media" {         // just these: KEYS_SMOKE_ONLY=media
        await mediaZoomChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "files" {         // just these: KEYS_SMOKE_ONLY=files
        await profilePanelChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "market" {        // just these: KEYS_SMOKE_ONLY=market
        await marketplaceChecks(model: model, nav: nav, window: window)
        await sidebarPanelChecks(model: model, nav: nav, window: window)
        consoleLinkCheck(nav: nav)
        await thisMacDownloadChecks(model: model)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "updates" {       // just these: KEYS_SMOKE_ONLY=updates
        await updateChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "node" {          // just these: KEYS_SMOKE_ONLY=node
        await thisMacDownloadChecks(model: model)
        await thisMacOnByDefaultChecks(model: model)
        leftTheSandboxCheck()
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "profiles" {      // just these: KEYS_SMOKE_ONLY=profiles
        await spawnTabChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "replies" {       // just these: KEYS_SMOKE_ONLY=replies
        await replyChecks(model: model, nav: nav, window: window)
        await vimCursorShots(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "sidelong" {      // just these: KEYS_SMOKE_ONLY=sidelong
        await sideLongChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "control" {       // just these: KEYS_SMOKE_ONLY=control
        await controlChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "sideinpanel" {   // just these: KEYS_SMOKE_ONLY=sideinpanel
        await sideInPanelChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "signinkeep" {    // just these: KEYS_SMOKE_ONLY=signinkeep
        await signInKeepChecks(model: model)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "tracekeep" {     // just these: KEYS_SMOKE_ONLY=tracekeep
        await traceKeepChecks(model: model)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "sideheader" {    // just these: KEYS_SMOKE_ONLY=sideheader
        await sideHeaderChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "tasks" {         // just these: KEYS_SMOKE_ONLY=tasks
        await taskChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "search" {        // just these: KEYS_SMOKE_ONLY=search
        await searchTaskChecks(model: model, nav: nav, window: window)
        await jumpTaskChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "jumps" {         // just these: KEYS_SMOKE_ONLY=jumps
        await jumpChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "pickers" {       // just these: KEYS_SMOKE_ONLY=pickers
        await pickerSwapChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "opens" {         // just these: KEYS_SMOKE_ONLY=opens
        await openMarkChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "read" {          // just these: KEYS_SMOKE_ONLY=read
        await readCardChecks(model: model, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "clicks" {        // just these: KEYS_SMOKE_ONLY=clicks
        await cardClickChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "refposts" {      // just these: KEYS_SMOKE_ONLY=refposts
        await refPostsChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "refs" {          // just these: KEYS_SMOKE_ONLY=refs (MB-660)
        await refsChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "finder" {        // just these: KEYS_SMOKE_ONLY=finder
        await finderChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "sidebar" {       // just these: KEYS_SMOKE_ONLY=sidebar
        await sidebarChecks(model)
        await sidebarPanelChecks(model: model, nav: nav, window: window)
        await projectPanelChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "todaybadge" {    // just these: KEYS_SMOKE_ONLY=todaybadge
        await todayBadgeChecks(model: model)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "projects" {      // just these: KEYS_SMOKE_ONLY=projects
        await projectPanelChecks(model: model, nav: nav, window: window)
        await taskChecks(model: model, nav: nav, window: window)
        await projectPanelShots(model: model)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "archive" {       // just these: KEYS_SMOKE_ONLY=archive
        await archiveChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "needsmenu" {     // just these: KEYS_SMOKE_ONLY=needsmenu
        await needsMenuChecks(model: model)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "chrome" {        // just these: KEYS_SMOKE_ONLY=chrome
        await chromeChecks(model: model, main: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "threadmenu" {    // just these: KEYS_SMOKE_ONLY=threadmenu
        await threadMenuChecks(model: model)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "pinned" {        // just these: KEYS_SMOKE_ONLY=pinned
        await pinnedChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "paneldrag" {     // just these: KEYS_SMOKE_ONLY=paneldrag
        await panelDragChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "taskclose" {     // just these: KEYS_SMOKE_ONLY=taskclose
        await taskCloseChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "linktask" {      // just these: KEYS_SMOKE_ONLY=linktask
        await linkTaskChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "movetask" {      // just these: KEYS_SMOKE_ONLY=movetask
        await moveTaskChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "refcards" {      // just these: KEYS_SMOKE_ONLY=refcards
        await refCardsChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "panelfocus" {    // just these: KEYS_SMOKE_ONLY=panelfocus
        await panelFocusChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "tracefocus" {    // just these: KEYS_SMOKE_ONLY=tracefocus
        await traceFocusChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "trace" {         // just these: KEYS_SMOKE_ONLY=trace
        await traceChecks(model: model, main: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "workflows" {     // just these: KEYS_SMOKE_ONLY=workflows
        await workflowsChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "graph" {         // just these: KEYS_SMOKE_ONLY=graph
        await graphChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "instructions" {  // just these: KEYS_SMOKE_ONLY=instructions
        await instructionsChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "voice" {         // just these: KEYS_SMOKE_ONLY=voice
        await voiceChecks(model: model, nav: nav, main: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "call" {          // just these: KEYS_SMOKE_ONLY=call
        await callChecks(model: model)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "share" {         // just these: KEYS_SMOKE_ONLY=share (VOICE-35)
        await shareChecks(model: model)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "calls" {         // just these: KEYS_SMOKE_ONLY=calls (VOICE-16)
        await callChecks(model: model)
        await callStartChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "tracenav" {      // just these: KEYS_SMOKE_ONLY=tracenav
        await traceNavChecks(model: model, main: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "statuspill" {    // just these: KEYS_SMOKE_ONLY=statuspill
        await statusPillChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "threadarchive" { // just these: KEYS_SMOKE_ONLY=threadarchive
        await threadArchiveChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_ONLY"] == "video" {         // just these: KEYS_SMOKE_ONLY=video
        await videoChecks()
        await videoSoundChecks()
        await videoLeavesChecks(model: model, nav: nav, window: window)
        exit(results.allSatisfy(\.1) ? 0 : 1)
    }

    // The run in parts, each an async function of its own: as one closure with 335 awaits it took the compiler 15-35 GB,
    // since LLVM's coroutine split copies a function's body at each await (1018 [11376]). What the parts share is up here.
    // The decision card's helpers (1e), which the zoomed clicks at the end use too, and the agent they post as:
    let agent = member(5, "configurate", "Configurate")
    func picture(_ i: Int, _ w: Int, _ h: Int) -> [String: Any] {
        let sha = String(format: "%064x", 0x5eed00 + i)                     // nothing to load (no core): placeholder tiles
        let file: [String: Any] = ["role": "image", "name": "shot-\(i).jpg", "mime": "image/jpeg", "size": 1000, "width": w, "height": h,
                                   "sha256": sha, "url": "/media/\(sha)/shot-\(i).jpg"]
        let asset: [String: Any] = ["id": 700 + i, "path": "smoke/shot-\(i).jpg", "title": "shot \(i)", "kind": "image",
                                    "project": ["slug": "smoke", "name": "Smoke"], "created_at": now, "updated_at": now,
                                    "version_count": 1, "open_notes": 0]
        let version: [String: Any] = ["id": 800 + i, "asset_id": 700 + i, "number": 1, "created_at": now, "meta": [String: Any](),
                                      "note_count": 0, "files": [file]]
        return ["asset": asset, "version": version]
    }
    let shots = [(1080, 1920)] + Array(repeating: (1920, 1080), count: 5)    // as in 10399 [10799]: one tall, five wide
    let shotAttachments = shots.enumerated().map { picture($0.offset, $0.element.0, $0.element.1) }
    func angles(_ id: Int) -> Message {
        var m = decode(Message.self, ["id": id, "channel_id": 5, "thread_id": 400, "author": agent, "body": "Here are the angles, rendered from the loft set.",
                                      "kind": "message", "meta": [String: Any](), "created_at": now - 60, "deleted": false, "reply_count": 0,
                                      "attachments": shotAttachments, "attachment_count": shots.count, "reactions": [Any](), "mentions": [Any]()])
        m.decision = Decision(options: ["Holographic panel", "Normal monitor"], pick: 1, for: [9], asker: "configurate", status: "open")
        return m
    }
    func earlier(_ i: Int) -> Message {
        let line = "A post earlier in the thread, a sentence or two long, about the beats and the angles for the recording."
        let json: [String: Any] = ["id": 4000 + i, "channel_id": 5, "thread_id": 400, "author": i % 2 == 0 ? james : agent,
                                   "body": Array(repeating: line, count: i % 3 + 1).joined(separator: "\n\n"), "kind": "message",
                                   "meta": [String: Any](), "created_at": now - 3000 + Double(i * 60), "deleted": false, "reply_count": 0,
                                   "attachments": [Any](), "attachment_count": 0, "reactions": [Any](), "mentions": [Any]()]
        return decode(Message.self, json)
    }
    let anglesThread = decode(ForumThread.self, ["id": 400, "channel_id": 5, "title": "Angles", "author": james,
                                                 "created_at": now - 3_600, "kind": "thread", "last_post_at": now - 60, "reply_count": 9,
                                                 "unread": 0, "mentions": 0, "preview": "", "attachments": [Any](), "attachment_count": 0])
    @MainActor func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
    var anglesId = 4100, clickNumber = 2000
    /// The thread with these posts, opened afresh (a card's field, once open, stays open in its own view).
    @MainActor func openAngles(_ posts: [Message]) async {
        model.threadCache[400] = ThreadDetail(thread: anglesThread, posts: posts)
        nav.closeRoutes()
        nav.show(thread: 100)
        await settle(0.3)
        nav.show(thread: 400)
        await settle(1.5)
    }
    /// Where the thread's controls are drawn, in the window.
    @MainActor func controls() -> [NSRect] {
        all(window.contentView!).filter { "\(type(of: $0))" == "KeyViewProxy" && $0.superview is NSClipView }.map { $0.convert($0.bounds, to: nil) }
    }
    @MainActor func click(_ r: NSRect) async {
        clickNumber += 1
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            if let e = NSEvent.mouseEvent(with: type, location: NSPoint(x: r.midX, y: r.midY), modifierFlags: [],
                                          timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
                                          eventNumber: clickNumber, clickCount: 1, pressure: type == .leftMouseUp ? 0 : 1) { NSApp.postEvent(e, atStart: false) }
            await settle(0.05)
        }
        await settle(0.6)
    }
    /// What the click did: opened a file or a profile beside the thread, opened a card's field, or nothing.
    @MainActor func clicked() -> String {
        switch nav.routes.first {
        case .asset(let id, _, _, _)?: return "opened shot \(id - 700)"
        case .profile(let handle)?: return "opened @\(handle)"
        case let route?: return "opened \(route)"
        case nil: return all(window.contentView!).contains { ($0 as? NSTextField)?.placeholderString == "Your answer" } ? "its field" : "nothing"
        }
    }
    /// What a click on Other… did, in the thread with `before` those posts.
    @MainActor func clickOther(after before: [Message]) async -> String {
        anglesId += 1
        await openAngles(before + [angles(anglesId)])
        let short = controls().filter { $0.height < 40 && $0.width < 200 }
        guard let other = short.first(where: { r in short.contains { $0 != r && abs($0.minY - r.minY) < 1 && $0.minX > r.maxX } }) else {
            return "no Other… found"
        }
        await click(other)
        return clicked()
    }

    /// the reply box: typing, vim keys, Show more, a decision card's Other…, pasting (1 to 1d)
    @MainActor func replyBoxChecks() async {
        // 1. the reply box: letters type; ⌃W then a letter drops the ⌃W and types the letter
        nav.replyFocus = true
        await settle(0.6)
        let reply = textView(window)
        check("the reply box has the keys", reply != nil, "first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")
        let before = reply?.string ?? ""
        await press("j", "k", "g", "d", "y", "i", "o", "h", "l", "/", "shift+/", window: window)
        let typed = String((textView(window)?.string ?? "").dropFirst(before.count))
        check("j k g d y i o h l / ? type in the reply box", typed == "jkgdyiohl/?", "typed \(typed.debugDescription)")
        let panes = nav.panels.count
        await press("ctrl+w", "x", window: window)
        let after = textView(window)?.string ?? ""
        check("⌃W then x: the ⌃W drops and x is typed", after.hasSuffix("?x") && nav.panels.count == panes && Keys.shared.pending == nil,
              "text ends \(String(after.suffix(3)).debugDescription), panels \(nav.panels.count)")
        // ⇧↩ and ⌥↩ break the line where the caret is, not at the end (James, thread 1018 [9077])
        textView(window)?.string = ""
        await press("a", "b", window: window)
        let typedAB = textView(window)?.string ?? "-"
        if let box = textView(window) { box.setSelectedRange(NSRange(location: 1, length: 0)) }
        await press("shift+enter", window: window)
        let afterShift = textView(window)?.string ?? "-"
        if let box = textView(window) { box.setSelectedRange(NSRange(location: 0, length: 0)) }
        await press("opt+enter", window: window)
        let broken = textView(window)?.string ?? ""
        check("⇧↩ and ⌥↩ break the line at the caret, on any line", broken == "\na\nb",
              "typed \(typedAB.debugDescription), after ⇧↩ \(afterShift.debugDescription), after ⌥↩ \(broken.debugDescription), editor \(String(describing: textView(window).map { type(of: $0) }))")
        textView(window)?.string = before

        // 1b. vim keys in the reply box (James, thread 649 [6925]): off, Esc leaves the box as it always did; on, Esc
        // goes to normal mode and its keys edit; Return sends; Esc in normal mode leaves
        @MainActor func replyBox() -> NSTextView? { textView(window).flatMap { $0.isFieldEditor ? $0 : nil } }
        @MainActor func refill(_ text: String) {               // as typing would, so the box's binding has it
            guard let tv = replyBox() else { return }
            tv.selectAll(nil)
            tv.insertText(text, replacementRange: tv.selectedRange())
        }
        @MainActor func typeText(_ text: String) async {
            for c in text { await press(c == " " ? "space" : c == "@" ? "shift+2" : String(c), window: window, gap: 0.05) }
        }
        await press("escape", window: window)
        await settle(1)                                       // the list takes the keys a moment later
        check("vim off: Esc leaves the reply box", replyBox() == nil,
              "first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")
        model.adoptConfig(AppConfig(version: 50, values: [AppConfig.vimKey: .bool(true)]))
        nav.replyFocus = true
        await settle(0.6)
        refill("")
        await typeText("hello world")
        await press("escape", window: window)
        await settle(0.2)
        check("vim on: Esc goes to normal mode, the cursor a block on the last letter",
              replyBox()?.string == "hello world" && replyBox()?.selectedRange() == NSRange(location: 10, length: 1),
              "\(String(describing: replyBox()?.string.debugDescription)) \(String(describing: replyBox()?.selectedRange()))")
        await vimCursorChecks(window)                       // its shapes: a block, a line (James, thread 649 [14590])
        await press("b", "d", "w", window: window)
        check("bdw deletes the last word", replyBox()?.string == "hello ", String(describing: replyBox()?.string.debugDescription))
        await press("u", window: window)
        check("u puts it back", replyBox()?.string == "hello world", String(describing: replyBox()?.string.debugDescription))
        await press("0", "c", "w", window: window)
        await typeText("bye")
        await press("escape", window: window)
        check("cw changes a word, and what's typed then goes in", replyBox()?.string == "bye world" && replyBox()?.selectedRange() == NSRange(location: 2, length: 1),
              "\(String(describing: replyBox()?.string.debugDescription)) \(String(describing: replyBox()?.selectedRange()))")
        await press("y", "i", "w", "shift+4", "p", "v", "b", "x", window: window)
        check("yiw $ p, then v b x", replyBox()?.string == "bye ", String(describing: replyBox()?.string.debugDescription))
        await press("2", "u", window: window)
        check("2u undoes both", replyBox()?.string == "bye world", String(describing: replyBox()?.string.debugDescription))
        let queued = model.outbox[100]?.count ?? 0
        await press("enter", window: window)
        await settle(0.3)
        check("Return in normal mode sends", (model.outbox[100]?.count ?? 0) == queued + 1 && model.outbox[100]?.last?.body == "bye world"
              && replyBox()?.string == "", "queued \(queued) → \(model.outbox[100]?.count ?? 0), last \(model.outbox[100]?.last?.body ?? "-")")
        await typeText("hi")
        check("after sending, typing again", replyBox()?.string == "hi", String(describing: replyBox()?.string.debugDescription))
        await typeText(" @co")
        await press("escape", window: window)
        await typeText("x")
        check("Esc with the @ list showing hides the list and typing goes on", replyBox()?.string == "hi @cox",
              String(describing: replyBox()?.string.debugDescription))
        await press("escape", window: window)
        check("Esc: still in the box", replyBox() != nil)
        @MainActor func blocked(_ editor: NSTextView?) -> Bool { editor?.subviews.contains { String(describing: type(of: $0)) == "VimBlock" } == true }
        let editor = replyBox(), hadBlock = blocked(editor)            // the window's one field editor, the box's for now
        await press("escape", window: window)
        await settle(1)
        check("then Esc in normal mode leaves it", replyBox() == nil,
              "first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")
        let caret = editor?.insertionPointColor.usingColorSpace(.sRGB)?.alphaComponent ?? 0
        check("…and the window's field editor is as it was, for the next field it edits: no block, its caret's colour back",
              hadBlock && !blocked(editor) && caret > 0, "block before \(hadBlock), after \(blocked(editor)), caret alpha \(caret)")
        nav.replyFocus = true
        await settle(0.6)
        await typeText("j")
        check("back in the box: typing (insert mode)", replyBox()?.string.hasSuffix("j") == true, String(describing: replyBox()?.string.debugDescription))
        model.adoptConfig(AppConfig(version: 51, values: [AppConfig.vimKey: .bool(false)]))
        await settle(0.2)
        await press("escape", window: window)
        await settle(1)
        check("vim off again: Esc leaves the box at once", replyBox() == nil,
              "first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")
        nav.replyFocus = true
        await settle(0.6)

        // 1c. "Show more" (James, thread 1018 [6780]: a click on it did nothing while the thread changed around it, and
        // worked once he'd left the thread and come back): a long post opened (as Show more opens it, OpenPosts) stays
        // open with its decision answered (the post edited in place), the agent's status and next post arriving, and the
        // thread opened again; Show less then folds it. Open, its last step shows (selectable text) and the thread's
        // content is that much taller; folded again, the content is as short as before (the step's text view can linger). Opened as the button does it: accessibility sees nothing of SwiftUI's here to find
        // the button by, and clicks felt for down the post land in its selectable text first
        @MainActor func scrollViews(_ view: NSView) -> [NSScrollView] {
            ((view as? NSScrollView).map { [$0] } ?? []) + view.subviews.flatMap(scrollViews)
        }
        @MainActor func threadHeight() -> CGFloat {                          // SwiftUI's own scroll view: the thread's
            scrollViews(window.contentView!).filter { "\(type(of: $0))".contains("Hosting") }.compactMap { $0.documentView?.frame.height }
                .max() ?? -1
        }
        @MainActor func texts(_ view: NSView) -> [String] {
            ((view as? NSTextField).map { [$0.stringValue] } ?? []) + view.subviews.flatMap(texts)
        }
        /// the post's last step shows, selectable: only past the fold
        @MainActor func open() -> Bool { texts(window.contentView!).contains { $0.contains("Step 8:") } }
        func post(_ id: Int, _ body: String, by who: [String: Any], at: Double) -> Message {
            decode(Message.self, ["id": id, "channel_id": 4, "thread_id": 200, "author": who, "body": body, "kind": "message", "meta": [:],
                                  "created_at": at, "deleted": false, "reply_count": 0, "attachments": [], "attachment_count": 0,
                                  "reactions": [], "mentions": []])
        }
        let table = "| Provider | Models | Access | Time |\n|---|---|---|---|\n"
            + (1...6).map { "| P\($0) | model-\($0)a, model-\($0)b | key exists | ~10–60 s |" }.joined(separator: "\n")
        let planBody = "**Plan: Text to Image node**\n\nNote: two providers.\n\n" + table + "\n\n"
            + (1...8).map { "Step \($0): a line about the plan, long enough to take a line of its own in the thread." }.joined(separator: "\n\n")
        var plan = post(2001, planBody, by: agent, at: now - 300)
        plan.decision = Decision(options: ["Qwen-Image", "Z-Image Turbo", "Skip RunPod for now"], pick: 1, for: [9], asker: "configurate", status: "open")
        let planThread = decode(ForumThread.self, ["id": 200, "channel_id": 4, "title": "Text to Image", "author": james,
                                                   "created_at": now - 3_600, "kind": "thread", "last_post_at": now - 300, "reply_count": 1,
                                                   "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
        model.threadCache[200] = ThreadDetail(thread: planThread, posts: [post(2000, "Can you plan the image node?", by: james, at: now - 900), plan])
        window.makeFirstResponder(nil)
        nav.show(thread: 200)
        await settle(1.2)
        let folded = threadHeight(), foldedShows = open()
        withAnimation { OpenPosts.shared.toggle(plan.id) }
        await settle(0.8)
        let opened = threadHeight(), openShows = open()
        await settle(1.2)                                        // where it settles: VEL-17's anchor left it 196 pt taller at 0.8 s
        let openedLater = threadHeight()
        var answered = plan
        answered.decision = Decision(options: plan.decision!.options, pick: 1, for: [9], asker: "configurate", status: "answered",
                                     answer: DecisionAnswer(memberId: 9, handle: "james", choice: 1, text: nil, at: now, messageId: nil))
        answered.reactions = [Reaction(emoji: "👀", count: 1, handles: ["configurate"], mine: false)]
        model.edited[200] = [answered]
        await settle(0.8)
        let afterEdit = threadHeight(), editShows = open()
        model.threadStatus[200] = [StatusLine(handle: "configurate", name: "Configurate", state: "working", doing: "Reading", since: now)]
        model.arrived[200] = [post(2002, "On it: Qwen-Image.", by: agent, at: now)]
        await settle(0.8)
        let afterPost = threadHeight(), postShows = open()
        nav.show(thread: 100)
        await settle(0.6)
        nav.show(thread: 200)
        await settle(1.2)
        let afterReopen = threadHeight(), reopenShows = open()
        withAnimation { OpenPosts.shared.toggle(plan.id) }
        await settle(0.8)
        let closed = threadHeight(), closedShows = open()
        let steps = opened - folded                              // what opening it added
        check("Show more opens a long post; it stays open as the post is edited, the agent posts and the thread opens again; Show less folds it",
              [foldedShows, openShows, editShows, postShows, reopenShows] == [false, true, true, true, true]
              && steps > 150 && afterEdit >= opened - 1 && afterPost >= afterEdit - 1 && abs(afterReopen - closed - steps) < 40,
              "past the fold shows \([foldedShows, openShows, editShows, postShows, reopenShows, closedShows]); thread \(Int(folded)) pt → open "
              + "\(Int(opened)) (2 s on \(Int(openedLater))) → edited \(Int(afterEdit)) → posted \(Int(afterPost)) → opened again \(Int(afterReopen)) → Show less \(Int(closed))")
        model.threadStatus[200] = nil
        nav.show(thread: 100)
        await settle(0.6)
        nav.replyFocus = true
        await settle(0.6)

        // 1e. a decision card's Other… over a post's pictures (James, thread 1018 [10811]: a click on Other… opened the
        // picture under it): clicked where it's drawn, it opens the card's field and no file, in a thread too short to fill
        // the panel here and at each zoom at the end; and in a thread of two posts a click on each one's face acts on that
        // post. Controls are found by their focus proxies (KeyViewProxy, AppKit's stand-in for a SwiftUI control in the key
        // view loop, in the thread's clip view): Other… is the short one with Already decided on its right
        let shortThread = await clickOther(after: [])
        check("a click on a decision card's Other… opens its field, not the picture under it, in a thread too short to fill the panel",
              shortThread == "its field", shortThread)
        // a 2-post thread: a click on each post's face opens its poster's profile, the top one's and then the lower one's
        var faces: [String] = []
        for (i, who) in [(0, "james"), (1, "configurate")] {
            await openAngles([earlier(0), earlier(1)])
            let face = controls().filter { abs($0.width - $0.height) < 1 && $0.width < 60 }.sorted { $0.maxY > $1.maxY }
            guard face.count == 2 else { faces.append("\(face.count) faces"); break }
            await click(face[i])
            faces.append("\(i == 0 ? "top" : "lower") face: \(clicked())\(clicked() == "opened @\(who)" ? "" : ", not @\(who)")")
        }
        check("in a 2-post thread, a click on each post's face opens that poster's profile",
              faces == ["top face: opened @james", "lower face: opened @configurate"], faces.joined(separator: "; "))
        nav.closeRoutes()
        nav.show(thread: 100)
        await settle(0.6)
        nav.replyFocus = true
        await settle(0.6)

        // 1d. pasting into the reply box (James, thread 1018 [4410]: the app froze on a paste there, most likely of the
        // install line below): long lines, a word wider than the box, many lines, at the end and mid-text, plain and as
        // a post's copied text (rich). Each goes in whole, and a long text is set in lines once for each width it's
        // measured at, not for each of SwiftUI's asks (WrappingFields.Measures: 18,000 characters held the app up for
        // seconds); and so for resizing the window around it, typing after it and ⇧↩ in it. Held up 3 s: a failure,
        // with a stall of 30 s sampled (Pulse). A pasteboard of its own: never the clipboard you use
        let shellLine = #"PATH="$HOME/.cargo/bin:$PATH" sh /private/tmp/claude-501/-Users-jamesbriggs-Documents-message-board/7a3f4116-69be-412b-b4d3-2cdb380e6321/scratchpad/wt-install/node/packaging/install-macos.sh --with-wakes --with-terminals"#
        let pastes: [(String, String)] = [
            ("the install line", shellLine),
            ("it 12 times on one line", Array(repeating: shellLine, count: 12).joined(separator: " ")),
            ("a 4,000-letter word", String(repeating: "aB3/-x9Q", count: 500)),
            ("80 lines", (1...80).map { "line \($0): \(shellLine)" }.joined(separator: "\n")),
            ("Windows line ends and tabs", (1...20).map { "\t\($0)\tcol\tcol" }.joined(separator: "\r\n")),
        ]
        let board = NSPasteboard.withUniqueName()
        @MainActor func paste(_ text: String, rich: Bool) -> Bool {
            guard let box = replyBox() else { return false }
            board.clearContents()
            if rich {                                        // as selected text in a post copies: styled, with a link
                let styled = NSAttributedString(string: text, attributes: [.font: NSFont.systemFont(ofSize: 15),
                                                                            .link: URL(string: "https://example.com")!])
                if let rtf = try? styled.data(from: NSRange(location: 0, length: styled.length),
                                              documentAttributes: [.documentType: NSAttributedString.DocumentType.rtf]) {
                    board.setData(rtf, forType: .rtf)
                }
            }
            board.setString(text, forType: .string)
            return box.readSelection(from: board)            // what ⌘V does with the clipboard
        }
        func plain(_ s: String) -> String { s.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n") }
        var made: Int { WrappingFields.Measures.made }
        pulse.start()
        for (name, text) in pastes {
            for rich in [false, true] {
                refill("hi ")
                await settle(0.2)
                let before = made
                pulse.arm(true)
                let took = paste(text, rich: rich)
                await settle(0.8)
                let held = pulse.longestMs
                pulse.arm(false)
                let got = replyBox()?.string ?? "", set = made - before
                check("pasting \(name)\(rich ? ", copied from a post" : ""): all of it goes in, set in lines a few times at most",
                      took && plain(got) == plain("hi " + text) && set <= 6 && held < 3000,
                      "pasted \(took), \(got.count) of \(3 + text.count) characters, set in lines \(set) times, held up \(Int(held)) ms at most")
            }
        }
        // the install line at every window width over 400 pt (a layout loop needs the text to wrap differently at two
        // widths a hair apart): no width holds the main thread up
        refill("hi " + shellLine)
        await settle(0.4)
        pulse.arm(true)
        var slowest = (width: 0.0, ms: 0.0)
        for step in 0..<200 {
            let width = size.width - Double(step) * 2
            pulse.arm(true)
            window.setContentSize(NSSize(width: width, height: size.height))
            await settle(0.03)
            if pulse.longestMs > slowest.ms { slowest = (width, pulse.longestMs) }
        }
        pulse.arm(false)
        window.setContentSize(size)
        await settle(0.4)
        check("the install line in the box, the window 1400 to 1002 pt wide in 2 pt steps: never held up 3 s",
              slowest.ms < 3000, "slowest at \(Int(slowest.width)) pt, \(Int(slowest.ms)) ms")
        refill("start end")
        replyBox()?.setSelectedRange(NSRange(location: 6, length: 0))
        let madeBefore = made
        pulse.arm(true)
        let midTook = paste(pastes[3].1, rich: false)
        await settle(0.8)
        for width in [size.width - 500, size.width] {        // the box narrower and back, with 80 long lines in it
            window.setContentSize(NSSize(width: width, height: size.height))
            await settle(0.6)
        }
        await press("z", window: window)
        let typedAfter = replyBox()?.string ?? ""
        replyBox()?.setSelectedRange(NSRange(location: 2, length: 0))
        await press("shift+enter", window: window)
        let brokenAfter = replyBox()?.string ?? ""
        let heldMid = pulse.longestMs
        pulse.arm(false)
        let setMid = made - madeBefore
        check("pasting 80 lines mid-text, resizing the window, typing and ⇧↩ after: in place, set in lines once a width or a change",
              midTook && plain(typedAfter) == plain("start " + pastes[3].1 + "zend") && brokenAfter.hasPrefix("st\nart ") && setMid <= 80
              && heldMid < 3000,
              "pasted \(midTook), \(typedAfter.count) characters, starts \(String(brokenAfter.prefix(8)).debugDescription), set in lines \(setMid) times, held up \(Int(heldMid)) ms at most")
        window.setContentSize(size)
        await settle(0.4)
        board.releaseGlobally()
        refill(before)
    }
    await replyBoxChecks()

    /// the thread list, splits, the sidebar and New Panel, a terminal's keys, keys from a config (2 to 6)
    @MainActor func panelKeyChecks() async {
        // 2. the thread list
        nav.listFocus = true
        await settle(0.6)
        check("the thread list has the keys", nav.keysIn == .list, "first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")
        nav.show(thread: 102)
        await settle(0.2)
        await press("j", window: window)
        let j = nav.thread
        await press("k", "k", window: window)
        let k = nav.thread
        check("j / k move down and up the list", j == 103 && k == 101, "j → \(j.map(String.init) ?? "nil"), k k → \(k.map(String.init) ?? "nil")")
        await press("shift+g", window: window)
        let bottom = nav.thread
        await press("g", "g", window: window)
        let top = nav.thread
        check("G goes to the bottom, gg to the top", bottom == 105 && top == 100, "G → \(bottom ?? -1), gg → \(top ?? -1)")
        await press("l", window: window)
        await settle(0.4)
        let posts = window.firstResponder
        check("l goes into the thread's posts", nav.keysIn == nil && !(posts is NSTextView),
              "keys in \(String(describing: nav.keysIn)), first responder \(String(describing: posts.map { type(of: $0) }))")
        nav.listFocus = true
        await settle(0.5)
        await press("enter", window: window)
        await settle(0.5)
        check("↩ in the list goes to the reply box", textView(window) != nil, "first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")

        // 3. ⌃W v splits, ⌃W h moves left
        window.makeFirstResponder(nil)
        await settle(0.3)
        let one = nav.panels.count
        await press("ctrl+w", "v", window: window)
        await settle(0.4)
        let leaves = nav.panels.tree.leaves.map(\.id)
        check("⌃W v splits", nav.panels.count == one + 1, "panels \(one) → \(nav.panels.count)")
        let right = nav.panels.focused
        window.makeFirstResponder(nil)
        await settle(0.3)
        await press("ctrl+w", "h", window: window)
        await settle(0.3)
        check("⌃W h moves to the panel on the left", right == leaves.last && nav.panels.focused == leaves.first,
              "focused \(right == leaves.last ? "right" : "?") → \(nav.panels.focused == leaves.first ? "left" : "not left")")

        // 4. ⌘B shows and hides the sidebar, ⌘D splits
        @MainActor func sidebarShown() -> Bool? {
            guard let split = splitItems(window.contentView!).first, let first = split.arrangedSubviews.first else { return nil }
            return !split.isSubviewCollapsed(first) && first.frame.width > 1
        }
        let shown = sidebarShown()
        await press("cmd+b", window: window)
        await settle(0.8)
        let hidden = sidebarShown()
        await press("cmd+b", window: window)
        await settle(0.8)
        let again = sidebarShown()
        check("⌘B hides the sidebar and shows it again", shown == true && hidden == false && again == true,
              "\(String(describing: shown)) → \(String(describing: hidden)) → \(String(describing: again))")
        /// ⌘D's New Panel goes where there's room (James, thread 5179 [10150]), and the checks after these were written
        /// for a row of panels, as ⌘D split right: the new one goes to the right of the one it came from
        @MainActor func backInRow(from: UUID) {
            let made = nav.panels.focused
            guard made != from else { return }
            nav.panels.move(made, onto: from, .right)
            nav.panels.focus(made)
        }
        let two = nav.panels.count
        let fromTwo = nav.panels.focused
        await press("cmd+d", window: window)
        await settle(0.3)
        check("⌘D opens a panel", nav.panels.count == two + 1, "panels \(two) → \(nav.panels.count)")
        backInRow(from: fromTwo)
        await settle(0.3)

        // 5. a terminal with the focus keeps ⌃W and ⌃C; ⌘D still splits
        var stopped = 0
        let watch = NotificationCenter.default.addObserver(forName: .threadCommand, object: nil, queue: .main) { _ in stopped += 1 }
        window.makeFirstResponder(terminal)
        await settle(0.2)
        check("a terminal has the keys", window.firstResponder === terminal)
        bytes.sent = []
        let three = nav.panels.count
        await press("ctrl+w", window: window)
        await settle(0.2)
        check("⌃W reaches the terminal", bytes.sent.contains([0x17]) && Keys.shared.pending == nil, "sent \(bytes.sent)")
        await press("ctrl+c", window: window)
        await settle(0.2)
        check("⌃C reaches the terminal, and stops no agent", bytes.sent.contains([0x03]) && stopped == 0, "sent \(bytes.sent), stops \(stopped)")
        let fromThree = nav.panels.focused
        await press("cmd+d", window: window)
        await settle(0.3)
        check("⌘D still opens a panel from a terminal", nav.panels.count == three + 1 && !bytes.sent.contains { $0.contains(0x64) },
              "panels \(three) → \(nav.panels.count)")
        backInRow(from: fromThree)
        await settle(0.3)
        NotificationCenter.default.removeObserver(watch)

        // 6. yours: New Panel on ⌘E, and ⌘D no longer
        window.makeFirstResponder(nil)
        model.adoptConfig(AppConfig(version: 99, values: ["app.keys.panels.new": .array([.string("cmd+e")])]))
        await settle(0.3)
        let four = nav.panels.count
        let fromFour = nav.panels.focused
        await press("cmd+e", window: window)
        await settle(0.3)
        let withE = nav.panels.count
        backInRow(from: fromFour)
        await settle(0.3)
        await press("cmd+d", window: window)
        await settle(0.3)
        check("a config change: ⌘E opens a panel, ⌘D doesn't", withE == four + 1 && nav.panels.count == withE
              && Keys.shared.shortcut("panels.new") == KeyboardShortcut("e", modifiers: .command),
              "⌘E: \(four) → \(withE), ⌘D: → \(nav.panels.count), menu key \(Keys.shared.menuKey("panels.new")?.symbol ?? "none")")
    }
    await panelKeyChecks()

    /// your keys move the focus, panels in the header, full screen, pickers, terminal panels (7 to 8f)
    @MainActor func focusChecks() async {
        // 7. James's keys (thread 1018 [7106]): ⌥H ⌥L set with `pointman config set`, so they come as a config.updated;
        // they move the focus from a panel, from the reply box and from a terminal, where ⌃W stays the shell's
        let config: [String: Any] = ["version": 120, "updatedBy": TypedJSON.id("mem", 9),
                                     "values": ["app.keys.panels.focus_left": ["opt+h"], "app.keys.panels.focus_right": ["opt+l"]]]
        guard let event = TypedJSON.event("999", "config.updated", ["config": config], linked: ["members": [TypedJSON.james]]) else {
            stop("a config.updated doesn't decode")
        }
        model.apply([event])
        await settle(0.3)
        check("a config.updated gives ⌥H and ⌥L", Keys.shared.keys("panels.focus_left").map(\.description) == ["opt+h"]
              && Keys.shared.keys("panels.focus_right").map(\.description) == ["opt+l"],
              "left \(Keys.shared.keys("panels.focus_left").map(\.description)), version \(model.config?.version ?? -1)")
        @MainActor func across(_ key: String, from start: UUID, _ first: NSResponder?) async -> UUID {
            nav.panels.focus(start)
            window.makeFirstResponder(first)
            await settle(0.3)
            await press(key, window: window)
            await settle(0.3)
            return nav.panels.focused
        }
        let row = nav.panels.tree.leaves.map(\.id)
        let fromPanel = await across("opt+h", from: row[1], nil)
        let back = await across("opt+l", from: row[0], nil)
        check("⌥H and ⌥L move the focus across the panels", fromPanel == row[0] && back == row[1],
              "⌥H → \(row.firstIndex(of: fromPanel) ?? -1), ⌥L → \(row.firstIndex(of: back) ?? -1) of \(row.count)")
        nav.panels.focus(row[1])
        nav.replyFocus = true
        await settle(0.6)
        let typing = textView(window)?.string ?? ""
        let fromReply = await across("opt+h", from: row[1], window.firstResponder)
        check("⌥H moves the focus from the reply box", fromReply == row[0] && textView(window)?.string ?? typing == typing,
              "→ \(row.firstIndex(of: fromReply) ?? -1), first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")
        bytes.sent = []
        let fromTerminal = await across("opt+h", from: row[1], terminal)
        check("⌥H moves the focus from a terminal, and isn't typed there", fromTerminal == row[0] && bytes.sent.isEmpty,
              "→ \(row.firstIndex(of: fromTerminal) ?? -1), sent \(bytes.sent)")
        window.makeFirstResponder(terminal)
        await settle(0.2)
        await press("ctrl+w", window: window)
        await settle(0.2)
        check("⌃W still reaches the terminal", bytes.sent.contains([0x17]) && Keys.shared.pending == nil, "sent \(bytes.sent)")

        // 8. what you type goes with the focus (1018 [7147]): two threads side by side, ⌥H from the right one's reply box
        // lands in the left one's, from its posts in the left one's posts, and from a terminal in the left one's reply box
        window.makeFirstResponder(nil)
        nav.panels.focus(nav.panels.tree.leaves.last!.id)
        nav.panels.split(.h, content: .thread(102))
        nav.panels.split(.h, content: .thread(103))
        await settle(0.6)
        let pair = nav.panels.tree.leaves.map(\.id).suffix(2)
        let (west, east) = (pair.first!, pair.last!)
        nav.replyFocus = true
        await settle(0.6)
        let rightBox = textView(window)?.delegate as AnyObject?
        let movedFromReply = await across("opt+h", from: east, window.firstResponder)
        await settle(0.4)
        let leftBox = textView(window)?.delegate as AnyObject?
        check("⌥H from a reply box: typing goes on in the left thread's", movedFromReply == west && nav.thread == 102
              && rightBox != nil && leftBox != nil && leftBox !== rightBox,
              "focused left \(movedFromReply == west), thread \(nav.thread ?? -1), boxes \(rightBox != nil) → \(leftBox != nil), same \(leftBox === rightBox)")
        nav.panels.focus(east)
        await settle(0.4)
        nav.postsFocus = true
        await settle(0.5)
        let postsBefore = window.firstResponder.map { "\(type(of: $0))" } ?? "nil"
        let movedFromPosts = await across("opt+h", from: east, window.firstResponder)
        await settle(0.4)
        check("⌥H from a thread's posts: the left thread's posts have the keys", movedFromPosts == west && nav.thread == 102
              && textView(window) == nil && window.firstResponder !== window,
              "thread \(nav.thread ?? -1), first responder \(postsBefore) → \(window.firstResponder.map { "\(type(of: $0))" } ?? "nil")")
        let movedFromTerminal = await across("opt+h", from: east, terminal)
        await settle(0.4)
        check("⌥H from a terminal: typing goes on in the left thread's reply box", movedFromTerminal == west && textView(window) != nil,
              "first responder \(window.firstResponder.map { "\(type(of: $0))" } ?? "nil")")

        // 8b. several panels go up into the window's header (James, thread 5827 [6509]: 52 pt of empty sky over them), the
        // window's buttons clear of them, and what's up there is each panel's: a click in a thread's title selects it, and
        // a drag from the panel's top (where the strip, turned off, picks it up) isn't the window's to move
        // a panel under the right one, its top mid-window: what a click and a drag do there, out of the header
        nav.panels.focus(east)
        nav.panels.split(.v, content: .thread(104))
        let south = nav.panels.focused
        let kept = model.config
        var hiddenBar = kept?.values ?? [:]
        hiddenBar[AppConfig.barKey] = .string("hidden")
        model.adoptConfig(AppConfig(version: (kept?.version ?? 0) + 1, values: hiddenBar))
        window.makeFirstResponder(nil)
        await settle(0.8)
        let header = window.frame.height - window.contentLayoutRect.height
        let tops = [west, east].map { PanelKeys.frames[$0]?.minY ?? -1 }
        let themeFrame = window.contentView!.superview!
        @MainActor func inTitleBar(_ view: NSView?) -> Bool {
            var at = view
            while let v = at {
                if String(describing: type(of: v)).hasPrefix("NSTitlebar") { return true }
                at = v.superview
            }
            return false
        }
        // a point in the content's top-left points, in the window's
        func inWindow(_ p: CGPoint) -> NSPoint { NSPoint(x: p.x, y: window.contentView!.bounds.height - p.y) }
        var titleBarHits: [String] = []
        for id in [west, east] {
            guard let f = PanelKeys.frames[id] else { continue }
            for dy in [8.0, 24, 44] {
                let p = themeFrame.convert(inWindow(CGPoint(x: f.minX + 60, y: f.minY + dy)), from: nil)
                let hit = themeFrame.hitTest(p)
                if inTitleBar(hit) {
                    var chain: [String] = [], at = hit
                    while let v = at, chain.count < 6 { chain.append("\(type(of: v))"); at = v.superview }
                    titleBarHits.append("\(Int(dy)) pt into \(id == west ? "left" : "right"): \(chain.joined(separator: "<"))")
                }
            }
        }
        var buttonsOver: [String] = []
        for item in window.toolbar?.items ?? [] {
            guard let view = item.view, view.window != nil, !item.isHidden else { continue }
            let r = view.convert(view.bounds, to: nil)
            let top = CGRect(x: r.minX, y: window.contentView!.bounds.height - r.maxY, width: r.width, height: r.height)
            if [west, east].contains(where: { PanelKeys.frames[$0]?.intersects(top) == true }) { buttonsOver.append(item.itemIdentifier.rawValue) }
        }
        check("two panels go up into the header, the window's buttons clear of them, and nothing of the title bar's over them",
              header > 30 && tops.allSatisfy { abs($0 - PanelsView.gap) < 1 } && buttonsOver.isEmpty && titleBarHits.isEmpty,
              "header \(Int(header)) pt, panels' tops \(tops.map { Int($0) }), buttons over them \(buttonsOver), title bar's \(titleBarHits)")
        var pressNumber = 1000
        @MainActor func mouse(_ type: NSEvent.EventType, _ p: CGPoint) {
            if type == .leftMouseDown { pressNumber += 1 }                       // a press and what follows it share a number
            if let e = NSEvent.mouseEvent(with: type, location: inWindow(p), modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                          windowNumber: window.windowNumber, context: nil, eventNumber: pressNumber, clickCount: 1,
                                          pressure: type == .leftMouseUp ? 0 : 1) { NSApp.postEvent(e, atStart: false) }
        }
        var reached: [String] = []
        @MainActor func typingIn() -> String {
            let field = (window.firstResponder as? NSTextView).flatMap { $0.isFieldEditor ? $0.delegate as? NSTextField : nil }
            return field.map { $0.isEditable ? "the reply box" : "its title" } ?? "nothing"
        }
        for id in [west, east, south] {
            guard let f = PanelKeys.frames[id] else { continue }
            let side = id == west ? "left" : id == east ? "right" : "lower"
            window.makeFirstResponder(nil)
            await settle(0.2)
            mouse(.leftMouseDown, CGPoint(x: f.minX + 30, y: f.minY + 24))      // in the thread's title, in the header
            mouse(.leftMouseUp, CGPoint(x: f.minX + 30, y: f.minY + 24))
            await settle(0.05)
            let first = typingIn()
            await settle(0.4)
            reached.append("\(side) click: \(first), then \(typingIn())")
            let from = CGPoint(x: f.minX + f.width / 2, y: f.minY + 10)        // the panel's top, in the header
            let origin = window.frame.origin
            mouse(.leftMouseDown, from)
            await settle(0.05)
            for step in 1...6 {
                mouse(.leftMouseDragged, CGPoint(x: from.x, y: from.y + CGFloat(step) * 8))
                await settle(0.03)
            }
            await settle(0.4)
            reached.append("\(side) drag: \(nav.panels.moving.panel == id ? "picked up" : "nothing")\(window.frame.origin == origin ? "" : ", moved the window")")
            await press("escape", window: window)                                // put back where it was
            mouse(.leftMouseUp, CGPoint(x: from.x, y: from.y + 48))
            await settle(0.4)
        }
        let tops2 = [west, east, south].map { Int(PanelKeys.frames[$0]?.minY ?? -1) }
        nav.panels.close(south)
        await settle(0.4)
        // posted drags reach no panel's SwiftUI drag in this background app, in the header or below it (the lower panel):
        // what's checked of a drag is that AppKit doesn't take one from the header to move the window
        check("in the header, a click in each panel's thread title selects it, as in a panel below; a drag there doesn't move the window",
              reached.filter { $0.contains("click: its title, then its title") }.count == 3 && !reached.contains { $0.contains("moved the window") }
              && nav.panels.tree.leaves.map(\.id).suffix(2) == [west, east], "\(reached), tops \(tops2)")
        // 8c. the title bar over raised panels isn't the window's to drag (James, 1018 [9820]: a drag on a panel's bar
        // moved the whole window); over the list it still is. AppKit's own drag region for the window (its title bar,
        // less the views that don't move it), read as it hands it to the window server: a posted drag can't show it
        @MainActor func dragRegion() -> [NSRect]? {
            let sel = NSSelectorFromString("_lastDragRegionDataDescription")
            guard window.responds(to: sel), let text = window.perform(sel)?.takeUnretainedValue() as? String else { return nil }
            return text.split(separator: "\n").compactMap { line in
                let t = line.trimmingCharacters(in: .whitespaces)
                return t.hasPrefix("{{") ? NSRectFromString(t) : nil
            }
        }
        await settle(0.3)
        let region = dragRegion()
        func draggable(_ p: CGPoint) -> Bool { region?.contains { $0.contains(inWindow(p)) } == true }
        let overPanels = [west, east].flatMap { id in [10.0, 30, 46].map { dy in
            CGPoint(x: (PanelKeys.frames[id]?.midX ?? 0), y: (PanelKeys.frames[id]?.minY ?? 0) + dy) } }
        let overList = CGPoint(x: (PanelKeys.frames.values.map(\.minX).min() ?? 0) - 60, y: 20)   // the list's own header
        check("the title bar over raised panels doesn't drag the window, over the list it does",
              region != nil && !overPanels.contains(where: draggable) && draggable(overList),
              "region \(region.map { "\($0.count) rects" } ?? "unknown"), over panels \(overPanels.filter(draggable).map { "\(Int($0.x)),\(Int($0.y))" }), over the list \(draggable(overList)); held \(window.standardWindowButton(.closeButton)?.superview?.subviews.filter { "\(type(of: $0))".contains("Held") }.map { NSStringFromRect($0.frame) } ?? []), panels \([west, east].map { NSStringFromRect(PanelKeys.frames[$0] ?? .zero) })")

        // 8d. full screen (James, 1018 [9764]: the top turned grey over the panels' tops a while after going in): the
        // panels stay under the toolbar there, and go up again after; and the toolbar's own window keeps its backgrounds
        // hidden, one AppKit shows again and one it adds as the bar moves. A stand-in bar, as full screen itself would
        // take over a screen of yours; the state set as the window's notifications set it (FullScreenToolbar), as
        // posting AppKit's own left the app half in full screen, and every key check after it failed
        FullScreenState.shared.on = true                                         // as the window starts to go in
        await settle(0.8)
        let fullTops = [west, east].map { PanelKeys.frames[$0]?.minY ?? -1 }
        FullScreenState.shared.on = false                                        // and to come out
        await settle(0.8)
        let afterTops = [west, east].map { PanelKeys.frames[$0]?.minY ?? -1 }
        check("in full screen the panels stay under the toolbar, and go up into the header again after",
              fullTops.allSatisfy { $0 >= header + PanelsView.gap - 1 } && afterTops.allSatisfy { abs($0 - PanelsView.gap) < 1 },
              "tops in full screen \(fullTops.map { Int($0) }), after \(afterTops.map { Int($0) }), header \(Int(header))")
        let bar = NSWindow(contentRect: NSRect(x: -9000, y: 1300, width: 600, height: 52), styleMask: [.borderless], backing: .buffered, defer: false)
        bar.isReleasedWhenClosed = false
        let material = NSVisualEffectView(frame: NSRect(x: 0, y: 0, width: 600, height: 52))
        let backing = SmokeTitlebarBackgroundView(frame: material.frame)
        bar.contentView?.addSubview(material)
        bar.contentView?.addSubview(backing)
        FullScreenToolbar.keepClear(bar, of: window)
        let hidAtOnce = material.isHidden && backing.isHidden
        material.isHidden = false                                                // AppKit showing it again
        await settle(0.2)
        let hidAgain = material.isHidden
        let added = SmokeTitlebarBackgroundView(frame: material.frame)           // and adding one, as the bar moves
        bar.contentView?.addSubview(added)
        bar.setFrameOrigin(NSPoint(x: -9000, y: 1280))
        await settle(0.3)
        let hidAdded = added.isHidden
        FullScreenToolbar.stopKeeping()
        material.isHidden = false
        await settle(0.2)
        check("full screen's toolbar window: its backgrounds hidden, one shown again hidden again, one added as it moves hidden",
              hidAtOnce && hidAgain && hidAdded && !material.isHidden && bar.backgroundColor == .clear,
              "at once \(hidAtOnce), shown again \(hidAgain), added \(hidAdded), let go \(!material.isHidden)")
        bar.orderOut(nil)
        if let kept { model.adoptConfig(AppConfig(version: kept.version + 2, values: kept.values)) }
        window.makeFirstResponder(nil)
        await settle(0.4)

        // 8c. a panel waiting for what goes in it (What goes here?) moves as any other (James, 1018 [9759]): with bars shown
        // on hover (the default) it had no bar, and its empty top took no hover or drag, so the mouse couldn't move it. Its
        // bar shows now, pointer or not: a click on its × closes it. And from its picker's field, ⌃⇧⌘← moves it
        var noBar = kept?.values ?? [:]
        noBar[AppConfig.barKey] = .string("hover")
        model.adoptConfig(AppConfig(version: (kept?.version ?? 0) + 3, values: noBar))
        let roomBefore = window.frame
        window.setFrame(NSRect(x: roomBefore.minX, y: roomBefore.minY, width: roomBefore.width + 1600, height: roomBefore.height),
                        display: true)                                            // three panels, each with room for its bar
        nav.panels.focus(east)
        nav.panels.split(.h)
        let blank = nav.panels.focused
        nav.panels.even()
        await settle(1.0)
        let picking = (window.firstResponder as? NSTextView)?.isFieldEditor == true
        let leavesBefore = nav.panels.tree.leaves.map(\.id)
        await press("ctrl+shift+cmd+left", window: window)
        await settle(0.5)
        let leavesAfter = nav.panels.tree.leaves.map(\.id)
        let movedLeft = (leavesBefore.firstIndex(of: blank) ?? 0) - (leavesAfter.firstIndex(of: blank) ?? 0)
        var closedByBar = false, hitThere = "-"
        if let f = PanelKeys.frames[blank] {
            let at = CGPoint(x: f.maxX - Space.s - 12, y: f.minY + 15)            // its bar's ×, at the bar's right end
            var chain: [String] = [], v = themeFrame.hitTest(themeFrame.convert(inWindow(at), from: nil))
            while let view = v, chain.count < 5 { chain.append("\(type(of: view))".prefix(28).description); v = view.superview }
            hitThere = "\(Int(at.x)),\(Int(at.y)) in \(Int(f.minX)),\(Int(f.minY)) \(Int(f.width))×\(Int(f.height)): \(chain.joined(separator: "<"))"
            mouse(.leftMouseDown, at)
            mouse(.leftMouseUp, at)
            await settle(0.6)
            closedByBar = !nav.panels.tree.leaves.contains { $0.id == blank }
        }
        check("an empty panel moves as any other: ⌃⇧⌘← from its picker's field, and its bar shows with bars on hover (a click on its × closes it)",
              picking && movedLeft == 1 && closedByBar,
              "picker had the keys \(picking), moved \(movedLeft) to the left, closed by its bar's × \(closedByBar) (hit \(hitThere))")
        if !closedByBar { nav.panels.close(blank) }

        // 8d. a picker's numbers pick its rows (James, 1018 [6652], [9944]: 1 and 2 did nothing on What goes here? and on
        // Open a terminal, both KeyPicker): with its field's caret, and with the panel focused but no caret in the field, as
        // in James's screenshots
        nav.panels.focus(east)
        nav.panels.split(.h)
        let numbered = nav.panels.focused
        nav.panels.even()
        await settle(1.0)
        @MainActor func kind(_ id: UUID) -> String { nav.panels.tree.leaves.first { $0.id == id }?.content?.kind.rawValue ?? "nothing" }
        // the caret in the panel's own field (its placeholder, inside its frame)
        @MainActor func pickerField(_ id: UUID) -> NSTextField? {
            func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
            guard let f = PanelKeys.frames[id], let root = window.contentView else { return nil }
            return all(root).compactMap { $0 as? NSTextField }.first { field in
                let r = field.convert(field.bounds, to: nil)
                return field.placeholderString == "Find what goes here" && f.contains(CGPoint(x: r.midX, y: root.bounds.height - r.midY))
            }
        }
        if let field = pickerField(numbered) { window.makeFirstResponder(field) }
        await settle(0.4)
        let caret = (window.firstResponder as? NSTextView)?.isFieldEditor == true
        await press("2", window: window)
        await settle(0.6)
        let withCaret = kind(numbered)
        nav.panels.set(numbered, content: nil)
        await settle(0.8)
        nav.panels.focus(numbered)
        window.makeFirstResponder(nil)
        await settle(0.4)
        await press("1", window: window)
        await settle(0.6)
        let withoutCaret = kind(numbered)
        check("a picker's numbers pick its rows: 2 is Project with its field's caret, 1 is Thread with the panel focused and no caret",
              withCaret == PanelKind.project.rawValue && withoutCaret == PanelKind.thread.rawValue,
              "caret \(caret): 2 → \(withCaret); no caret: 1 → \(withoutCaret)")
        nav.panels.close(numbered)
        window.setFrame(roomBefore, display: true)
        if let kept { model.adoptConfig(AppConfig(version: kept.version + 4, values: kept.values)) }
        window.makeFirstResponder(nil)
        await settle(0.4)

        // 8e. as many terminal panels as you open (James, 1018 [10056]: "I can only open one terminal panel at a time"): with
        // a terminal panel there, What goes here? still takes 4 for Terminal (it was "in another panel"), and two panels each
        // draw their own shell
        window.setFrame(NSRect(x: roomBefore.minX, y: roomBefore.minY, width: roomBefore.width + 1600, height: roomBefore.height),
                        display: true)
        nav.panels.focus(east)
        nav.panels.split(.h, content: PanelContent(kind: .terminal))
        let firstTerminal = nav.panels.focused
        nav.panels.split(.h)
        let secondTerminal = nav.panels.focused
        nav.panels.even()
        window.makeFirstResponder(nil)
        await settle(1.0)
        await press("4", window: window)
        await settle(0.6)
        let fourth = kind(secondTerminal)
        let shells = [TerminalSession(.shell(on: "mac-m4", in: nil)), TerminalSession(.shell(on: "nixos", in: nil))]
        model.terminals.append(contentsOf: shells)
        for (id, shell) in zip([firstTerminal, secondTerminal], shells) {
            nav.panels.set(id, content: PanelContent(kind: .terminal, session: shell.id.uuidString))
        }
        await settle(1.0)
        let heldShells = [firstTerminal, secondTerminal].compactMap { id in nav.panels.tree.leaves.first { $0.id == id }?.content?.session }
        let shellsDrawn = shells.map { $0.onScreen }
        check("as many terminal panels as you open: with one there, What goes here? takes 4 for Terminal, and two panels draw their own shells",
              fourth == PanelKind.terminal.rawValue && heldShells == shells.map(\.id.uuidString) && shellsDrawn == [true, true],
              "4 → \(fourth); panels hold \(heldShells.count) of 2 shells, drawn \(shellsDrawn)")
        for shell in shells { model.dismissTerminal(shell) }
        nav.panels.close(secondTerminal)
        nav.panels.close(firstTerminal)
        window.setFrame(roomBefore, display: true)
        window.makeFirstResponder(nil)
        await settle(0.4)

        // 8f. an agent's terminal, opened from its thread, is a terminal panel like any other (James, 5179 [10123]: it had a
        // pane of its own on the window's right): it gets a panel beside the focused one, focused, read-only to start, and
        // Take over and Give back are on its bar. As openTerminal does before its stream, then a stream that says it's open.
        // Its pane is bigger than the panel, so its font is fitted smaller, and settles (it flipped between two for ever)
        var barShown = kept?.values ?? [:]
        barShown[AppConfig.barKey] = .string("always")
        model.adoptConfig(AppConfig(version: (kept?.version ?? 0) + 5, values: barShown))
        window.setFrame(NSRect(x: roomBefore.minX, y: roomBefore.minY, width: roomBefore.width + 1600, height: roomBefore.height),
                        display: true)
        nav.panels.focus(east)
        await settle(0.4)
        let panelsBefore = nav.panels.tree.leaves.count
        let agentTerminal = TerminalSession(.session("scene", on: "mac-m4"))
        model.terminals.append(agentTerminal)
        model.terminal = agentTerminal
        Task { await agentTerminal.start(socket: { OpenedSocket() }, open: { _ in "term_1" }, sealedKey: "") }
        await settle(2.5)
        let holder = nav.panels.tree.leaves.first { $0.content?.session == agentTerminal.id.uuidString }
        let agentOpened = (agentTerminal.isLive, agentTerminal.keysOn, PanelTitles.subtitle(holder?.content, model: model) ?? "-")
        var agentFonts: [Float] = []
        for _ in 0..<4 {
            agentFonts.append(MacTerminalViewCache.view(for: agentTerminal).fontSize ?? 0)
            await settle(0.3)
        }
        let fitted = agentFonts[0] >= 7 && agentFonts[0] < Float(TerminalEngine.fontSize) && Set(agentFonts).count == 1
        var tookOver = false, gaveBack = false
        if let id = holder?.id, let f = PanelKeys.frames[id] {
            let at = CGPoint(x: f.maxX - 150, y: f.minY + 15)                   // Take over, left of the bar's four buttons
            mouse(.leftMouseDown, at)
            mouse(.leftMouseUp, at)
            await settle(0.6)
            tookOver = agentTerminal.keysOn
            mouse(.leftMouseDown, at)                                             // Give back, in its place
            mouse(.leftMouseUp, at)
            await settle(0.6)
            gaveBack = tookOver && !agentTerminal.keysOn
        }
        check("an agent's terminal opened from its thread gets a terminal panel, focused and read-only, its font fitted and still, with Take over and Give back on its bar",
              holder != nil && nav.panels.focused == holder?.id && nav.panels.tree.leaves.count == panelsBefore + 1
              && agentOpened.0 && !agentOpened.1 && agentOpened.2.contains("read-only") && fitted && tookOver && gaveBack,
              "panel \(holder != nil), focused \(nav.panels.focused == holder?.id), panels \(panelsBefore) → \(nav.panels.tree.leaves.count), "
              + "live \(agentOpened.0), keys \(agentOpened.1), bar says \"\(agentOpened.2)\", fonts \(agentFonts), took over \(tookOver), gave back \(gaveBack)")
        model.dismissTerminal(agentTerminal)
        if let id = holder?.id { nav.panels.close(id) }
        window.setFrame(roomBefore, display: true)
        if let kept { model.adoptConfig(AppConfig(version: kept.version + 6, values: kept.values)) }
        window.makeFirstResponder(nil)
        await settle(0.4)
    }
    await focusChecks()

    /// links, Today, the View menu, the app's zoom and the window around it (9 to 11)
    @MainActor func zoomChecks() async {
        // 9. app.links.open (5404 [7152]): a web link opens in a page panel beside the thread, or is the browser's
        let pages = { nav.panels.tree.leaves.filter { $0.content?.kind == .page }.count }
        let pagesBefore = pages()
        let example = URL(string: "https://example.com/a")!
        let inBrowser = nav.handle(example, links: .browser)
        let inPane = nav.handle(example, links: .pane)
        await settle(0.3)
        check("a web link: a page panel with pane, the browser's with browser", !inBrowser && inPane && pages() == pagesBefore + 1
              && nav.panels.focusedPanel?.content?.url == example.absoluteString,
              "browser handled \(inBrowser), pane handled \(inPane), pages \(pagesBefore) → \(pages())")
        check("a mailto: link stays the system's", !nav.handle(URL(string: "mailto:a@b.c")!, links: .pane))
        // a sign-in's page is named for its extension, not the sign-in site (James, Rota thread 8028 [8035]); the page
        // panel then shows the example again, as the checks after this one had it
        let signIn = URL(string: "https://claude.ai/oauth/authorize?code=true&state=smoke")!
        SignInPages.opened(signIn, by: "rota")
        _ = nav.handle(signIn, links: .pane)
        await settle(0.3)
        let signInPage = nav.panels.focusedPanel?.content
        _ = nav.handle(example, links: .pane)
        await settle(0.3)
        let pageAgain = nav.panels.focusedPanel?.content
        check("a sign-in's page panel is titled Rota; another page by its host",
              signInPage?.url == signIn.absoluteString && PanelTitles.title(signInPage, model: model) == "Rota"
              && pageAgain?.url == example.absoluteString && PanelTitles.title(pageAgain, model: model) == "example.com",
              "\(PanelTitles.title(signInPage, model: model)) for \(signInPage?.url ?? "-"), then \(PanelTitles.title(pageAgain, model: model))")

        // 10. Today by keys (docs/dev/today.md; James, 5179 [5994]): ⌃⌘N goes to Today and types a todo, ⇧⌘Y opens the
        // todos' history and Esc closes it
        let today = SmokeToday()
        model.todayStore.core = { _ in today }
        window.makeFirstResponder(nil)
        await press("ctrl+cmd+n", window: window)
        await settle(1.0)
        let addTyping = textView(window) != nil
        check("⌃⌘N goes to Today and puts the typing in Add a todo", nav.sidebar == .today && addTyping,
              "sidebar \(String(describing: nav.sidebar)), first responder \(window.firstResponder.map { "\(type(of: $0))" } ?? "nil")")
        await press("m", "i", "l", "k", "enter", window: window)
        await settle(0.6)
        check("typed and Return: the todo goes to core", today.inputs == [.object(["kind": .string("add"), "text": .string("milk")])],
              "\(today.inputs)")
        window.makeFirstResponder(nil)
        await press("shift+cmd+y", window: window)
        await settle(0.8)
        let history = window.attachedSheet != nil
        await press("escape", window: window)
        await settle(0.8)
        check("⇧⌘Y opens the todos' history, Esc closes it", history && window.attachedSheet == nil,
              "open \(history), after Esc \(window.attachedSheet != nil)")

        // 11. the View menu as a browser's (James, thread 649 [8140]): its items in order, each with its key, and the keys
        // that made room for them
        let items = BoardCommands.viewMenu.flatMap { $0 }
        check("the View menu: Reload, Force Reload | Full Screen | Actual Size, Zoom In, Zoom Out | the terminal's, the sidebar",
              BoardCommands.viewMenu == [["view.refresh", "view.force_reload"], ["view.full_screen"],
                                         ["view.actual_size", "view.zoom_in", "view.zoom_out"],
                                         ["view.terminal", "terminal.let_agent", "terminal.take_back", "screen.control", "view.sidebar"]],
              "\(BoardCommands.viewMenu)")
        let titles = items.prefix(6).map { BoardCommands.title($0, model) }
        check("its titles", titles == ["Reload", "Force Reload", "Toggle Full Screen", "Actual Size", "Zoom In", "Zoom Out"], "\(titles)")
        let menuKeys = items.prefix(6).map { $0 == "view.zoom_in" ? "⌘+" : Keys.shared.menuKey($0)?.symbol ?? "none" }
        check("its keys: ⌘R ⇧⌘R ⌃⌘F ⌘0 ⌘+ ⌘-", menuKeys == ["⌘R", "⇧⌘R", "⌃⌘F", "⌘0", "⌘+", "⌘-"]
              && BoardCommands.zoomInShortcut == KeyboardShortcut("+", modifiers: .command), "\(menuKeys)")
        @MainActor func does(_ key: String) -> String {
            guard let t = KeyTrigger(key), case .act(let id) = Keys.shared.feed(t.steps[0], scope: "window") else { return "nothing" }
            return id
        }
        let moved = ["shift+cmd+r", "ctrl+cmd+f", "cmd+=", "shift+cmd+=", "cmd+-", "cmd+0", "opt+cmd+r", "shift+cmd+i"].map(does)
        check("⇧⌘R force reloads, ⌥⌘R replies, ⇧⌘I is the inbox (⌘0 is Actual Size)",
              moved == ["view.force_reload", "view.full_screen", "view.zoom_in", "view.zoom_in", "view.zoom_out", "view.actual_size",
                        "thread.reply", "go.inbox"], "\(moved)")

        // the whole app zooms by its steps, and its content with it (AppZoom); the menu's ⇧⌘= is ⌘+
        @MainActor func zoomBox(_ view: NSView) -> ZoomBox? { (view as? ZoomBox) ?? view.subviews.lazy.compactMap(zoomBox).first }
        UserDefaults.standard.removeObject(forKey: AppZoom.key)
        window.makeFirstResponder(nil)
        await settle(0.3)
        var zooms: [Double] = []
        for key in ["cmd+=", "shift+cmd+=", "cmd+-", "cmd+-", "cmd+0"] {
            await press(key, window: window)
            await settle(0.3)
            zooms.append(AppZoom.current)
        }
        check("⌘= ⇧⌘= ⌘- ⌘- ⌘0: 112.5% 125% 112.5% 100% 100%", zooms == [1.125, 1.25, 1.125, 1, 1], "\(zooms)")
        UserDefaults.standard.set(1.5, forKey: AppZoom.key)
        await settle(0.5)
        let zoomed = zoomBox(window.contentView!)
        check("at 150% the content is laid out at its width over 1.5 and drawn 1.5 times bigger",
              zoomed.map { abs($0.bounds.width * 1.5 - $0.frame.width) < 0.5 } == true,
              "frame \(zoomed?.frame.width ?? -1), bounds \(zoomed?.bounds.width ?? -1)")
        // SwiftUI's text drawn at the screen's pixels, not stretched (ZoomScale): every one of its layers at the zoom's scale
        var scales: [CGFloat: Int] = [:]
        @MainActor func drawn(_ layer: CALayer) {
            if "\(type(of: layer))".contains("CGDrawingLayer") { scales[layer.contentsScale, default: 0] += 1 }
            layer.sublayers?.forEach(drawn)
        }
        if let layer = zoomed?.layer { drawn(layer) }
        let sharp = window.backingScaleFactor * 1.5
        check("at 150% SwiftUI draws its text at the screen's scale times 1.5", scales.count == 1 && scales[sharp] ?? 0 > 0,
              "\(scales.sorted { $0.key < $1.key }.map { "\($0.key)x: \($0.value)" }), caller \(ZoomScale.callerDepth) frames up")
        for _ in 0..<4 { await press("cmd+=", window: window) }
        await settle(0.3)
        check("200% at the most", AppZoom.current == 2, "\(AppZoom.current)")
        await press("cmd+0", window: window)
        await settle(0.3)

        // with a terminal focused, its own font: a point a press, back with ⌘0, and the app's zoom as it was
        let shell = TerminalSession(.shell(on: "mac-m4", in: nil))
        let own = MacTerminalViewCache.view(for: shell)
        own.frame = NSRect(x: 0, y: 0, width: 300, height: 120)
        zoomed?.addSubview(own, positioned: .below, relativeTo: nil)
        window.makeFirstResponder(own)
        await settle(0.3)
        await press("cmd+=", window: window)
        await press("cmd+=", window: window)
        await settle(0.3)
        let bigger = TerminalFonts.shared.size(shell.id)
        await press("cmd+0", window: window)
        await settle(0.3)
        check("⌘= ⌘= in a terminal: its font 2 points bigger, the app still 100%; ⌘0 its own again",
              bigger == CGFloat(TerminalEngine.fontSize) + 2 && AppZoom.current == 1 && TerminalFonts.shared.size(shell.id) == nil,
              "font \(bigger.map { "\($0)" } ?? "its own"), app \(AppZoom.current)")
        window.makeFirstResponder(nil)
        own.removeFromSuperview()
        MacTerminalViewCache.forget(shell.id)

        // zoomed, the window still resizes (James, thread 649 [8228]): dragging its right edge makes it wider and its
        // content is laid out wider, and so does a smaller window, at 150% and at 75%
        @MainActor func drag(by dx: CGFloat) async {
            func mouse(_ type: NSEvent.EventType, _ x: CGFloat) {
                let at = NSPoint(x: x, y: window.frame.height / 2)
                if let e = NSEvent.mouseEvent(with: type, location: at, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                              windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
                                              pressure: type == .leftMouseUp ? 0 : 1) { NSApp.postEvent(e, atStart: false) }
            }
            let edge = window.frame.width + 2                                    // just outside the right edge, where it resizes
            mouse(.leftMouseDown, edge)
            for step in 1...10 { mouse(.leftMouseDragged, edge + dx * CGFloat(step) / 10) }
            mouse(.leftMouseUp, edge + dx)
            await settle(0.8)
        }
        @MainActor func splitWidth() -> CGFloat {
            guard let zoomed = zoomBox(window.contentView!) else { return -1 }
            return splitItems(zoomed).first.map { $0.frame.width } ?? -1
        }
        for zoom in [1.5, 0.75] {
            UserDefaults.standard.set(zoom, forKey: AppZoom.key)
            window.setContentSize(size)
            await settle(0.8)
            let start = window.frame.width, wide = splitWidth()
            await drag(by: 120)
            let dragged = window.frame.width, wider = splitWidth()
            window.setContentSize(NSSize(width: size.width - 200, height: size.height - 100))
            await settle(0.8)
            let smaller = window.frame.size, narrower = splitWidth()
            let box = zoomBox(window.contentView!)
            check("at \(Int(zoom * 100))%: dragging the edge 120 wider and setting it smaller resize the window, and the content follows",
                  dragged == start + 120 && abs(wider - (wide + 120 / zoom)) < 2 && smaller == NSSize(width: size.width - 200, height: size.height - 100 + window.frame.height - window.contentRect(forFrameRect: window.frame).height)
                  && abs(narrower - (size.width - 200) / zoom) < 2 && box.map { abs($0.bounds.width * zoom - $0.frame.width) < 0.5 } == true,
                  "window \(Int(start)) → \(Int(dragged)) → \(Int(smaller.width))×\(Int(smaller.height)), content \(Int(wide)) → \(Int(wider)) → \(Int(narrower))")
        }
        UserDefaults.standard.removeObject(forKey: AppZoom.key)
        window.setContentSize(size)
        await settle(0.8)

        // SwiftUI never measures the zoomed content through Auto Layout (thread 1018: the Mac hung there on 12 Oct 07:34 UTC,
        // and spent half its CPU there for hours): resized, zoomed and typed in, the zoom box's host isn't asked its fitting size
        if let zoomHost = zoomBox(window.contentView!)?.superview { countMeasures(of: zoomHost) }
        zoomMeasures = 0
        for zoom in [1.5, 1] {
            UserDefaults.standard.set(zoom, forKey: AppZoom.key)
            for grow in [CGFloat(80), 0] {
                window.setContentSize(NSSize(width: size.width - 200 + grow, height: size.height - 100 + grow))
                await settle(0.3)
            }
        }
        nav.replyFocus = true
        await settle(0.4)
        await press("a", "b", "c", window: window)
        await settle(0.4)
        check("resized, zoomed and typed in, the zoomed content isn't measured by Auto Layout", zoomMeasures == 0,
              "the zoom box's host asked its fitting size \(zoomMeasures) times")
        textView(window)?.string = ""
        window.makeFirstResponder(nil)
        UserDefaults.standard.removeObject(forKey: AppZoom.key)
        window.setContentSize(size)
        await settle(0.8)

        // ⌥⌘R to the reply box (a thread's panel focused: the link above left a page's), ⇧⌘I to the inbox
        if let thread = nav.panels.tree.leaves.first(where: { $0.content?.kind == .thread }) { nav.panels.focus(thread.id) }
        await settle(0.3)
        nav.listFocus = true
        await settle(0.5)
        let askedBefore = nav.replyFocus
        await press("opt+cmd+r", window: window)
        await settle(0.5)
        check("⌥⌘R puts the cursor in the reply box", textView(window) != nil,
              "first responder \(String(describing: window.firstResponder.map { type(of: $0) })), panels \(nav.panels.tree.shape), the focused \(nav.panels.focusedPanel?.content?.kind.rawValue ?? "-") at \(PanelKeys.frames[nav.panels.focused].map { "\(Int($0.width))×\(Int($0.height))" } ?? "-"), reply asked \(askedBefore) → \(nav.replyFocus), window \(Int(window.frame.width))×\(Int(window.frame.height)), zoom \(UserDefaults.standard.object(forKey: AppZoom.key) ?? "none")")
        window.makeFirstResponder(nil)
        await settle(0.2)
        let inboxSidebar = nav.sidebar, inboxPanels = nav.panels.count
        await press("shift+cmd+i", window: window)
        await settle(0.6)
        let inboxPanel = nav.panels.focusedPanel
        check("⇧⌘I opens the inbox in a panel, the middle column as it was", inboxPanel?.content?.shownList == .inbox
              && nav.sidebar == inboxSidebar && nav.panels.count == inboxPanels + 1,
              "focused \(inboxPanel?.content.map { $0.label } ?? "-"), sidebar \(String(describing: nav.sidebar)), panels \(inboxPanels) → \(nav.panels.count)")
        if let inboxPanel, inboxPanel.content?.shownList == .inbox { nav.panels.close(inboxPanel.id) }
        await settle(0.4)
        UserDefaults.standard.removeObject(forKey: AppZoom.key)

        // a link to a post ("[8894]") opens the thread it's in, at it; one core can't find opens nothing, never a
        // thread by the post's number (thread 1018 [8900]: the Mac had no lookup and opened "thread 8885")
        let lookup = nav.placeOf
        nav.placeOf = { post, _ in post == 8894 ? PostJump(thread: 7991, post: post) : nil }
        _ = nav.handle(URL(string: "messageboard://message/8894")!)
        await settle(0.3)
        check("a link to a post opens its thread at it", nav.thread == 7991 && nav.focus == 8894,
              "thread \(String(describing: nav.thread)), focus \(String(describing: nav.focus))")
        _ = nav.handle(URL(string: "messageboard://message/8885")!)
        await settle(0.3)
        check("a link to a post core can't find opens nothing", nav.thread == 7991 && nav.focus == 8894,
              "thread \(String(describing: nav.thread)), focus \(String(describing: nav.focus))")
        nav.placeOf = lookup

        // zoomed in, a window narrower than its content needs grows to it and keeps it as its least, so nothing is cut
        // off and resizing moves the content (thread 649 [8228]: it held the content at its least, still and cut off).
        // A window of its own, its content the window's as in the app: the list and the thread, whose least at 150% (~990)
        // is wider than the window (it was 1200 with the Roadmap's card open in an inspector, until the Roadmap became a
        // panel: 2141 [16126]).
        let roomy = SmokeWindow(contentRect: NSRect(x: -9000, y: 200, width: 900, height: 800),
                                styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
        roomy.identifier = NSUserInterfaceItemIdentifier("resize-smoke")       // not "main": PanelKeys leaves it alone
        roomy.isReleasedWhenClosed = false
        roomy.contentView = NSHostingView(rootView: Zoomed(minSize: CGSize(width: 900, height: 560)) {
            MainWindow().environment(model).environment(nav).lookScheme()
        })
        roomy.orderFrontRegardless()
        UserDefaults.standard.set(1.5, forKey: AppZoom.key)
        // the content's least size comes a layout later (ZoomLeast), and the window grows after it: under load that took
        // more than the 2 s this waited, and the check failed on a window that hadn't grown yet (1018 [10943])
        let growing = Date()
        await settle(2)
        while Date().timeIntervalSince(growing) < 12, roomy.contentMinSize.width <= 900
                || roomy.contentRect(forFrameRect: roomy.frame).width < roomy.contentMinSize.width - 1 {
            await settle(0.2)
        }
        let roomyBox = zoomBox(roomy.contentView!), held = roomy.contentMinSize.width
        let content = roomyBox.flatMap { splitItems($0).first }?.frame.width ?? .infinity
        check("at 150%, the window grows to its content's least size and holds it there, nothing cut off",
              held > 900 && roomy.contentRect(forFrameRect: roomy.frame).width >= held - 1 && content <= (roomyBox?.bounds.width ?? 0) + 1,
              "least \(Int(held)), window \(Int(roomy.frame.width)), content \(Int(content)) in \(Int(roomyBox?.bounds.width ?? -1))")
        roomy.orderOut(nil)
        roomy.contentView = nil        // gone, not just hidden: its MainWindow drew the same panels, and a page's view went to it
        UserDefaults.standard.removeObject(forKey: AppZoom.key)
        await settle(0.8)
    }
    await zoomChecks()

    /// Settings and its MCP servers by keys (12, 12b)
    @MainActor func settingsChecks() async {
        // 12. Settings by keys (thread 649 [9176]): ↓ j k ↑ through the sidebar's pages, ⌃Tab to the next, → into a page and
        // ↓ through its rows, → changing one and Space flipping another, Esc back to the sidebar; / searches every setting
        // and Return lands on the page of the one found; Esc then closes the window
        UserDefaults.standard.removeObject(forKey: AppZoom.key)
        let notify = Notifier.enabled
        let settingsNav = SettingsNav.shared
        settingsNav.page = .general
        let settingsWindow = SmokeWindow(contentRect: NSRect(x: -9000, y: 100, width: 880, height: 720),
                                         styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
        settingsWindow.identifier = NSUserInterfaceItemIdentifier("settings-smoke")   // not "main": PanelKeys leaves it alone
        settingsWindow.isReleasedWhenClosed = false
        settingsWindow.contentView = NSHostingView(rootView: SettingsView().environment(model).lookScheme())
        settingsWindow.orderFrontRegardless()
        settingsWindow.makeKey()
        await settle(1.5)
        var visited: [SettingsPage] = []
        for key in ["down", "j", "k", "up", "up"] {
            await press(key, window: settingsWindow)
            await settle(0.2)
            visited.append(settingsNav.page)
        }
        check("Settings: ↓ j k ↑ ↑ go Appearance, Keys, Appearance, General, Account & devices, showing each",
              visited == [.appearance, .keys, .appearance, .general, .account],
              "\(visited.map(\.rawValue)), first responder \(String(describing: settingsWindow.firstResponder.map { type(of: $0) }))")
        await press("ctrl+tab", window: settingsWindow)
        await settle(0.2)
        let afterTab = settingsNav.page
        await press("ctrl+shift+tab", window: settingsWindow)
        await settle(0.2)
        check("⌃Tab is the next page and ⌃⇧Tab the one before", afterTab == .general && settingsNav.page == .account,
              "\(afterTab.rawValue), then \(settingsNav.page.rawValue)")
        settingsNav.page = .general
        await settle(0.8)
        // General's rows: Open web links in, Today's sections, Zoom; then Notifications. One key at a time, each let land.
        var at: [String] = []
        for key in ["right", "down", "down"] {
            await press(key, window: settingsWindow, gap: 0.6)
            at.append(settingsNav.keysAt ?? "nowhere")
        }
        let zoomedFrom = AppZoom.current                                 // what the checks before left it at
        await press("right", window: settingsWindow, gap: 0.6)
        let zoomedTo = AppZoom.current
        await press("left", window: settingsWindow, gap: 0.6)
        let zoomedBack = AppZoom.current
        await press("down", window: settingsWindow, gap: 0.6)
        at.append(settingsNav.keysAt ?? "nowhere")
        await press("space", window: settingsWindow, gap: 0.6)
        check("→ into General, ↓ ↓ to Zoom, → a step up and ← back, ↓ to Notifications and Space turns the banners off",
              zoomedTo == AppZoom.step(1, from: zoomedFrom) && zoomedBack == zoomedFrom && Notifier.enabled == !notify
              && at == [SettingsItem.links.id, SettingsItem.today.id, SettingsItem.zoom.id, SettingsItem.notifications.id],
              "keys at \(at), zoom \(zoomedFrom) → \(zoomedTo) → \(zoomedBack), banners \(notify) → \(Notifier.enabled)")
        Notifier.enabled = notify
        await press("escape", window: settingsWindow, gap: 0.6)
        let escapedTo = settingsNav.keysAt ?? "nowhere"
        await press("down", window: settingsWindow, gap: 0.6)
        check("Esc goes back to the sidebar: ↓ is the next page again", settingsNav.page == .appearance,
              "\(settingsNav.page.rawValue), keys at \(escapedTo)")
        await press("/", window: settingsWindow, gap: 0.6)
        await press("v", "i", "g", window: settingsWindow, gap: 0.3)
        await settle(0.5)
        let typedIn = textView(settingsWindow)?.string ?? "nothing"
        settingsNav.page = .advanced
        await settle(0.3)
        await press("enter", window: settingsWindow)
        await settle(1)
        check("/ searches: \"vig\" and Return land on Appearance, where Vignette is", typedIn == "vig" && settingsNav.page == .appearance,
              "typed \(typedIn.debugDescription), page \(settingsNav.page.rawValue)")
        await press("escape", window: settingsWindow, gap: 0.6)
        await press("escape", window: settingsWindow, gap: 0.6)
        check("Esc from the row found, then Esc again, closes Settings", !settingsWindow.isVisible, "visible \(settingsWindow.isVisible)")
        // 12b. MCP servers among Settings › Extensions by keys (thread 10562 [10787]): the list loads once (a Section's
        // modifier ran once per row on the Mac), → into Agents & Extensions is GitHub, whose Return opens its sheet and
        // the sheet's Return closes it; ↓ ↓ through the servers and to Add MCP Server…, Return opens the form on its Name,
        // Return types in it and Return again goes on to Connects by, → makes it a command, ↓ is then the Command; Esc
        // cancels back to Add, and Return on a server opens its form, Esc back to it. An owner's own model, its core a
        // stub: GitHub and two servers.
        let mcpAPI = API(baseURL: URL(string: "http://127.0.0.1:9")!, token: "keys-smoke-mcp")
        let mcpLoaded = Locked(0)
        let mcpList = Data("""
            {"extensions": [
              {"id": "github", "name": "GitHub", "version": "1", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_CORE", "state": "STATE_AVAILABLE"},
              {"id": "linear", "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}},
              {"id": "notion", "name": "notion", "version": "1", "kind": "KIND_MCP", "scope": {"machines": [{"name": "mac-m4"}]}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "mcpServer": {"name": {"id": "notion"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.notion.com/mcp", "oauth": true, "scope": {"machines": [{"name": "mac-m4"}]}, "signedIn": [{"name": "mac-m4"}]}}]}
            """.utf8)                                                    // as ListExtensions answers it
        BoardV1.answer(mcpAPI, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.components(separatedBy: "?")[0].hasSuffix("/workspaces/ws_1/extensions") {
                mcpLoaded.withLock { $0 += 1 }
                return (200, mcpList)
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let mcpModel = AppModel(api: mcpAPI)
        mcpModel.me = model.me
        mcpModel.members = model.members
        settingsWindow.contentView = NSHostingView(rootView: SettingsView().environment(mcpModel).lookScheme())
        settingsNav.page = .agents
        settingsWindow.orderFrontRegardless()
        settingsWindow.makeKey()
        await settle(1.5)
        let mcpLoads = mcpModel.mcpServers.map(\.name)
        let loadedOnce = mcpLoaded.withLock { $0 }
        await press("right", window: settingsWindow, gap: 0.6)
        let gitHubAt = settingsNav.keysAt ?? "nowhere"
        await press("enter", window: settingsWindow, gap: 1.0)
        let gitHubSheet = settingsWindow.attachedSheet
        if let gitHubSheet { await press("enter", window: gitHubSheet, gap: 1.0) }
        let gitHubClosed = settingsWindow.attachedSheet == nil
        if let left = settingsWindow.attachedSheet { settingsWindow.endSheet(left) }
        check("Extensions on the Mac: the list loads once, → is GitHub, Return opens its sheet and the sheet's Return closes it",
              loadedOnce == 1 && gitHubAt == SettingsItem.extensions.id && gitHubSheet != nil && gitHubClosed,
              "loaded \(loadedOnce) times, keys at \(gitHubAt), sheet \(gitHubSheet != nil), closed \(gitHubClosed)")
        settingsWindow.makeKey()
        await settle(0.4)
        // the GitHub row's own link is a stop after it (MB-660 D: a Settings page's named things are ↓ stops, SettingStop.swift),
        // so ↓ goes past it first; the servers follow
        await press("down", window: settingsWindow, gap: 0.6)
        let refAt = settingsNav.keysAt ?? "nowhere"
        /// one step in a direction, past any link stops (a row's machine, who and auth links come after it)
        @MainActor func step(_ key: String) async {
            await press(key, window: settingsWindow, gap: 0.6)
            for _ in 0..<4 where settingsNav.keysAt?.contains(".ref.") == true { await press(key, window: settingsWindow, gap: 0.6) }
        }
        var mcpAt: [String] = []
        for _ in 0..<3 {
            await step("down")
            mcpAt.append(settingsNav.keysAt ?? "nowhere")
        }
        await press("enter", window: settingsWindow, gap: 0.8)
        let formAt = settingsNav.keysAt ?? "nowhere"
        await press("enter", window: settingsWindow, gap: 0.6)
        let mcpTyping = settingsNav.typing
        await press("g", "i", "t", window: settingsWindow, gap: 0.3)
        let typedName = textView(settingsWindow)?.string ?? "nothing"
        await press("enter", window: settingsWindow, gap: 0.6)
        let afterName = settingsNav.keysAt ?? "nowhere"
        let afterNameAt = settingsWindow.firstResponder.map { String(describing: type(of: $0)) } ?? "none"
        await press("right", window: settingsWindow, gap: 0.6)
        await press("down", window: settingsWindow, gap: 0.6)
        let afterCommand = settingsNav.keysAt ?? "nowhere"
        check("MCP servers among Extensions: ↓ ↓ ↓ through the servers to Add MCP Server…, Return opens the form on Name, Return types \"git\" there, Return goes on, → ↓ is Command",
              mcpLoads == ["linear", "notion"] && refAt.contains(".ref.")
              && mcpAt == ["agents.extension.linear", "agents.extension.notion", SettingsItem.addMcpServer.id] && formAt == "mcp.edit.name" && mcpTyping
              && typedName == "git" && afterName == "mcp.edit.transport" && afterCommand == "mcp.edit.command",
              "servers \(mcpLoads), GitHub's link at \(refAt), keys at \(mcpAt), form at \(formAt), typing \(mcpTyping), typed \(typedName.debugDescription), then \(afterName) (\(afterNameAt)), \(afterCommand)")
        let beforeEscAt = settingsWindow.firstResponder.map { String(describing: type(of: $0)) } ?? "none"
        await press("escape", window: settingsWindow, gap: 0.8)
        let cancelledTo = settingsNav.keysAt ?? "nowhere"
        await step("up")
        await press("enter", window: settingsWindow, gap: 0.8)
        let editAt = settingsNav.keysAt ?? "nowhere"
        await press("escape", window: settingsWindow, gap: 0.8)
        let backTo = settingsNav.keysAt ?? "nowhere"
        check("MCP servers among Extensions: Esc cancels the form back to Add MCP Server…; Return on a server opens its form, Esc back to the server",
              cancelledTo == SettingsItem.addMcpServer.id && editAt == "mcp.edit.transport" && backTo == "agents.extension.notion",
              "cancelled to \(cancelledTo) (from \(beforeEscAt)), edit at \(editAt), back to \(backTo)")
        settingsWindow.contentView = NSHostingView(rootView: SettingsView().environment(model).lookScheme())
        settingsWindow.orderOut(nil)
        UserDefaults.standard.removeObject(forKey: AppZoom.key)
        UserDefaults.standard.removeObject(forKey: SettingsNav.pageKey)
        await newestChecks(model: model, nav: nav, window: window, size: size)
    }
    await settingsChecks()
    await traceKeepChecks(model: model)                          // Traces kept for, an owner's and a member's (MB-680)

    /// selecting a post's text, Needs you by keys (12, 13)
    @MainActor func selectionChecks() async {
        // 12. any text you can see in a post selects with the mouse and copies (James, thread 1018 [9167]: "I can't copy and
        // paste text sometimes in the threads, for example if there is text in a table"): a table's cell, a code block, and a
        // post with a GitHub link drawn as a pill, which copies as it reads. The mouse goes to the text's own field (this
        // window can't be key: the smoke is never activated, and SwiftUI hands a click in an inactive window to no text),
        // and Copy goes to what's selected as the Edit menu's ⌘C sends it.
        copyToOwnPasteboard()
        let rich = decode(ForumThread.self, ["id": 106, "channel_id": 3, "title": "Tables and code", "author": james,
                                             "created_at": now - 86_400, "kind": "thread", "last_post_at": now, "reply_count": 2,
                                             "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
        let richBodies = ["Colours\n\n| Name | Colour |\n|---|---|\n| Cobalt | Blue |\n| Ochre | Yellow |\n\nCode next\n\n```swift\nlet answer = 42\n```\n",
                          "See https://github.com/pointman-ai/message-board/pull/42, merged today"]
        model.threadCache[106] = ThreadDetail(thread: rich, posts: richBodies.enumerated().map { i, body in
            decode(Message.self, ["id": 1060 + i, "channel_id": 3, "thread_id": 106, "author": james, "body": body, "kind": "message",
                                  "meta": [:], "created_at": now - 300 + Double(i), "deleted": false, "reply_count": 0,
                                  "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []])
        })
        if let thread = nav.panels.tree.leaves.first(where: { $0.content?.kind == .thread }) { nav.panels.focus(thread.id) }
        nav.panels.show(thread: 106)
        nav.show(thread: 106)
        if nav.panels.zoomed == nil { nav.panels.toggleZoom() }             // the thread as wide as the window: the table fits
        window.makeFirstResponder(nil)
        await settle(1.5)
        @MainActor func text(_ written: String) -> NSTextField? {
            selectableTexts(window.contentView!).first { $0.stringValue == written || $0.stringValue.hasPrefix(written) }
        }
        @MainActor func mouse(_ type: NSEvent.EventType, _ at: NSPoint, _ clicks: Int) -> NSEvent {
            guard let e = NSEvent.mouseEvent(with: type, location: at, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                             windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: clicks,
                                             pressure: type == .leftMouseUp ? 0 : 1) else { stop("no mouse event") }
            return e
        }
        /// A press on the field and a drag to `to` (or a double-click, with none), as AppKit gives them: its mouseDown,
        /// whose tracking loop takes the drags and the mouseUp from the queue. What's selected then.
        @MainActor func select(_ field: NSTextField, to: NSPoint? = nil) async -> String {
            let r = field.convert(field.bounds, to: nil)
            let at = NSPoint(x: r.minX + 4, y: r.midY)
            for clicks in to == nil ? [1, 2] : [1] {
                let target = clicks == 2 ? (window.firstResponder as? NSTextView) ?? field : field
                if let to {
                    for i in 1...8 {
                        let p = NSPoint(x: at.x + (to.x - at.x) * CGFloat(i) / 8, y: at.y + (to.y - at.y) * CGFloat(i) / 8)
                        NSApp.postEvent(mouse(.leftMouseDragged, p, 1), atStart: false)
                    }
                }
                NSApp.postEvent(mouse(.leftMouseUp, to ?? at, clicks), atStart: false)
                target.mouseDown(with: mouse(.leftMouseDown, at, clicks))
            }
            await settle(0.2)
            guard let editor = window.firstResponder as? NSTextView, editor.isFieldEditor else { return "nothing (no text editor)" }
            return (editor.string as NSString).substring(with: editor.selectedRange())
        }
        @MainActor func copySelection() async -> String? {
            copied.clearContents()
            _ = window.firstResponder?.tryToPerform(#selector(NSText.copy(_:)), with: nil)   // sent to one that can't, it'd throw
            await settle(0.2)
            return copied.string(forType: .string)
        }
        let cell = text("Cobalt")
        let cellPicked = cell != nil ? await select(cell!) : "no selectable text"
        let cellCopied = await copySelection()
        check("a table cell: a double-click selects its text and ⌘C copies it", cellPicked == "Cobalt" && cellCopied == "Cobalt",
              "selected \(cellPicked.debugDescription), copied \(String(describing: cellCopied))")
        window.makeFirstResponder(nil)
        let code = text("let answer = 42")
        let codeEnd = code.map { let r = $0.convert($0.bounds, to: nil); return NSPoint(x: r.maxX + 20, y: r.midY) }
        let codePicked = code != nil ? await select(code!, to: codeEnd) : "no selectable text"
        let codeCopied = await copySelection()
        check("a code block: dragged across, its line selects and ⌘C copies it", codePicked == "let answer = 42" && codeCopied == "let answer = 42",
              "selected \(codePicked.debugDescription), copied \(String(describing: codeCopied))")
        window.makeFirstResponder(nil)
        let pill = text("See")
        let pillEnd = pill.map { let r = $0.convert($0.bounds, to: nil); return NSPoint(x: r.maxX + 20, y: r.midY) }
        let pillPicked = pill != nil ? await select(pill!, to: pillEnd) : "no selectable text"
        let pillCopied = await copySelection()
        check("a post with a GitHub pill: it selects, and copies as it reads (no icon, plain spaces and hyphens, no space before the comma)",
              pillPicked.hasPrefix("See") && pillCopied == "See PR #42 · message-board, merged today",
              "selected \(pillPicked.debugDescription), copied \(String(describing: pillCopied))")
        // its words are still the link, in the text that selects: a click on them opens it, as on any post's link
        let pillText = pill?.attributedStringValue ?? NSAttributedString()
        let pillWords = (pillText.string as NSString).range(of: "PR")
        let pillLink = pillWords.location == NSNotFound ? nil : pillText.attribute(.link, at: pillWords.location, effectiveRange: nil)
        check("the pill's words are still its link",
              ((pillLink as? URL)?.absoluteString ?? pillLink as? String) == "https://github.com/pointman-ai/message-board/pull/42",
              "link \(String(describing: pillLink))")
        window.makeFirstResponder(nil)
        nav.postsFocus = true                                               // the posts' keys: y copies the selected one whole
        await settle(0.5)
        copied.clearContents()
        await press("y", window: window)
        await settle(0.3)
        check("y on the selected post still copies all of it, as written", copied.string(forType: .string) == richBodies[1],
              "copied \(String(describing: copied.string(forType: .string))), first responder \(window.firstResponder.map { "\(type(of: $0))" } ?? "nil")")
        // a drag across a table picks its cells and rows, ⌘C copies them as rows of tab-separated cells, ⌘A picks the whole
        // table and a click anywhere else lets go (James, thread 649 [10049]: "I can't highlight multiple cells and rows in
        // tables"). The drag's events go through the queue as the mouse makes them (TablePicks watches them there).
        @MainActor func cellText(_ written: String) -> NSTextField? { selectableTexts(window.contentView!).first { $0.stringValue == written } }
        @MainActor func dragAcross(_ a: String, _ b: String) async -> String? {
            guard let fa = cellText(a), let fb = cellText(b) else { return "no cells \(a), \(b)" }
            let ra = fa.convert(fa.bounds, to: nil), rb = fb.convert(fb.bounds, to: nil)
            let from = NSPoint(x: ra.minX + 4, y: ra.midY), to = NSPoint(x: rb.maxX - 2, y: rb.midY)
            NSApp.postEvent(mouse(.leftMouseDown, from, 1), atStart: false)
            for i in 1...8 {
                let t = CGFloat(i) / 8
                NSApp.postEvent(mouse(.leftMouseDragged, NSPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t), 1), atStart: false)
            }
            NSApp.postEvent(mouse(.leftMouseUp, to, 1), atStart: false)
            await settle(0.5)
            return await copySelection()
        }
        window.makeFirstResponder(nil)
        let block = await dragAcross("Cobalt", "Yellow")
        let column = await dragAcross("Colour", "Blue")
        let pickedBy = window.firstResponder.map { "\(type(of: $0))" } ?? "nil"
        check("a drag across a table's cells picks them, and ⌘C copies rows of tab-separated cells",
              block == "Cobalt\tBlue\nOchre\tYellow" && column == "Colour\nBlue",
              "Cobalt→Yellow \(String(describing: block)), Colour→Blue \(String(describing: column)), first responder \(pickedBy)")
        _ = window.firstResponder?.tryToPerform(#selector(NSText.selectAll(_:)), with: nil)
        let whole = await copySelection()
        check("⌘A then picks the whole table", whole == "Name\tColour\nCobalt\tBlue\nOchre\tYellow", "copied \(String(describing: whole))")
        let away = (cellText("Yellow")?.convert(cellText("Yellow")!.bounds, to: nil)).map { NSPoint(x: $0.maxX + 300, y: $0.midY) } ?? .zero
        NSApp.postEvent(mouse(.leftMouseDown, away, 1), atStart: false)
        NSApp.postEvent(mouse(.leftMouseUp, away, 1), atStart: false)
        await settle(0.4)
        let afterClick = await copySelection()
        let within = await dragAcross("Cobalt", "Cobalt")
        check("a click beside the table lets go of its cells, and a drag within one cell picks none (its text selects, as before)",
              afterClick == nil && within == nil, "after the click \(String(describing: afterClick)), within a cell \(String(describing: within))")
        window.makeFirstResponder(nil)
        nav.listFocus = true
        if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
        await settle(0.3)

        // 13. Needs you's records by keys (MB-417; James, 5179 [5994]: nothing needs the mouse): j moves through posts
        // and records alike (a post opens its thread, a record leaves it), ↩ on a record presses its button (a terminal
        // this app didn't open says why it can't show it), and e dismisses a done record only, its seen going to core
        // (unreachable here, so it comes back and says so)
        // core answers ListCalls here, with none (opening thread 101 asks for its call, and an unreachable core's no would be
        // the first notice, ahead of the one this section waits for)
        let keptCallsAPI = model.calls.api
        model.calls.api = CallStartCore()
        defer { model.calls.api = keptCallsAPI }
        let asked = decode(Message.self, ["id": 9001, "channel_id": 3, "thread_id": 101, "author": member(5, "configurate", "Configurate"),
                                          "body": "@james which one?", "kind": "message", "meta": [:], "created_at": now - 60,
                                          "deleted": false, "reply_count": 0, "attachments": [], "attachment_count": 0, "reactions": [],
                                          "mentions": ["james"]])
        model.keepNeedsYou([NeedsYouItem(kind: "question", message: asked, thread: ThreadRef(id: 101, title: "Thread 1"),
                                         channel: ChannelBrief(id: 3, name: "c3", kind: "channel"))])
        model.keepNeedsRecords([
            NeedRecord(id: "mac-m4/terminals/term_42/id/apply", state: "blocked", kind: "permission", app: "terraform",
                       title: "terraform apply", msg: "Apply 3 to add?", progress: 60,
                       action: NeedAction(label: "Open the terminal", open: "pointman://terminal/term_42"), version: 7, updatedAt: now - 30),
            NeedRecord(id: "mac-m4/health/build", state: "done", app: "cargo", title: "cargo build --release",
                       msg: "built in 3 min", version: 4, updatedAt: now - 120)])
        nav.show(thread: 100)
        nav.openList(.needsYou)                                             // its panel, its list with the keys (5179 [12954])
        await settle(1.4)
        model.notice = nil
        await press("j", window: window)                                    // the terminal's record, newest
        await settle(0.3)
        let onRecord = nav.thread
        await press("e", window: window)                                    // blocked: no Dismiss
        await settle(0.5)
        let blockedKept = model.needsRecords.count == 2 && model.notice == nil
        await press("enter", window: window)
        await settle(0.4)
        let terminalSaid = model.notice ?? "-"
        check("↩ on a record presses its button: a terminal this app didn't open says so; e leaves a blocked one",
              onRecord == 100 && blockedKept && terminalSaid.contains("only the app that opened it"),
              "thread \(onRecord ?? -1), blocked kept \(blockedKept), notice \(terminalSaid)")
        model.notice = nil
        await press("j", window: window)                                    // the post
        await settle(0.5)
        let onPost = nav.thread
        await press("j", window: window)                                    // the done record
        await settle(0.4)
        let pastPost = nav.thread
        check("j through posts and records: a post opens its thread, a record leaves it", onPost == 101 && pastPost == 101,
              "post → \(onPost ?? -1), record → \(pastPost ?? -1), keys in \(String(describing: nav.keysIn))")
        model.needsUndoFor = .milliseconds(300)                              // its Undo (MB-616), short here
        await press("e", window: window)
        for _ in 0..<40 where model.notice == nil { await settle(0.25) }
        check("e on a done record marks it complete, and a seen core didn't take puts it back",
              model.notice?.hasPrefix("Couldn't mark it complete") == true && model.needsRecords.map(\.id).contains("mac-m4/health/build")
              && model.needsYou == 3, "notice \(model.notice ?? "-"), records \(model.needsRecords.map(\.id)), badge \(model.needsYou)")
        model.needsUndoFor = .seconds(5)
        model.notice = nil
        for p in nav.panels.tree.leaves where p.content?.shownList == .needsYou { nav.panels.close(p.id) }
        await settle(0.4)
    }
    await selectionChecks()

    /// the window behind others, where a panel opens, zoomed clicks, an approval, then the tally (14)
    @MainActor func lastChecks() async {
        // with the window behind others, the sidebar looks as it does in front (James, thread 1018 [9115]): macOS 26 drew
        // its glass a flat grey and faded its text to a quarter
        nav.sidebar = .channel(3)
        var looks: [Bool: (backdrop: Double, text: Double)] = [:], followed: [Bool: Bool] = [:]
        for inFront in [true, false] {
            window.looksInFront = inFront
            for _ in 0..<20 where swiftUIInFront != inFront { await settle(0.25) }   // under load it takes a while to follow
            await settle(1.2)
            followed[inFront] = swiftUIInFront == inFront
            looks[inFront] = capture(window).flatMap { sidebarLook($0, window) }
        }
        window.looksInFront = nil
        if let front = looks[true], let behind = looks[false] {
            check("behind other windows, the sidebar keeps its backdrop and its text as in front",
                  followed[true] == true && followed[false] == true && abs(behind.backdrop - front.backdrop) < 0.08
                  && behind.text > front.text * 0.85,
                  String(format: "backdrop %.2f in front, %.2f behind; text %.2f in front, %.2f behind; SwiftUI followed in front %@, behind %@",
                         front.backdrop, behind.backdrop, front.text, behind.text, "\(followed[true] == true)", "\(followed[false] == true)"))
        } else {
            check("behind other windows, the sidebar keeps its backdrop and its text as in front", false, "no capture of the window")
        }

        // a panel opened with no side named goes where there's room (James, thread 5179 [10027]): the panels know the room
        // they're drawn in, and the new one lands on the side PanelPlacement picks for it
        window.makeFirstResponder(nil)
        await settle(0.3)
        let placeRoom = nav.panels.room
        let placeFrom = nav.panels.focused
        let placed = PanelPlacement.place(.inbox, from: placeFrom, in: nav.panels.tree, room: placeRoom, gap: PanelsView.gap)
        let placedBefore = PanelKeys.frames[placed.panel]
        nav.panels.open(PanelContent(kind: .inbox))
        await settle(0.6)
        let placedNow = PanelKeys.frames[nav.panels.focused], placedKept = PanelKeys.frames[placed.panel]
        let onItsSide = placedNow.flatMap { n in placedKept.map { k in placed.axis == .h ? n.minX > k.maxX && abs(n.minY - k.minY) < 1
                                                                           : n.minY > k.maxY && abs(n.minX - k.minX) < 1 } } ?? false
        check("a panel opened with no side goes where there's room", placeRoom.width > 100 && placeRoom.height > 100 && onItsSide
              && nav.panels.focusedPanel?.content?.kind == .inbox,
              "room \(Int(placeRoom.width))×\(Int(placeRoom.height)), \(placed.axis == .h ? "right of" : "below") a panel \(placedBefore.map { "\(Int($0.width))×\(Int($0.height))" } ?? "-"), \(placed.panel == placeFrom ? "the focused one" : "another"), landed \(placedNow.map { "\($0)" } ?? "-")")

        // zoomed in, a click reaches what's drawn under it (James, thread 1018 [10290]: "the pointer and where I'm clicking
        // is completely out of sync"): SwiftUI found the AppKit views in the zoomed content at the point times the zoom, so
        // the split view that holds the window took clicks in its top-left two thirds only, at 150%
        @MainActor func zoomedMisses(_ zoom: Double) async -> String {
            UserDefaults.standard.set(zoom, forKey: AppZoom.key)
            await settle(1.2)
            @MainActor func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
            guard let split = all(window.contentView!).first(where: { $0 is NSSplitView }) else { return "no split view" }
            let r = split.convert(split.visibleRect, to: nil)
            var missed: [String] = []
            for fx in [0.2, 0.5, 0.8] { for fy in [0.2, 0.5, 0.8] {
                let p = NSPoint(x: r.minX + r.width * fx, y: r.minY + r.height * fy)
                guard let h = window.contentView!.superview!.hitTest(p), h === split || h.isDescendant(of: split) else {
                    missed.append("\(Int(p.x)),\(Int(p.y))"); continue
                }
            } }
            return missed.isEmpty ? "" : "at \(Int(zoom * 100))% missed \(missed.joined(separator: " "))"
        }
        var zoomMisses: [String] = []
        for z in [1.5, 2.0, 1.25, 0.75] { let m = await zoomedMisses(z); if !m.isEmpty { zoomMisses.append(m) } }
        UserDefaults.standard.removeObject(forKey: AppZoom.key)
        await settle(0.8)
        check("zoomed in or out, a click reaches the window's views where they're drawn", zoomMisses.isEmpty, zoomMisses.joined(separator: "; "))

        await dropsOnPages(model: model, nav: nav, window: window)
        await sidebarChecks(model)
        await todayBadgeChecks(model: model)                                // Today's badge (TodayBadge.swift)
        await mediaZoomChecks(model: model, nav: nav, window: window)
        await profilePanelChecks(model: model, nav: nav, window: window)
        await videoChecks()
        await videoSoundChecks()
        await videoLeavesChecks(model: model, nav: nav, window: window)

        // zoomed in or out, a click acts on what's drawn under it (1e; James, thread 1018 [10811]: Other… opened the picture
        // under it). Clicked, where SwiftUI takes it: a decision card's Other… in a long thread opens its field, and a click in
        // each of two thread panels focuses that one. Where an AppKit view takes it (the thread list's and the sidebar's
        // tables), a click there goes to it (ZoomedClicks.target): posted clicks don't select a list's row in this background
        // app even at 100%. A terminal's and a page's views take clicks the same way; drawn in a panel this late in the run
        // only now and then, they're left out. One thread panel to start, so the zoom's room goes to it; here at the end, as
        // the zoom narrows the window's content and can fold the sidebar away
        @MainActor func panelsDown() async {
            while nav.panels.count > 1, let other = nav.panels.tree.leaves.first(where: { $0.id != nav.panels.focused }) { nav.panels.close(other.id) }
            await settle(0.6)
        }
        @MainActor func onScreen(_ v: NSView) -> NSRect { v.convert(v.bounds, to: nil) }
        /// whether a click at the middle of `r` goes to `view` (or a view in it)
        @MainActor func sends(_ r: NSRect, to view: NSView) -> Bool {
            guard let hit = ZoomedClicks.target(at: NSPoint(x: r.midX, y: r.midY), in: window) else { return false }
            return hit === view || hit.isDescendant(of: view)
        }
        let longer = (0..<8).map(earlier)
        var zoomedClicks: [String] = []
        for zoom: Double in [1, 1.25, 1.5, 0.75] {
            UserDefaults.standard.set(zoom, forKey: AppZoom.key)
            await settle(1.2)
            await panelsDown()
            var missed: [String] = []
            let other = await clickOther(after: longer)
            if other != "its field" { missed.append("Other… \(other)") }
            // the thread list's fourth row and the sidebar's c4, where AppKit's tables take a click
            nav.sidebar = .channel(3)
            nav.show(thread: 100)
            await settle(1.0)
            let tables = all(window.contentView!).compactMap { $0 as? NSTableView }.filter { !$0.isHiddenOrHasHiddenAncestor }
            if let list = tables.first(where: { $0.numberOfRows == 6 }) {
                let row = list.convert(list.rect(ofRow: 3), to: nil)
                if !sends(row, to: list) { missed.append("the thread list's row") }
            } else { missed.append("no thread list") }
            if let side = tables.max(by: { $0.numberOfRows < $1.numberOfRows }), side.numberOfRows > 6 {
                let row = side.convert(side.rect(ofRow: side.numberOfRows - 3), to: nil)
                if !sends(row, to: side) { missed.append("the sidebar's row") }
            }                                                      // folded away when zoomed far in: nothing to click
            // two thread panels: a click in the middle of the right one focuses it, then of the left one. Each panel's place
            // in the window, from its room in the zoomed content (PanelKeys.frames, top-left origin) through AppKit
            let left = nav.panels.focused
            nav.panels.split(.h, content: .thread(102))
            await settle(1.0)
            let right = nav.panels.focused
            nav.panels.focus(left)
            await settle(0.4)
            @MainActor func place(_ id: UUID) -> NSRect? {
                guard let f = PanelKeys.frames[id], let content = AppZoom.content(in: window) else { return nil }
                let r = content.isFlipped ? f : NSRect(x: f.minX, y: content.bounds.height - f.maxY, width: f.width, height: f.height)
                return content.convert(r, to: nil)
            }
            if let r = place(right), let l = place(left) {
                await click(r)
                let toRight = nav.panels.focused == right
                await click(l)
                if !toRight || nav.panels.focused != left { missed.append("panels (right \(toRight), left \(nav.panels.focused == left))") }
            } else { missed.append("panels' places") }
            nav.panels.close(right)
            await settle(0.6)
            zoomedClicks.append("\(Int(zoom * 100))%: \(missed.isEmpty ? "all" : "missed " + missed.joined(separator: ", "))")
        }
        UserDefaults.standard.removeObject(forKey: AppZoom.key)
        nav.sidebar = .channel(3)
        await settle(0.8)
        check("zoomed in or out (100%, 125%, 150%, 75%), a click acts on what's drawn under it: a decision card's Other…, a panel, the thread list, the sidebar",
              zoomedClicks.allSatisfy { $0.hasSuffix(": all") }, zoomedClicks.joined(separator: "; "))

        // 14. an approval by keys (thread 10562; James, 5179 [5994]): j onto its card in Needs you, ↩ approves it after the
        // owner's check (Touch ID or the password; a stand-in here, as is the key, in memory), ⌫ denies the next, and e
        // dismisses a decided one. Last: core is a stand-in from here on
        var checksAsked: [String] = []
        AppModel.approvalCheck = { checksAsked.append($0) }
        let approvalKey = P256.Signing.PrivateKey()
        AppModel.approvalKey = { approvalKey }
        let approvalsSent = Locked<[String]>([])
        let iso = ISO8601DateFormatter()
        iso.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        func approval(_ id: String, _ command: String, age: Double, state: String = "pending") -> Approval {
            let a = Approval(id: id, person: "james", machine: "mac-m4", askedBy: "mac-m4", command: command, summary: "Grant linear",
                             routes: [.init(method: "PUT", path: "/v1/workspaces/ws_1/extensions/linear/agents/*")], limit: 2,
                             requestSHA256: "", state: state, createdAt: iso.string(from: Date(timeIntervalSinceNow: -age)),
                             expiresAt: iso.string(from: Date(timeIntervalSinceNow: 600 - age)))
            return Approval(id: a.id, person: a.person, machine: a.machine, askedBy: a.askedBy, command: a.command, summary: a.summary,
                            routes: a.routes, limit: a.limit, requestSHA256: a.cardSHA256, state: state, createdAt: a.createdAt,
                            expiresAt: a.expiresAt)
        }
        let grant = approval("apr_1", "pm grant linear loupe", age: 10), revoke = approval("apr_2", "pm revoke linear cairn", age: 20)
        @Sendable func out(_ a: Approval, _ state: String) -> Data { typedApproval(a, state, times: false) }   // the stub transport's, off the main actor
        guard let smokeAPI = model.api else { stop("no API") }
        BoardV1.answer(smokeAPI, with: StubTransport { method, path, _ in
            approvalsSent.withLock { $0.append("\(method) \(path)") }
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.hasSuffix("/apr_1:approve") { return (200, out(grant, "approved")) }
            if path.hasSuffix("/apr_2:deny") { return (200, out(revoke, "denied")) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        _ = try? await model.workspaceID(BoardV1(smokeAPI))                 // an owner's: approvals are theirs
        model.keepApprovals([grant, revoke])
        nav.openList(.needsYou)                                             // its panel, its list with the keys (5179 [12954])
        await settle(1.6)
        await press("j", window: window)                                    // the newest approval, first in the list
        await settle(0.3)
        await press("enter", window: window)
        for _ in 0..<20 where model.approvals.first(where: { $0.id == "apr_1" })?.state != "approved" { await settle(0.25) }
        let approvedByKey = model.approvals.first { $0.id == "apr_1" }?.state == "approved"
        let posted = approvalsSent.withLock { $0 }.contains { $0.hasPrefix("POST") && $0.hasSuffix("/approvals/apr_1:approve") }
        check("↩ on an approval asks the owner's check, then signs and sends Approve",
              approvedByKey && posted && checksAsked == ["let mac-m4 run pm grant linear loupe as you"],
              "approved \(approvedByKey), posted \(posted), checks \(checksAsked), keys in \(String(describing: nav.keysIn))")
        await press("j", window: window)                                    // the other
        await settle(0.3)
        await press("delete", window: window)
        for _ in 0..<20 where model.approvals.first(where: { $0.id == "apr_2" })?.state != "denied" { await settle(0.25) }
        let deniedByKey = model.approvals.first { $0.id == "apr_2" }?.state == "denied"
        check("⌫ on an approval denies it, with no check", deniedByKey && checksAsked.count == 1,
              "denied \(deniedByKey), checks \(checksAsked.count), sent \(approvalsSent.withLock { $0 }.filter { $0.contains("approvals") })")
        await press("e", window: window)                                    // decided: dismissed
        await settle(0.5)
        check("e on a decided approval dismisses it", !model.shownApprovals().contains { $0.id == "apr_2" } && model.approvalsWaiting == 0,
              "shown \(model.shownApprovals().map(\.id)), waiting \(model.approvalsWaiting)")
        for p in nav.panels.tree.leaves where p.content?.shownList == .needsYou { nav.panels.close(p.id) }
        await settle(0.4)
        await readCardChecks(model: model, window: window)                  // a read card from its push (ReadCards.swift)

        await pickerSwapChecks(model: model, nav: nav, window: window)    // a panel's picker swapped keeps the keys (PickerKeys.swift)
        await marketplaceChecks(model: model, nav: nav, window: window)
        await sidebarPanelChecks(model: model, nav: nav, window: window)
        await projectPanelChecks(model: model, nav: nav, window: window)
        consoleLinkCheck(nav: nav)
        await thisMacDownloadChecks(model: model)
        await thisMacOnByDefaultChecks(model: model)
        leftTheSandboxCheck()
        await updateChecks(model: model, nav: nav, window: window)         // the prompt's keys (Updates.swift, MB-548)
        await replyChecks(model: model, nav: nav, window: window)
        await spawnTabChecks(model: model, nav: nav, window: window)
        await jumpChecks(model: model, nav: nav, window: window)
        await openMarkChecks(model: model, nav: nav, window: window)        // where opening a thread lands (OpenMarks.swift)
        await taskChecks(model: model, nav: nav, window: window)
        await searchTaskChecks(model: model, nav: nav, window: window)      // tasks in search (SearchTasks.swift)
        await jumpTaskChecks(model: model, nav: nav, window: window)        // and in ⌘K's sheet
        await cardClickChecks(model: model, nav: nav, window: window)       // a click on a card's words (CardClicks.swift)
        await finderChecks(model: model, nav: nav, window: window)          // Show in Finder (Finder.swift)
        await archiveChecks(model: model, nav: nav, window: window)         // archiving a board by keys (Archive.swift)
        await taskCloseChecks(model: model, nav: nav, window: window)       // closing and deleting a task (TaskClose.swift)
        await refCardsChecks(model: model, nav: nav, window: window)        // a task's references by keys (RefCards.swift, MB-610)
        await moveTaskChecks(model: model, nav: nav, window: window)        // moving a task to another project (MoveTaskKeys.swift, MB-627)
        await linkTaskChecks(model: model, nav: nav, window: window)        // Link to Task… on a post (LinkTaskKeys.swift, MB-536)
        await sideLongChecks(model: model, nav: nav, window: window)        // a long reply in a side thread (SideLong.swift)
        await sideHeaderChecks(model: model, nav: nav, window: window)      // a side thread's header stays put (SideHeader.swift)
        await sideInPanelChecks(model: model, nav: nav, window: window)     // side threads inside their thread's panel (SideInPanel.swift)
        await traceChecks(model: model, main: window)                       // a trace's keys (Trace.swift, EXT-53)
        await workflowsChecks(model: model, nav: nav, window: window)       // workflows by keys (WorkflowKeys.swift, FLOW-4)
        await graphChecks(model: model, nav: nav, window: window)           // a workflow's graph by keys (GraphKeys.swift, FLOW-12)
        await instructionsChecks(model: model, nav: nav, window: window)    // a pane's instructions (Instructions.swift, FLOW-4)
        await voiceChecks(model: model, nav: nav, main: window)             // an agent's voice picker (VoiceKeys.swift, VOICE-8)
        await callChecks(model: model)                                      // a call pane's mute, hand and leave (CallKeys.swift, VOICE-10)
        await callStartChecks(model: model, nav: nav, window: window)       // ⇧⌘H's picker, start, join, leave, ⌥⌘3 (CallStartKeys.swift, VOICE-16)
        await shareChecks(model: model)                                     // the stage, S, C, ⇧S and ] in a call (ShareKeys.swift, VOICE-35)
        await panelFocusChecks(model: model, nav: nav, window: window)      // one mark where the keys are (PanelFocus.swift, MB-736)
        await traceFocusChecks(model: model, nav: nav, window: window)      // a trace's panel keeps its keys (TraceFocus.swift, MB-619)
        await traceNavChecks(model: model, main: window)                    // the trace navigator's keys (TraceNav.swift, EXT-70)
        await controlChecks(model: model, nav: nav, window: window)         // a screen pane controlling its Mac (Control.swift, EXT-60)
        await signInKeepChecks(model: model)                                // a reply box's form outlives its sign-in's page (SignInKeep.swift, EXT-64)
        await needsMenuChecks(model: model)                                 // Needs you's Mark Complete and Dismiss (NeedsMenu.swift, MB-616)
        await chromeChecks(model: model, main: nil)                         // Night and Day's chrome, Dusk's accent (Chrome.swift, MB-803)
        await refPostsChecks(model: model, nav: nav, window: window)        // a mention's @N, a post's author and quote by keys (RefPosts.swift, MB-610)
        await refsChecks(model: model, nav: nav, window: window)            // ⌥⌘L on what has the keys (Refs.swift, MB-660)
        await threadMenuChecks(model: model)                                // a thread row's menu and keys (ThreadRowMenu.swift, MB-623)
        await pinnedChecks(model: model, nav: nav, window: window)          // pinned posts and Pinned (PinnedKeys.swift, MB-624)
        await statusPillChecks(model: model, nav: nav, window: window)      // a thread's status lines as one pill, ⌥⌘S (StatusPill.swift, MB-629)
        await threadArchiveChecks(model: model, nav: nav, window: window)   // archived threads: the fold, the bar, ⌃⌘E (ArchivedThreads.swift, MB-638)
        await projectPanelShots(model: model)
        await vimCursorShots(model: model, nav: nav, window: window)        // last: it changes the theme

        let failed = results.filter { !$0.1 }
        print("\(results.count - failed.count) of \(results.count) passed")
        window.orderOut(nil)
        exit(failed.isEmpty ? 0 : 1)
    }
    await lastChecks()
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
app.run()
