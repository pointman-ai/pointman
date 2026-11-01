import AppKit
import SwiftUI

// View › Actual Size, Zoom In and Zoom Out (James, thread 649 [8140]): the whole app bigger or smaller, as a
// browser zooms its page, 50% to 200%, kept on this Mac. macOS's SwiftUI text keeps its size at every
// dynamicTypeSize, so the window's content is laid out at its width over the zoom and drawn that much bigger by
// AppKit (ZoomBox's bounds), which takes clicks, drags and keys where they show: the content reflows, as a page
// does, and the toolbar stays as it is, as a browser's. A terminal's or a web page's own text isn't zoomed
// (KeptViewHost undoes it): the same keys change its font or its page zoom while it has the focus (MacActions).

enum AppZoom {
    /// a browser's steps, each a whole number of sixteenths (MB-738): 50, 68.75, 75, 81.25, 87.5, 100, 112.5, 125, 150,
    /// 175 and 200%.
    /// The content is laid out at the window's size over the zoom, and at a zoom a double can't hold (1.1, 1.2, even
    /// 32/29) SwiftUI's AppKit fields came out with their min over their max (18 pt over 1.1 = 16.363636…): the window
    /// asked for Update Constraints passes until AppKit threw (30 Oct) or took no clicks (31 Oct, James, thread 1018
    /// [28812]). RenderBench logged none at 1, 1.125, 1.25, 1.5 or 2, and some at each of 1.1, 1.2, 32/29 and 256/233.
    static let steps: [Double] = [8, 11, 12, 13, 14, 16, 18, 20, 24, 28, 32].map { $0 / 16 }
    /// this Mac's zoom (ios/settings.toml)
    static let key = "appZoom"

    /// The zoom as kept, at its nearest step: `defaults write`, or a build before MB-738's steps (1.1), can give any number.
    static var current: Double { clamped(UserDefaults.standard.object(forKey: key) as? Double ?? 1) }

    /// The step nearest `zoom`, 50%…200%; 100% for one that isn't a number.
    static func clamped(_ zoom: Double) -> Double {
        guard zoom.isFinite else { return 1 }
        return steps.min { abs($0 - zoom) < abs($1 - zoom) } ?? 1
    }

    /// The step after `zoom` up (1) or down (-1), nil past the last; from between two steps, the next one that way.
    static func step(_ by: Int, from zoom: Double) -> Double? {
        by > 0 ? steps.first { $0 > zoom + 0.001 } : steps.last { $0 < zoom - 0.001 }
    }

    /// Zooms the app in (1), out (-1) or back to 100% (0): false when it's there already.
    @MainActor @discardableResult static func zoom(_ by: Int) -> Bool {
        let now = current
        guard let next = by == 0 ? (now == 1 ? nil : 1) : step(by, from: now) else { return false }
        UserDefaults.standard.set(next, forKey: key)
        return true
    }

    /// The zoomed content of each window, while it's there: the views that turn a point in the window into one in
    /// the content (PanelKeys) ask it.
    @MainActor static func content(in window: NSWindow?) -> NSView? {
        boxes.allObjects.first { $0.window === window && window != nil }?.host
    }

    /// The window's content, while it's zoomed in or out.
    @MainActor static func zoomed(_ window: NSWindow?) -> NSView? {
        boxes.allObjects.first { $0.window === window && window != nil && $0.zoom != 1 }
    }

    @MainActor fileprivate static let boxes = NSHashTable<ZoomBox>.weakObjects()
}

/// The main window's content at this Mac's zoom (AppZoom), and the window never smaller than it needs.
struct Zoomed<Content: View>: View {
    @AppStorage(AppZoom.key) private var zoom = 1.0
    @State private var least = ZoomLeast()
    /// the window's least size, in the screen's points, whatever the content's
    let minSize: CGSize
    let content: Content

    init(minSize: CGSize, @ViewBuilder content: () -> Content) {
        self.minSize = minSize
        self.content = content()
    }

