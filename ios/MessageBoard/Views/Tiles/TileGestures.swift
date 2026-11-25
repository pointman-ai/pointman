import SwiftUI
import UIKit

// A tile's own touches (James, channel 12433 [12440]), on the iPad's tiles and the iPhone's stack: two fingers
// pinching in shrink it under them and close it, two moving together lift it onto another, and one held a moment
// then dragged opens a ring of what a new tile can show. One held still is left to what's under it: a post's menu,
// a terminal's selection, or on blank space the tile's own menu. What each motion means is TileGesture's and
// TileRing's (Panes/TouchTiles.swift); this is UIKit's side of it, so a scroll, a picture's zoom and typing stay
// where they are.

/// The pinch, the move and the ring as one UIKit recognizer: it begins as whichever TileGesture says once the fingers
/// have moved enough, and fails at once for what isn't the tiles' (a scroll, a zoomed picture's pinch, a text field).
/// A scroll view's own pan and pinch under the fingers wait for it to fail.
struct TileTouches: UIGestureRecognizerRepresentable {
    struct Event {
        var state: UIGestureRecognizer.State
        var gesture: TileGesture
        /// where the finger is (two: their middle), in `space`
        var at: CGPoint
        /// how far it's come: one finger from where it landed, two from where their middle was as the second landed
        var moved: CGSize
        /// a pinch's scale (TileGesture.scale)
        var scale: CGFloat

        /// where the ring goes: where the finger landed
        var start: CGPoint { CGPoint(x: at.x - moved.width, y: at.y - moved.height) }
    }

    let space: NamedCoordinateSpace
    /// which of the three this tile takes now (one tile can't close, nor move)
    let allows: (TileGesture) -> Bool
    /// a finger landed on it, whatever it turns out to be: a web page's or a video's own touch too, which SwiftUI's
    /// gestures round it never see (loupe, 12433 [12535]: such tiles never took the focus, so their bar never showed)
    var touched: () -> Void = {}
    let changed: (Event) -> Void

    final class Recognizer: UIGestureRecognizer {
        var allows: (TileGesture) -> Bool = { _ in false }
        var touched: () -> Void = {}
        private(set) var gesture: TileGesture?
        private(set) var moved: CGSize = .zero
        private(set) var scale: CGFloat = 1
        private var fingers: [UITouch] = []
        private var landed: TimeInterval = 0
        private var start: CGPoint = .zero
        private var spread0: CGFloat = 0

        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
            super.touchesBegan(touches, with: event)
            guard state == .possible else {
                for t in touches { ignore(t, for: event) }       // a third finger once it's begun: not its
                return
            }
            fingers += touches
            if fingers.count == touches.count { touched() }       // the first finger down
            switch fingers.count {
            case 1:
                guard !Self.typing(under: fingers[0]) else { return fail() }
                landed = fingers[0].timestamp
                start = fingers[0].location(in: view)
            case 2:
                guard allows(.pinch) || allows(.move), !Self.zoomedIn(under: fingers) else { return fail() }
                start = middle
                spread0 = spread
            default:
                fail()
            }
        }

