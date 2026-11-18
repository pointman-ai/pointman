import AppKit

// Zooming into a file where it's shown (James, thread 649 [11158]: "scroll in and out when hovered over an image or
// other media"). Over an image or a video a scroll zooms at the pointer, as a pinch does, and a drag pans; over what
// scrolls (a PDF, a text, a page) a scroll still scrolls, and ⌘-scroll and a pinch zoom. View › Actual Size, Zoom In
// and Zoom Out (⌘0 ⌘+ ⌘−) are the zoom's while the file has the focus. The arithmetic and the events are here, the
// viewers in MediaViews.swift.

/// How far into an image you've looked (MB-258): `scale` 1 fits it to its box; `offset` moves its
/// centre from the box's centre, in points.
struct ImageZoom: Equatable {
    var scale: CGFloat = 1
    var offset: CGSize = .zero

    static let most: CGFloat = 12

    /// The image fitted to the box, whole.
    static func fitted(aspect: CGFloat, in box: CGSize) -> CGSize {
        guard aspect > 0, box.width > 0, box.height > 0 else { return .zero }
        return box.width / box.height > aspect ? CGSize(width: box.height * aspect, height: box.height)
                                               : CGSize(width: box.width, height: box.width / aspect)
    }

    /// The scale that shows the image's pixels one to one on this screen.
    static func actualSize(pixels: CGFloat?, fit: CGSize, backing: CGFloat) -> CGFloat? {
        guard let pixels, pixels > 0, fit.width > 0 else { return nil }
        return pixels / backing / fit.width
    }

    /// How much a scroll of `dy` points zooms: in as the page would scroll up (fingers down the trackpad), out the
    /// other way, a wheel's click (12 points) by an eighth.
    static func scrolled(_ dy: CGFloat) -> CGFloat { exp(dy * 0.01) }

    /// Never smaller than the box, never so far over that the image leaves it.
    func clamped(fit: CGSize, box: CGSize) -> ImageZoom {
        let s = min(max(scale, 1), Self.most)
        let room = CGSize(width: max(0, (fit.width * s - box.width) / 2), height: max(0, (fit.height * s - box.height) / 2))
        return ImageZoom(scale: s, offset: CGSize(width: min(max(offset.width, -room.width), room.width),
                                                  height: min(max(offset.height, -room.height), room.height)))
    }

    /// Zoomed to `to`, keeping what's under `point` (from the box's centre) where it is.
    func zoomed(to: CGFloat, at point: CGSize, fit: CGSize, box: CGSize) -> ImageZoom {
        let s = min(max(to, 1), Self.most), k = s / scale
        return ImageZoom(scale: s, offset: CGSize(width: point.width - (point.width - offset.width) * k,
                                                  height: point.height - (point.height - offset.height) * k))
            .clamped(fit: fit, box: box)
    }

    /// Moved `by` points, as a drag or a ⌥-scroll moves it.
    func panned(_ by: CGSize, fit: CGSize, box: CGSize) -> ImageZoom {
        ImageZoom(scale: scale, offset: CGSize(width: offset.width + by.width, height: offset.height + by.height)).clamped(fit: fit, box: box)
    }

    /// A zoom key's step, about the box's centre: in (1) or out (-1) by half again, as the − + buttons, or back to fit (0).
    func stepped(_ by: Int, fit: CGSize, box: CGSize) -> ImageZoom {
        by == 0 ? ImageZoom() : zoomed(to: scale * (by > 0 ? 1.5 : 1 / 1.5), at: .zero, fit: fit, box: box)
    }

    /// Where a spot on the image (0…1 across and down) is in the box, from its top left.
    func place(_ spot: CGPoint, fit: CGSize, box: CGSize) -> CGPoint {
        CGPoint(x: box.width / 2 + offset.width + (spot.x - 0.5) * fit.width * scale,
                y: box.height / 2 + offset.height + (spot.y - 0.5) * fit.height * scale)
    }