    var body: some View {
        let zoom = CGFloat(AppZoom.clamped(zoom))
        // the content's least size on the screen (James, thread 649 [8228]): zoomed in, the window let itself be
        // narrower than that, and held the content at its least, cut off at the edge and still while it was resized.
        // SwiftUI makes the window's least size from this frame, as it did from the content's before the zoom
        // hosted it; never more than the screen, so zoomed far in the content is cut off rather than the window
        // run off the screen.
        let room = NSScreen.main?.visibleFrame.size ?? CGSize(width: CGFloat.infinity, height: .infinity)
        ZoomedHost(zoom: zoom, content: LeastLayout(least: least) { content.environment(\.appZoom, zoom) })
            .ignoresSafeArea()                   // under the toolbar, as the window's own content is (ZoomHost's safe area)
            .frame(minWidth: min(max(minSize.width, least.size.width * zoom), room.width),
                   minHeight: min(max(minSize.height, least.size.height * zoom), room.height))
    }
}

/// The content's least size in its own points, as its layout last found it (LeastLayout).
@Observable
final class ZoomLeast {
    private(set) var size = CGSize.zero

    /// After the layout pass, and only when it changed.
    fileprivate func found(_ size: CGSize) {
        DispatchQueue.main.async { [weak self] in
            guard let self, abs(self.size.width - size.width) > 0.5 || abs(self.size.height - size.height) > 0.5 else { return }
            self.size = size
        }
    }
}

/// Lays the content out as it is, and measures its least size as it goes: what it takes when offered nothing,
/// SwiftUI's own measure, as the window's least size was before the zoom hosted the content.
private struct LeastLayout: Layout {
    let least: ZoomLeast

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        subviews.first?.sizeThatFits(proposal) ?? .zero
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard let content = subviews.first else { return }
        content.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
        least.found(content.sizeThatFits(.zero))
    }
}

extension EnvironmentValues {
    /// the window's zoom, for what sizes itself in the screen's own points (a session's terminal, KeptViewHost's)
    @Entry var appZoom: CGFloat = 1
}

/// Hosts the content in a view of its own, inside the box that zooms it.
private struct ZoomedHost<Content: View>: NSViewRepresentable {
    let zoom: CGFloat
    let content: Content

    final class Coordinator {
        var host: ZoomHost<Content>?
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> ZoomBox {
        let host = ZoomHost(rootView: content)
        host.sceneBridgingOptions = .all             // its toolbar and title are the window's
        context.coordinator.host = host
        let box = ZoomBox(host: host)
        box.zoom = zoom
        return box
    }

    func updateNSView(_ box: ZoomBox, context: Context) {
        context.coordinator.host?.rootView = content
        box.zoom = zoom
    }

    /// What it's offered, as the window's content is, and where it's offered nothing, the content's own ideal size.
    /// Left to SwiftUI, an AppKit view is measured by Auto Layout over every view in it, here every view of the app's,
    /// each time the window's own SwiftUI updated: the Mac hung in that on 12 Oct and spent half its CPU there for
    /// hours (thread 1018).
    func sizeThatFits(_ proposal: ProposedViewSize, nsView box: ZoomBox, context: Context) -> CGSize? {
        guard proposal.width == nil || proposal.height == nil else { return proposal.replacingUnspecifiedDimensions() }
        let ideal = box.host.intrinsicContentSize          // SwiftUI's own, in the content's points
        return CGSize(width: proposal.width ?? max(0, ideal.width) * zoom, height: proposal.height ?? max(0, ideal.height) * zoom)
    }
}

/// The content's host: its safe area (under the toolbar) in its own, zoomed, points, and where a click goes.
private final class ZoomHost<Content: View>: NSHostingView<Content> {
    /// The view under a point in the box's points. Zoomed in, SwiftUI found the AppKit views in it (a post's text, the
    /// lists, the split view itself) at the point times the zoom, from the top left, so a click reached what was drawn
    /// that much further away and AppKit's views couldn't be clicked where they show (James, 1018 [10290]); 75% was
    /// right. The sharp text's scale (ZoomScale, zoomed in only) is in SwiftUI's sums: the point goes in over the zoom.
    /// Not always (it sent a click in a thread to the thread list beside it): a click goes by ZoomedClicks.
    override func hitTest(_ point: NSPoint) -> NSView? {
        let zoom = (superview as? ZoomBox)?.zoom ?? 1
        guard zoom > 1 else { return super.hitTest(point) }
        return super.hitTest(NSPoint(x: point.x / zoom, y: point.y / zoom))
    }