        override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
            super.touchesMoved(touches, with: event)
            switch state {
            case .possible:
                let verdict = fingers.count == 1
                    ? TileGesture.one(held: fingers[0].timestamp - landed, moved: Self.distance(fingers[0].location(in: view), start))
                    : TileGesture.two(spread0: spread0, spread: spread, travel: Self.distance(middle, start))
                switch verdict {
                case .waiting: break
                case .fails: fail()
                case .begins(let g):
                    guard allows(g) else { return fail() }
                    gesture = g
                    measure()
                    state = .began
                }
            case .began, .changed:
                measure()
                state = .changed
            default:
                break
            }
        }

        override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
            super.touchesEnded(touches, with: event)
            finish(.ended)
        }

        override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
            super.touchesCancelled(touches, with: event)
            finish(.cancelled)                                   // a post's menu came up, a sheet over it
        }

        override func reset() {
            super.reset()
            fingers = []
            gesture = nil
            moved = .zero
            scale = 1
            spread0 = 0
        }

        /// A scroll view's pan and pinch under the fingers wait for this to fail: a hold and a drag is the ring, not a
        /// scroll, and two fingers are the tile's unless what's under them is zoomed in.
        override func shouldBeRequiredToFail(by other: UIGestureRecognizer) -> Bool {
            if let scroll = other.view as? UIScrollView,
               other === scroll.panGestureRecognizer || other === scroll.pinchGestureRecognizer { return true }
            return super.shouldBeRequiredToFail(by: other)
        }

        private func finish(_ end: UIGestureRecognizer.State) {
            switch state {
            case .possible: fail()                               // a tap, or let go before it was any of them
            case .began, .changed: state = end
            default: break
            }
        }

        private func fail() { state = .failed }

        private func measure() {
            let now = fingers.count == 2 ? middle : fingers[0].location(in: view)
            moved = CGSize(width: now.x - start.x, height: now.y - start.y)
            if fingers.count == 2 { scale = TileGesture.scale(spread0: spread0, spread: spread) }
        }

        private var middle: CGPoint {
            let a = fingers[0].location(in: view), b = fingers[1].location(in: view)
            return CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2)
        }

        private var spread: CGFloat { Self.distance(fingers[0].location(in: view), fingers[1].location(in: view)) }

        private static func distance(_ a: CGPoint, _ b: CGPoint) -> CGFloat { hypot(a.x - b.x, a.y - b.y) }

        /// In a text field or a text view you type in: holding and dragging there moves the cursor.
        private static func typing(under touch: UITouch) -> Bool {
            sequence(first: touch.view, next: { $0?.superview }).contains { v in
                v is UITextField || (v as? UITextView)?.isEditable == true
            }
        }

        /// What's under the fingers zooms itself (a picture, a session's terminal) and is zoomed in: a pinch zooms it
        /// out first, as Photos does, and only one at its fit closes the tile.
        private static func zoomedIn(under touches: [UITouch]) -> Bool {
            touches.contains { t in
                sequence(first: t.view, next: { $0?.superview }).contains { v in
                    guard let s = v as? UIScrollView, s.pinchGestureRecognizer != nil, s.maximumZoomScale > s.minimumZoomScale else { return false }
                    return s.zoomScale > s.minimumZoomScale + 0.01
                }
            }
        }
    }

    func makeUIGestureRecognizer(context: Context) -> Recognizer {
        let r = Recognizer()
        r.delaysTouchesEnded = false                             // a tap's end isn't held back while this waits
        r.allows = allows
        r.touched = touched
        return r
    }

    func updateUIGestureRecognizer(_ recognizer: Recognizer, context: Context) {
        recognizer.allows = allows
        recognizer.touched = touched
    }

    func handleUIGestureRecognizerAction(_ recognizer: Recognizer, context: Context) {
        guard let g = recognizer.gesture else { return }
        changed(Event(state: recognizer.state, gesture: g, at: context.converter.location(in: space),
                      moved: recognizer.moved, scale: recognizer.scale))
    }
}

/// What fingers are doing to the tiles now: a tile pinched, one lifted by two fingers, the ring open on one.
@MainActor
@Observable
final class TileHands {
    struct Pinch: Equatable {
        let panel: UUID
        var scale: CGFloat
        /// where the fingers met it, so it shrinks under them
        let anchor: UnitPoint
    }

    struct Lift: Equatable {
        let panel: UUID
        var by: CGSize
        var at: CGPoint
    }

    struct Ring: Equatable {
        let panel: UUID
        let center: CGPoint
        let items: [TileRing.Item]
        var lit: Int?
    }

    var pinch: Pinch?
    var lift: Lift?
    var ring: Ring?

    /// Whether the pinch in hand would close its tile if let go now.
    var closing: Bool { pinch.map { TileGesture.closes($0.scale) } ?? false }

    func scale(_ panel: UUID) -> CGFloat { pinch?.panel == panel ? pinch!.scale : 1 }
    func anchor(_ panel: UUID) -> UnitPoint { pinch?.panel == panel ? pinch!.anchor : .center }
    func offset(_ panel: UUID) -> CGSize { lift?.panel == panel ? lift!.by : .zero }

    /// One step of a pinch, a move or the ring on `panel` (at `frame`, in the event's space). `close`, `open` and
    /// `drop` do what a pinch, a slice or a move let go asks.
    func handle(_ e: TileTouches.Event, panel: UUID, frame: CGRect, items: () -> [TileRing.Item],
                close: () -> Void, open: (PanelContent) -> Void, drop: (CGPoint) -> Void) {
        let done = e.state == .ended || e.state == .cancelled || e.state == .failed
        switch e.gesture {
        case .pinch:
            if e.state == .began {
                let w = max(1, frame.width), h = max(1, frame.height)
                pinch = Pinch(panel: panel, scale: e.scale, anchor: UnitPoint(x: (e.at.x - frame.minX) / w, y: (e.at.y - frame.minY) / h))
            } else if !done {
                pinch?.scale = e.scale
            } else if e.state == .ended, TileGesture.closes(pinch?.scale ?? 1) {
                withAnimation(TilesView.spring) {
                    close()
                    pinch = nil
                }
            } else {
                withAnimation(TilesView.spring) { pinch = nil }   // not far enough: back as it was
            }
        case .move:
            if !done {
                lift = Lift(panel: panel, by: e.moved, at: e.at)
            } else {
                let at = lift?.at ?? e.at
                withAnimation(TilesView.spring) {
                    if e.state == .ended { drop(at) }
                    lift = nil
                }
            }
        case .ring:
            if e.state == .began {
                let all = items()
                guard !all.isEmpty else { return }
                withAnimation(.snappy(duration: 0.18)) { ring = Ring(panel: panel, center: e.start, items: all, lit: nil) }
            } else if let r = ring {
                let lit = TileRing.slice(dx: e.at.x - r.center.x, dy: e.at.y - r.center.y, count: r.items.count)
                if !done {
                    if lit != r.lit { ring?.lit = lit }
                } else {
                    withAnimation(.snappy(duration: 0.18)) { ring = nil }
                    if e.state == .ended, let lit {
                        withAnimation(TilesView.spring) { open(r.items[lit].content) }
                    }
                }
            }
        }
    }
}