    /// The spot on the image (0…1) at a point in the box, or nil off the image.
    func spot(at p: CGPoint, fit: CGSize, box: CGSize) -> CGPoint? {
        guard fit.width > 0, fit.height > 0 else { return nil }
        let x = (p.x - box.width / 2 - offset.width) / (fit.width * scale) + 0.5
        let y = (p.y - box.height / 2 - offset.height) / (fit.height * scale) + 0.5
        return (0...1).contains(x) && (0...1).contains(y) ? CGPoint(x: x, y: y) : nil
    }

    /// The zoom as a transform of a layer whose own drawing fits the media to `bounds` (a video's, from AVKit), about
    /// the layer's `anchor` (0…1, as CALayer's): its y goes up unless `flipped`, where the offset's goes down.
    func transform(bounds: CGRect, anchor: CGPoint, flipped: Bool) -> CGAffineTransform {
        let a = CGPoint(x: bounds.minX + anchor.x * bounds.width, y: bounds.minY + anchor.y * bounds.height)
        let c = CGPoint(x: bounds.midX, y: bounds.midY), s = scale
        let t = CGPoint(x: (1 - s) * (c.x - a.x) + offset.width, y: (1 - s) * (c.y - a.y) + (flipped ? offset.height : -offset.height))
        return CGAffineTransform(translationX: t.x, y: t.y).scaledBy(x: s, y: s)
    }
}

/// What a scroll over a file's media does.
enum ScrollUse: Equatable {
    case zoom, pan, pass

    /// Over an image or a video: ⌥ pans it (once zoomed in), ⌘ always zooms, and else a scroll zooms, unless the page
    /// it's on has scrolled it part-way away (the page scrolls on) or it's at fit and the scroll would zoom out, which
    /// it can't: then it scrolls the page down to what's under the media (its notes). Sideways pans once zoomed in.
    static func overMedia(dx: CGFloat, dy: CGFloat, modifiers: NSEvent.ModifierFlags, zoomedIn: Bool, pageScrolled: Bool) -> ScrollUse {
        if modifiers.contains(.option) { return zoomedIn ? .pan : .pass }
        if modifiers.contains(.command) { return .zoom }
        if pageScrolled { return .pass }
        if abs(dx) > abs(dy) { return zoomedIn ? .pan : .pass }
        return zoomedIn || dy > 0 ? .zoom : .pass
    }

    /// Over what scrolls itself (a PDF, a text, a page): ⌘ zooms, and a scroll scrolls it.
    static func overDocument(modifiers: NSEvent.ModifierFlags) -> ScrollUse { modifiers.contains(.command) ? .zoom : .pass }
}

/// One scroll gesture's use, decided at its first move and kept to its end, momentum and all, so a page's scroll never
/// runs on into a zoom, nor a zoom into the page: one that starts away from the media (the page sliding the media under
/// a still pointer as it scrolls) is the page's throughout. A wheel's clicks have no phases: one after a pause starts afresh.
struct ScrollLatch {
    private(set) var use: ScrollUse?
    private var last: TimeInterval = -.infinity

    static let pause: TimeInterval = 0.3

    /// What this event does, with the pointer `over` the media or not; `decide` is asked at the first move of a gesture
    /// that started over it. An event that doesn't move (a gesture's start or end) goes on, so what scrolls around the
    /// media sees its gestures begin and end.
    mutating func take(phase: NSEvent.Phase, momentum: NSEvent.Phase, moved: Bool, over: Bool, at time: TimeInterval,
                       decide: () -> ScrollUse) -> ScrollUse {
        if phase.contains(.began) || phase.contains(.mayBegin) || (phase.isEmpty && momentum.isEmpty && time - last > Self.pause) {
            use = over ? nil : .pass
        }
        last = time
        guard moved else { return .pass }
        if use == nil { use = momentum.isEmpty ? decide() : .pass }
        return use ?? .pass
    }

    /// For an event, as AppKit gives it.
    mutating func take(_ e: NSEvent, over: Bool, decide: () -> ScrollUse) -> ScrollUse {
        take(phase: e.phase, momentum: e.momentumPhase, moved: e.scrollingDeltaX != 0 || e.scrollingDeltaY != 0, over: over,
             at: e.timestamp, decide: decide)
    }
}