    override var safeAreaInsets: NSEdgeInsets {
        let insets = super.safeAreaInsets, zoom = (superview as? ZoomBox)?.zoom ?? 1
        guard zoom != 1 else { return insets }
        return NSEdgeInsets(top: insets.top / zoom, left: insets.left / zoom, bottom: insets.bottom / zoom, right: insets.right / zoom)
    }
}

/// Lays its host out at its own size over the zoom, and draws it that much bigger: its bounds are its frame over the
/// zoom, so AppKit scales what's in it, its clicks and keys too, and draws AppKit's own text at the screen's
/// pixels. SwiftUI's is drawn sharp by ZoomScale.
final class ZoomBox: NSView {
    fileprivate let host: NSView

    var zoom: CGFloat = 1 {
        didSet {
            guard zoom != oldValue else { return }
            ZoomScale.zoom(window, zoom)
            place()
            redraw(self)
            if zoom != 1 { ZoomedClicks.install(in: window) }
        }
    }

    fileprivate init(host: NSView) {
        self.host = host
        super.init(frame: .zero)
        addSubview(host)
        AppZoom.boxes.add(self)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    override var isFlipped: Bool { true }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        place()
    }

    override func layout() {
        super.layout()
        place()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        ZoomScale.zoom(window, zoom)
        if zoom != 1 { ZoomedClicks.install(in: window) }
    }


    private func place() {
        let size = NSSize(width: frame.width / zoom, height: frame.height / zoom)
        if bounds.size != size { setBoundsSize(size) }
        if host.frame != bounds { host.frame = bounds }
    }

    /// Every view in it draws again at its new scale, as when the window moves to another screen: SwiftUI's at
    /// ZoomScale's, AppKit's at the bounds', a terminal's and a page's back at 1:1 (KeptViewHost).
    private func redraw(_ view: NSView) {
        view.viewDidChangeBackingProperties()
        view.needsLayout = true
        view.needsDisplay = true
        for sub in view.subviews { redraw(sub) }
    }
}

/// SwiftUI's hosts find what's under a click from where it is in the window, as far into them as it is from their top
/// left, whatever scale they're drawn at (James, thread 1018 [10811]): zoomed, a click acted on what was drawn the zoom
/// times further in, so Other… on a decision card opened the picture under it, and at 75% a click landed nearer the
/// top left. Their hit tests are thrown off too, more or less as the sharp text's scale (ZoomScale) goes: 14 Oct's
/// divide (ZoomHost) sent a click in a thread to the thread list beside it. So while the window is zoomed, a press goes
/// to what's drawn under it by AppKit's sums alone: the view there that takes clicks itself (its own mouseDown: a text
/// field, a list's table, a terminal, a page) gets it as it was; else the innermost SwiftUI host there (the window's, a
/// split view column's, a list cell's) gets it moved in by its scale from its top left, where SwiftUI looks.
enum ZoomedClicks {
    private static let presses: Set<NSEvent.EventType> = [.leftMouseDown, .rightMouseDown, .otherMouseDown]
    private static let held: Set<NSEvent.EventType> = [.leftMouseDragged, .leftMouseUp, .rightMouseDragged, .rightMouseUp,
                                                       .otherMouseDragged, .otherMouseUp]
    private static let releases: Set<NSEvent.EventType> = [.leftMouseUp, .rightMouseUp, .otherMouseUp]
    /// the last press (AppKit's current event stays the one that came in), moved, and the view drawn under it, till the
    /// next; and the host a press is in, for its drags and release
    @MainActor private static var moving: (event: NSEvent, moved: NSEvent, view: NSView)?
    @MainActor private static var pressed: NSView?
    /// the events moved here lately: AppKit sends a press it held back (in a window that isn't in front, over a view that
    /// asks it to) through sendEvent again, new events at the moved place, and they were moved twice (an image's
    /// double-click at 150% panned it instead of fitting it again)
    @MainActor private static var sent: [NSEvent] = []