extension View {
    /// A tile's own menu on a hold (`on`), with a small preview rather than the whole tile lifted.
    @ViewBuilder
    func tileMenu<Items: View, Preview: View>(_ on: Bool, @ViewBuilder items: () -> Items,
                                              @ViewBuilder preview: () -> Preview) -> some View {
        if on { contextMenu(menuItems: items, preview: preview) } else { self }
    }

    /// Light taps for the hands: the ring opening and each slice lit, a pinch passing where it closes, a tile lifted.
    func tileHaptics(_ hands: TileHands) -> some View {
        self
            .sensoryFeedback(.impact(weight: .light), trigger: hands.ring?.panel) { _, new in new != nil }
            .sensoryFeedback(.selection, trigger: hands.ring?.lit) { _, new in new != nil }
            .sensoryFeedback(.impact(weight: .light), trigger: hands.closing)
            .sensoryFeedback(.impact(weight: .medium), trigger: hands.lift?.panel) { _, new in new != nil }
    }
}

/// The ring: a slice for each kind round where the finger landed, the one it points to lit; the hub in the middle
/// is "nothing".
struct TileRingView: View {
    let items: [TileRing.Item]
    let lit: Int?

    var body: some View {
        let outer = TileRing.radius, inner = TileRing.hub
        ZStack {
            ForEach(Array(items.enumerated()), id: \.element.id) { i, item in
                let on = i == lit
                let slice = RingSlice(index: i, count: items.count, inner: inner, outer: outer)
                slice.fill(on ? AnyShapeStyle(Tone.working) : AnyShapeStyle(.regularMaterial))
                slice.stroke(Color.primary.opacity(0.14), lineWidth: 1)
                let a = TileRing.angle(i, of: items.count), mid = (outer + inner) / 2 + 2
                VStack(spacing: 2) {
                    Image(systemName: item.symbol).font(.body.weight(.semibold))
                    Text(item.title).font(.caption2.weight(.semibold)).lineLimit(1).minimumScaleFactor(0.8)
                }
                .foregroundStyle(on ? Tone.ink : .primary)
                .frame(width: 64)
                .offset(x: cos(a) * mid, y: sin(a) * mid)
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(on ? .isSelected : [])
                .accessibilityIdentifier("tile-ring-\(item.id)")
            }
            Circle().fill(.regularMaterial).frame(width: 2 * inner - 6, height: 2 * inner - 6)
                .overlay { Image(systemName: "xmark").font(.caption.weight(.bold)).foregroundStyle(.secondary) }
        }
        .frame(width: 2 * outer, height: 2 * outer)
        .compositingGroup()
        .shadow(color: .black.opacity(0.25), radius: 16, y: 6)
        .scaleEffect(lit == nil ? 1 : 1.02)
        .animation(.snappy(duration: 0.12), value: lit)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tile-ring")
    }
}

/// One slice of the ring: from the hub out to its edge, its share of the way round, centred on TileRing.angle.
private struct RingSlice: Shape {
    let index: Int
    let count: Int
    let inner: CGFloat
    let outer: CGFloat

    func path(in rect: CGRect) -> Path {
        let c = CGPoint(x: rect.midX, y: rect.midY)
        let half = Double.pi / Double(max(1, count)), mid = TileRing.angle(index, of: count)
        let gap = 0.025                                          // a hair between slices
        let from = mid - half + gap, to = mid + half - gap
        func at(_ a: Double, _ r: CGFloat) -> CGPoint { CGPoint(x: c.x + cos(a) * r, y: c.y + sin(a) * r) }
        let steps = 24
        var p = Path()
        p.move(to: at(from, inner))
        for s in 0...steps { p.addLine(to: at(from + (to - from) * Double(s) / Double(steps), outer)) }
        for s in (0...steps).reversed() { p.addLine(to: at(from + (to - from) * Double(s) / Double(steps), inner)) }
        p.closeSubpath()
        return p
    }
}