extension NSEvent {
    /// A scroll's move in points: a wheel's clicks as 12 each.
    var scrollPoints: CGSize {
        let k: CGFloat = hasPreciseScrollingDeltas ? 1 : 12
        return CGSize(width: scrollingDeltaX * k, height: scrollingDeltaY * k)
    }
}

extension NSView {
    /// Where an event is in this view, from its top left, flipped or not.
    func topLeft(_ event: NSEvent) -> CGPoint {
        let p = convert(event.locationInWindow, from: nil)
        return isFlipped ? p : CGPoint(x: p.x, y: bounds.height - p.y)
    }

    /// The event is over what shows of this view. A file's preview takes its page's height, 360 points at least, so in a
    /// short panel it runs on past the panel, cut off by the page's scroll view (MB-737): the part out of sight is the
    /// panel's below it, and a scroll or a press there isn't this view's (at 150%, an image's hidden part lay under the
    /// video in the panel below, and both took the scrolls over the video).
    func shows(_ event: NSEvent) -> Bool { visibleRect.contains(convert(event.locationInWindow, from: nil)) }

    /// The window's points in this view's (the app's zoom, AppZoom, makes them fewer or more).
    var pointsPerWindowPoint: CGFloat { abs(convert(NSSize(width: 1, height: 1), from: nil).width) }
}

/// The scrolls, pinches and presses over a view, from the app's queue before any view has them: SwiftUI has no scroll
/// gesture on the Mac, and AppKit's own views (AVKit's, PDFKit's) take them first. `handle` gets each one in the view's
/// window while it shows, and gives it back to go on, or nil having taken it.
final class MediaEvents {
    private var monitor: Any?

    /// Watches while `view` is in a window: call it from its viewDidMoveToWindow. Not a zoomed click's moved press or
    /// release (ZoomedClicks.isMoved): it's not where the pointer is, and may lie over another viewer.
    @MainActor func watch(_ view: NSView, _ mask: NSEvent.EventTypeMask, _ handle: @escaping (NSEvent) -> NSEvent?) {
        stop()
        guard view.window != nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: mask) { [weak view] event in
            guard let view, event.window === view.window, !view.isHiddenOrHasHiddenAncestor, !ZoomedClicks.isMoved(event)
            else { return event }
            return handle(event)
        }
    }

    func stop() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }

    deinit { stop() }
}

/// A viewer that View › Actual Size, Zoom In and Zoom Out zoom while the file has the focus.
@MainActor protocol ZoomsWithKeys: AnyObject {
    /// where it's drawn
    var zoomView: NSView { get }
    /// it's in the focused panel, or in no panels: the keys are its unless something in it or elsewhere takes them
    var keysHere: Bool { get }
    /// when it was last zoomed, scrolled or shown, to pick between two
    var used: TimeInterval { get }
    /// in (1), out (-1) or to fit (0)
    func zoomKey(_ by: Int)
}

/// The viewers on screen that zoom with the keys (MacActions' Actual Size, Zoom In and Zoom Out).
@MainActor enum MediaZoom {
    private static let viewers = NSHashTable<AnyObject>.weakObjects()

    static func add(_ viewer: ZoomsWithKeys) { viewers.add(viewer) }

    /// The zoom keys to the viewer in `window` with the focus: the one the first responder is in (a PDF's, a video's),
    /// else the focused panel's, the last used if there are two. False with none, so the app zooms.
    static func zoom(_ by: Int, in window: NSWindow?) -> Bool {
        guard let window else { return false }
        let shown = viewers.allObjects.compactMap { $0 as? ZoomsWithKeys }.filter { v in
            v.zoomView.window === window && !v.zoomView.isHiddenOrHasHiddenAncestor && !v.zoomView.visibleRect.isEmpty
        }
        let responder = window.firstResponder as? NSView
        guard let viewer = shown.first(where: { v in responder.map { $0.isDescendant(of: v.zoomView) } ?? false })
                ?? shown.filter(\.keysHere).max(by: { $0.used < $1.used }) else { return false }
        viewer.zoomKey(by)
        return true
    }
}