    /// A press, drag or release ZoomedClicks moved, or AppKit's copy of one (a press held back, sent again at the moved
    /// place): it's where its host reads it, not where the pointer is. The app's event monitors read a press where it
    /// is, so they leave these: the moved place lies nearer the host's top left, over another panel (MB-737: at 150% a
    /// double-click on a file's image in the right panel focused the thread's panel to its left, and didn't fit it).
    @MainActor static func isMoved(_ event: NSEvent) -> Bool { sent.contains { $0.type == event.type && same($0, event) } }

    /// the window and frame classes whose methods were taken (sendEvent moves a click, the frame's hit test answers it)
    @MainActor private static var taken = Set<ObjectIdentifier>()

    /// From the first zoom on, the window moves each pointer event as it sends it to its views (after the app's own
    /// event monitors, PanelKeys', which read the click where it is), and its frame (NSThemeFrame, the root of its views)
    /// answers a moved click with the view drawn under the pointer, wherever the moved point is (zoomed out, it can be
    /// past the window's edge). AppKit asks the frame by the event (`_hitTestForEvent:`), not by its hitTest.
    @MainActor static func install(in window: NSWindow?) {
        guard let window, let root = window.contentView?.superview else { return }
        let send = #selector(NSWindow.sendEvent(_:)), windowClass = own(window)
        if taken.insert(ObjectIdentifier(windowClass)).inserted, let method = class_getInstanceMethod(windowClass, send) {
            typealias Send = @convention(c) (NSWindow, Selector, NSEvent) -> Void
            let original = unsafeBitCast(class_getMethodImplementation(windowClass, send), to: Send.self)
            let sending: @convention(block) (NSWindow, NSEvent) -> Void = { window, event in
                original(window, send, MainActor.assumeIsolated { moved(event) })
            }
            class_replaceMethod(windowClass, send, imp_implementationWithBlock(sending), method_getTypeEncoding(method))   // its own only
        }
        let hit = NSSelectorFromString("_hitTestForEvent:"), frameClass = own(root)
        if taken.insert(ObjectIdentifier(frameClass)).inserted, let method = class_getInstanceMethod(frameClass, hit) {
            typealias Hit = @convention(c) (NSView, Selector, NSEvent) -> NSView?
            let original = unsafeBitCast(class_getMethodImplementation(frameClass, hit), to: Hit.self)
            let answering: @convention(block) (NSView, NSEvent) -> NSView? = { view, event in
                MainActor.assumeIsolated { target(of: event, in: view.window) } ?? original(view, hit, event)
            }
            class_replaceMethod(frameClass, hit, imp_implementationWithBlock(answering), method_getTypeEncoding(method))
        }
    }

    /// An object's class, not KVO's (it comes and goes).
    private static func own(_ object: AnyObject) -> AnyClass {
        var cls: AnyClass = object_getClass(object)!
        while NSStringFromClass(cls).hasPrefix("NSKVONotifying_"), let real = class_getSuperclass(cls) { cls = real }
        return cls
    }

    /// While a moved event goes out in `window` (or again, held back), the view drawn under it.
    @MainActor private static func target(of event: NSEvent, in window: NSWindow?) -> NSView? {
        guard let moving, event === moving.event || same(event, moving.moved), moving.view.window === window,
              window != nil else { return nil }
        return moving.view
    }

