import AppKit
import SwiftUI

// View › Actual Size, Zoom In and Zoom Out (James, thread 649 [8140]): the whole app bigger or smaller, as a
// browser zooms its page, 50% to 200%, kept on this Mac. macOS's SwiftUI text keeps its size at every
// dynamicTypeSize, so the window's content is laid out at its width over the zoom and drawn that much bigger by
// AppKit (ZoomBox's bounds), which takes clicks, drags and keys where they show: the content reflows, as a page
// does, and the toolbar stays as it is, as a browser's. A terminal's or a web page's own text isn't zoomed
// (KeptViewHost undoes it): the same keys change its font or its page zoom while it has the focus (MacActions).

enum AppZoom {
    /// a browser's steps
    static let steps: [Double] = [0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2]
    /// this Mac's zoom (ios/settings.toml)
    static let key = "appZoom"

    /// The zoom as kept, in 50%…200% (`defaults write` can give any number).
    static var current: Double { clamped(UserDefaults.standard.object(forKey: key) as? Double ?? 1) }

    static func clamped(_ zoom: Double) -> Double { zoom.isFinite ? min(max(zoom, steps[0]), steps[steps.count - 1]) : 1 }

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