    /// One of AppKit's copies of a moved event: at its place in the window, within a second of it (a held-back press
    /// comes back as a press and a release at the moved place, with a later time).
    private static func same(_ a: NSEvent, _ b: NSEvent) -> Bool {
        a === b || a.window === b.window && abs(a.timestamp - b.timestamp) < 1
            && abs(a.locationInWindow.x - b.locationInWindow.x) < 0.5 && abs(a.locationInWindow.y - b.locationInWindow.y) < 0.5
    }

    @MainActor private static func moved(_ event: NSEvent) -> NSEvent {
        guard presses.contains(event.type) || held.contains(event.type) || event.type == .mouseMoved,
              !sent.contains(where: { same($0, event) }), let window = event.window,
              let box = AppZoom.zoomed(window), let root = window.contentView?.superview else { return event }
        if held.contains(event.type) {                     // a press's drags and release: in the host it was pressed in
            guard let host = pressed else { return event }
            if releases.contains(event.type) { pressed = nil }
            return move(event, in: host)
        }
        moving = nil
        if presses.contains(event.type) { pressed = nil }
        // the title bar's and the toolbar's clicks, over the content, as AppKit sends them
        guard let found = root.hitTest(event.locationInWindow), found === box || found.isDescendant(of: box),
              let under = drawn(at: event.locationInWindow, in: box) else { return event }
        let out = under.control == nil ? move(event, in: under.host) : event
        if presses.contains(event.type) {
            pressed = under.control == nil ? under.host : nil
            moving = (event, out, under.control ?? leaf(under.host, at: event.locationInWindow))
        }
        return out
    }

    /// The view a click at a point in the window goes to: while it's zoomed, what's drawn there (`drawn`); else AppKit's.
    @MainActor static func target(at point: NSPoint, in window: NSWindow) -> NSView? {
        guard let box = AppZoom.zoomed(window), let under = drawn(at: point, in: box) else {
            return window.contentView?.superview?.hitTest(point)
        }
        return under.control ?? leaf(under.host, at: point)
    }

    /// The view in a host that SwiftUI gives a click to there (a scroll view's content, say): the host's own hit test,
    /// right for a host in the box (a column's, a cell's), not for the box's own, which is off by the zoom (ZoomHost).
    @MainActor private static func leaf(_ host: NSView, at point: NSPoint) -> NSView {
        guard !(host.superview is ZoomBox), let outer = host.superview,
              let hit = host.hitTest(outer.convert(point, from: nil)), hit === host || hit.isDescendant(of: host) else { return host }
        return hit
    }

    /// What's drawn under a point in the window, inside the zoom box, by AppKit's sums alone: the innermost SwiftUI host
    /// there, and in it the view that takes clicks itself, if there's one. A view over another that's neither (a focus
    /// ring's, a picture's, a control's stand-in) is looked through.
    @MainActor private static func drawn(at point: NSPoint, in box: NSView) -> (host: NSView, control: NSView?)? {
        guard let outer = box.superview, let found = look(box, at: outer.convert(point, from: nil), (nil, nil)),
              let host = found.host else { return nil }
        return (host, found.control)
    }

    @MainActor private static func look(_ view: NSView, at point: NSPoint, _ outer: (host: NSView?, control: NSView?))
        -> (host: NSView?, control: NSView?)? {
        guard !view.isHidden, view.alphaValue > 0, view.frame.contains(point) else { return nil }
        var here = outer
        if isHost(view) { here = (view, nil) } else if takesClicks(view) { here.control = view }
        let inner = view.convert(point, from: view.superview)
        for sub in view.subviews.reversed() {
            if let found = look(sub, at: inner, here), found.host !== here.host || found.control !== here.control { return found }
        }
        return here
    }

    /// A SwiftUI host: an NSHostingView (generic, so a class per content).
    private static func isHost(_ view: NSView) -> Bool {
        var cls: AnyClass? = object_getClass(view)
        while let c = cls, c != NSView.self {
            if NSStringFromClass(c).hasPrefix("_TtGC7SwiftUI13NSHostingView") { return true }
            cls = class_getSuperclass(c)
        }
        return false
    }

    /// A view with a mouseDown of its own, as AppKit's controls have; SwiftUI's views hand a click to their host.
    private static func takesClicks(_ view: NSView) -> Bool {
        let sel = #selector(NSView.mouseDown(with:))
        return class_getMethodImplementation(object_getClass(view), sel) != class_getMethodImplementation(NSView.self, sel)
    }

    /// The event as `host` reads it: from its top left, its distance in the window over its scale.
    @MainActor private static func move(_ event: NSEvent, in host: NSView) -> NSEvent {
        guard let window = host.window, host.bounds.width > 0 else { return event }
        let drawn = host.convert(host.bounds, to: nil)
        let scale = drawn.width / host.bounds.width
        guard abs(scale - 1) > 0.001, let cg = event.cgEvent?.copy() else { return event }
        let p = event.locationInWindow
        let at = NSPoint(x: drawn.minX + (p.x - drawn.minX) / scale, y: drawn.maxY - (drawn.maxY - p.y) / scale)
        let screen = window.convertPoint(toScreen: at)
        cg.location = CGPoint(x: screen.x, y: (NSScreen.screens.first?.frame.maxY ?? 0) - screen.y)   // the display's, from the top
        guard let out = NSEvent(cgEvent: cg) else { return event }
        if event.type != .mouseMoved { sent = Array(sent.suffix(7)) + [out] }
        return out
    }
}

/// Where a SwiftUI view sits in the window's zoomed content (its top left, in the content's points), as AppKit has it:
/// SwiftUI's own `.global` frame takes a host's place in the window as its own (ZoomedClicks), so zoomed, in a split
/// view's column it was off by the zoom. Put it behind the view, the same size.
struct ContentOrigin: NSViewRepresentable {
    let probe: ContentOriginProbe
    func makeNSView(context: Context) -> ContentOriginProbe { probe }
    func updateNSView(_ probe: ContentOriginProbe, context: Context) {}
}

final class ContentOriginProbe: NSView {
    /// told where it is (nil while it isn't in a window with zoomed content) when given and as it's placed again
    var report: ((CGPoint?) -> Void)? {
        didSet { report?(origin) }
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        report?(origin)
    }

    override func layout() {
        super.layout()
        report?(origin)
    }

    private var origin: CGPoint? {
        guard let content = AppZoom.content(in: window) else { return nil }
        let r = convert(bounds, to: content)
        return CGPoint(x: r.minX, y: content.isFlipped ? r.minY : content.bounds.height - r.maxY)
    }
}

/// SwiftUI draws its text at its window's backingScaleFactor, which knows nothing of the zoom: at 150% its text
/// was drawn at 2x and stretched, soft (AppKit's own views take the bounds' scale, and were sharp). So the main
/// window answers SwiftUI's own ask (NSHostingView.updateRenderContext, straight from SwiftUI's code) with the
/// screen's scale times the zoom while it's zoomed in, and everyone else (AppKit, which scales by the bounds
/// itself, Ghostty and WebKit, 1:1 in KeptViewHost) with the screen's. Zoomed out, all take the screen's: drawn
/// at 2x and made smaller, text stays sharp, and the toolbar, drawn at the window's scale, isn't made blurry.
/// Were SwiftUI to ask another way one day, its text would be soft while zoomed in, and nothing more.
enum ZoomScale {
    // the zoomed window and its zoom (only the main window zooms); read by the getter on the main thread only
    private nonisolated(unsafe) static weak var window: NSWindow?
    private nonisolated(unsafe) static var scale: CGFloat = 1
    private nonisolated(unsafe) static var original: IMP?
    /// SwiftUI's and SwiftUICore's code in memory, to tell their own asks from AppKit's
    private nonisolated(unsafe) static var swiftUI: [Range<UInt>] = []
    /// how many frames up from the getter's own its caller is: 1, or more where the build puts thunks between;
    /// 0 until it's known (calibrate)
    private nonisolated(unsafe) static var depth = 0
    /// while calibrate asks: each ask's frames
    private nonisolated(unsafe) static var probes: [[UInt]]?
    /// room for the getter's frames, made once (the getter runs on the main thread)
    private nonisolated(unsafe) static let frames = UnsafeMutablePointer<UnsafeMutableRawPointer?>.allocate(capacity: 8)

    @MainActor static func zoom(_ window: NSWindow?, _ zoom: CGFloat) {
        guard let window else { return }
        _ = install
        if depth == 0 { calibrate(window) }
        Self.window = window
        scale = zoom
    }

    private typealias Getter = @convention(c) (NSWindow, Selector) -> CGFloat

    /// NSWindow's backingScaleFactor, answered as above, from the first zoom on.
    @MainActor private static let install: Void = {
        swiftUI = codeRanges(of: ["/SwiftUI.framework/Versions/A/SwiftUI", "/SwiftUICore.framework/Versions/A/SwiftUICore"])
        let sel = #selector(getter: NSWindow.backingScaleFactor)
        guard !swiftUI.isEmpty, let method = class_getInstanceMethod(NSWindow.self, sel) else { return }
        original = method_getImplementation(method)
        let getter: Getter = { window, sel in
            let real = unsafeBitCast(ZoomScale.original, to: Getter.self)(window, sel)
            guard Thread.isMainThread else { return real }
            if ZoomScale.probes != nil {                           // calibrate's asks: their frames
                let n = Int(backtrace(ZoomScale.frames, 8))
                ZoomScale.probes?.append((0..<n).map { UInt(bitPattern: ZoomScale.frames[$0]) })
                return real
            }
            let depth = ZoomScale.depth
            guard depth > 0, ZoomScale.scale > 1, window === ZoomScale.window,
                  Int(backtrace(ZoomScale.frames, Int32(depth + 1))) == depth + 1, let caller = ZoomScale.frames[depth] else { return real }
            let at = UInt(bitPattern: caller)
            return ZoomScale.swiftUI.contains { $0.contains(at) } ? real * ZoomScale.scale : real
        }
        method_setImplementation(method, unsafeBitCast(getter, to: IMP.self))
    }()

    /// Asks the getter from two places, so it learns how far up its caller is in this build: the frames the two
    /// asks share are the getter's own (and its thunks'), and the first that differs is the caller's.
    @MainActor @inline(never) private static func calibrate(_ window: NSWindow) {
        guard original != nil else { return }
        probes = []
        _ = window.backingScaleFactor
        askAgain(window)
        let asked = probes ?? []
        probes = nil
        guard asked.count == 2 else { return }
        let (a, b) = (asked[0], asked[1])
        depth = (1..<min(a.count, b.count)).first { a[$0] != b[$0] } ?? 0
    }

    @MainActor @inline(never) private static func askAgain(_ window: NSWindow) { _ = window.backingScaleFactor }

    /// The __TEXT segments of the loaded images whose paths end so.
    private static func codeRanges(of names: [String]) -> [Range<UInt>] {
        var out: [Range<UInt>] = []
        for i in 0..<_dyld_image_count() {
            guard let path = _dyld_get_image_name(i).map({ String(cString: $0) }), names.contains(where: path.hasSuffix),
                  let header = _dyld_get_image_header(i) else { continue }
            var size: UInt = 0
            let header64 = UnsafeRawPointer(header).assumingMemoryBound(to: mach_header_64.self)
            guard let text = getsegmentdata(header64, "__TEXT", &size) else { continue }
            let start = UInt(bitPattern: text)
            out.append(start..<start + size)
        }
        return out
    }

    /// how far up the getter found its caller (keys-smoke checks it's found)
    static var callerDepth: Int { depth }
}
