import SwiftUI
import UIKit

// The iPhone's panes (MB-342; docs/dev/panes.md, "Layouts"), and an iPad window too narrow for tiles: the
// Board (the app's tabs) and the front tab's panes as pages (James, channel 7235 [7239], [7392]; the rules
// are in CardDeck.swift). The pill strip on top and the tab bar at the bottom stay put; only what's between
// them moves, edge to edge with the finger, and the lit pill glides along with it. A swipe in from the right
// edge brings the next pane, one in from the left edge the one before, the Board from the first pane. Only
// the screen's edges, so swipes on what a pane shows (code blocks, terminals) stay its own, and the left edge
// stays iOS's back swipe while a pane has a screen pushed. A tab tapped goes back to the Board on that tab. A
// pane an agent opens waits behind a dot on its pill unless you're in that agent's channel, where it comes up
// at once.

/// The panes' motion, shared by the strip and each tab's deck: the move under a finger or settling, the
/// stretch past the last pane, and the swipes and taps that make them. `tiles.stackShown` and
/// `tiles.focused` say which card is in front; this only moves to it.
@MainActor
@Observable
final class PaneCards {
    /// the content moving: under a finger, or settling where it was let go
    private(set) var move: CardDeck.Move?
    /// how far the last pane is pulled past its end, in points
    private(set) var stretched: CGFloat = 0
    /// a card change a swipe made: a light tap
    private(set) var moved = 0

    /// which move is the latest: a settle that ends after another move began leaves that one be
    @ObservationIgnored private var moves = 0
    /// the card the move in hand settles on
    @ObservationIgnored private var settling: CardDeck.Card?
    /// the swipe under a finger now, and the card it brings (nil: past the last pane, stretching)
    @ObservationIgnored private var swiping: (edge: CardDeck.Edge, to: CardDeck.Card?)?
    /// the next change of card is a tab tapped while a pane was in front: straight there, nothing moves
    @ObservationIgnored private var jumping = false

    static var settle: Animation { .spring(duration: 0.3, bounce: 0.05) }

    /// Whether a swipe in from `edge` is the cards' (else the touch is left to the rest: the tabs' or a
    /// pane's back swipe).
    func begins(_ edge: CardDeck.Edge, tiles: TouchTiles) -> Bool {
        guard CardDeck.swipe(edge, from: tiles.front, in: tiles.cards, pushed: tiles.pushed) != nil else { return false }
        return tiles.front != .board || tiles.hasPanes
    }

    func swiped(_ edge: CardDeck.Edge, _ e: EdgeSwipe.Event, width: CGFloat, tiles: TouchTiles) {
        let along = edge == .right ? -e.translation : e.translation           // in from the edge
        let speed = edge == .right ? -e.velocity : e.velocity
        if e.state == .began {
            guard let swipe = CardDeck.swipe(edge, from: tiles.front, in: tiles.cards, pushed: tiles.pushed) else { return }
            switch swipe {
            case .to(let card):
                swiping = (edge, card)
                moves += 1
                move = CardDeck.Move(from: tiles.front, to: card, in: tiles.cards)
            case .stretch:
                swiping = (edge, nil)
            }
        }
        guard let now = swiping, now.edge == edge else { return }
        switch e.state {
        case .began, .changed:
            if now.to != nil { move?.p = CardDeck.Move.at(along / width) }
            else { stretched = CardDeck.stretch(along, limit: width * 0.2) }
        case .ended, .cancelled, .failed:
            swiping = nil
            guard let to = now.to, let m = move else {
                withAnimation(Self.settle) { stretched = 0 }
                return
            }
            let goes = e.state == .ended && CardDeck.commits(progress: along / width, velocity: speed)
            settle(on: goes ? to : m.from)
            if goes {
                moved += 1
                show(to, tiles: tiles)                       // follow(from:to:) sees this move and leaves it be
            }
        default:
            break
        }
    }

    /// The move in hand goes the rest of the way to `card`, then the other card goes.
    private func settle(on card: CardDeck.Card) {
        let this = moves
        settling = card
        let p: CGFloat = card == move?.to ? 1 : 0
        withAnimation(Self.settle) { move?.p = p } completion: { [weak self] in
            if self?.moves == this { self?.move = nil }
        }
    }

    /// The card in front changed somewhere else (a pill, New pane, an agent's pane coming up, a pane closed, a
    /// tab tapped): the content moves there as a swipe would have, unless a swipe just did.
    func follow(from old: CardDeck.Card, to new: CardDeck.Card, in cards: [CardDeck.Card]) {
        if swiping == nil, move != nil, settling == new { return }
        swiping = nil
        stretched = 0
        moves += 1
        guard !jumping, let m = CardDeck.Move(from: old, to: new, in: cards) else {   // a closed pane just goes
            jumping = false
            move = nil
            return
        }
        var quiet = Transaction()
        quiet.disablesAnimations = true
        withTransaction(quiet) { move = m }                // where it starts, drawn first
        let this = moves
        DispatchQueue.main.async { [weak self] in if self?.moves == this { self?.settle(on: new) } }
    }

    /// A tab tapped while a pane is in front: that tab's Board, at once.
    func jump() { jumping = true }

    /// Next or previous, as a swipe in from that edge would (VoiceOver's actions).
    func step(_ edge: CardDeck.Edge, tiles: TouchTiles) {
        guard case .to(let card)? = CardDeck.swipe(edge, from: tiles.front, in: tiles.cards, pushed: false) else { return }
        moved += 1
        show(card, tiles: tiles)
    }

    func show(_ card: CardDeck.Card, tiles: TouchTiles) {
        Perf.switched("pane", card == .board ? "board" : "a pane")
        switch card {
        case .board:
            tiles.stackShown = false
        case .pane(let id):
            tiles.focus(id)
            tiles.stackShown = true
        }
    }
}

extension TouchTiles {
    /// the Board, then the panes in reading order
    var cards: [CardDeck.Card] { CardDeck.cards(order.map(\.id)) }
    /// the card in front
    var front: CardDeck.Card { CardDeck.front(stackShown: stackShown, focused: focused) }
    /// the pane in front has a screen pushed, whose back swipe the left edge is
    var pushed: Bool {
        if case .pane(let id) = front { return !(paths[id] ?? []).isEmpty }
        return false
    }
    /// there's a pane with something in it: the strip shows, and the right edge brings it in from the Board
    var hasPanes: Bool { order.contains { $0.content != nil } }
}

/// One tab's content and, while it's the tab in front, the panes beside it: the area between the strip
/// and the tab bar, which pages under the finger.
struct PaneDeck<Board: View>: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @Environment(PaneCards.self) private var motion
    let tab: Tab
    private let board: Board
    @State private var size = CGSize(width: 400, height: 800)
    /// the pane in front pinched, or holding the ring (TileGestures.swift)
    @State private var hands = TileHands()
    /// the panes that have been in front, the latest last: the last few stay drawn while they're behind (`drawn`)
    @State private var visited: [UUID] = []
    private var width: CGFloat { size.width }

    init(tab: Tab, @ViewBuilder board: () -> Board) {
        self.tab = tab
        self.board = board()
    }

    /// the tab in front: only its deck shows panes, moves or swipes
    private var current: Bool { model.tab == tab }
    private var front: CardDeck.Card { current ? tiles.front : .board }
    private var move: CardDeck.Move? { current ? motion.move : nil }

    var body: some View {
        ZStack {
            if current && motion.stretched > 0 { SkyBackground().ignoresSafeArea() }   // behind the last pane's stretch
            board
                .environment(\.underCards, offset(.board) == nil)
                .page(offset(.board), width: width)
            if current {
                ForEach(drawn, id: \.self) { id in
                    if let panel = tiles.tree.panel(id) {
                        StackedPane(panel: panel, hands: hands, size: size)
                            .environment(\.underCards, offset(.pane(id)) == nil)
                            .scaleEffect(hands.scale(id), anchor: hands.anchor(id))
                            .opacity(hands.pinch?.panel == id ? 0.35 + 0.65 * hands.scale(id) : 1)
                            .accessibilityAction(.escape) { motion.show(.board, tiles: tiles) }
                            .page(offset(.pane(id)), width: width)
                            .transition(.identity)
                    }
                }
                if let ring = hands.ring {
                    TileRingView(items: ring.items, lit: ring.lit)
                        .position(ring.center)
                        .allowsHitTesting(false)
                        .transition(.scale(scale: 0.6).combined(with: .opacity))
                }
            }
        }
        .coordinateSpace(.named(PaneDeckSpace.name))
        .tileHaptics(hands)
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size = CGSize(width: max($0.width, 1), height: max($0.height, 1)) }
        // under the strip: a safe-area inset would leave the navigation bars' buttons behind it
        .padding(.top, tiles.hasPanes ? PaneStrip.height : 0)
        .onChange(of: shown, initial: true) { _, now in visited = PaneKeeping.visit(now, after: visited) }
        .gesture(EdgeSwipe(edge: .right, begins: { current && motion.begins(.right, tiles: tiles) },
                           changed: { motion.swiped(.right, $0, width: width, tiles: tiles) }))
        .gesture(EdgeSwipe(edge: .left, begins: { current && motion.begins(.left, tiles: tiles) },
                           changed: { motion.swiped(.left, $0, width: width, tiles: tiles) }))
    }

    /// the panes on screen: the one in front, or the two a move is between
    private var shown: [UUID] {
        (move.map { [$0.from, $0.to] } ?? [front]).compactMap {
            if case .pane(let id) = $0 { id } else { nil }
        }
    }

    /// The panes drawn: those on screen, and the last 3 that have been, of the kinds that cost the most to build again
    /// and little to keep (a channel's posts, a list, a task), so a pill tapped shows its pane in the next frame,
    /// as it was left, instead of building it from nothing (about 200 ms on the closed Duo; MB-1164). Behind,
    /// they're hidden, untouchable and `underCards`, so they don't load or mark anything read. A pane that plays or
    /// streams (a video, a page, a terminal) still goes when it's left, as before; a call's stays, so joining one opens
    /// it with nothing brought to the front (VOICE-62).
    private var drawn: [UUID] { PaneKeeping.drawn(tiles.order, shown: shown, visited: visited) }
}

/// Which of a tab's panes the closed screen keeps drawn (PaneDeck.drawn).
enum PaneKeeping {
    /// how many panes that have been in front stay drawn: a strip of 10 doesn't hold 10 channels
    static let keep = 3

    /// in reading order: those on screen, and the last `keep` that have been on screen of a kind that's `kept`
    static func drawn(_ order: [Panel], shown: [UUID], visited: [UUID]) -> [UUID] {
        let kinds = Dictionary(order.map { ($0.id, $0.content?.kind) }, uniquingKeysWith: { a, _ in a })
        let recent = Set(visited.filter { kinds[$0].map(kept) ?? false }.suffix(keep))
        return order.compactMap { p in shown.contains(p.id) || recent.contains(p.id) || p.content?.call != nil ? p.id : nil }
    }

    /// `visited` with the panes now on screen moved to its end, the latest last; at most 20 kept
    static func visit(_ shown: [UUID], after visited: [UUID]) -> [UUID] {
        Array((visited.filter { !shown.contains($0) } + shown).suffix(20))
    }

    static func kept(_ kind: PanelKind?) -> Bool {
        switch kind {
        case .channel?, .inbox?, .project?, .item?, .profile?, .attachments?, .extensions?: true
        default: false
        }
    }
}

extension PaneDeck {
    /// Where a card is now, as a share of the width across; nil for one that's not on screen.
    private func offset(_ card: CardDeck.Card) -> CGFloat? {
        if let move { return move.offset(card) }
        guard card == front else { return nil }
        return current ? -motion.stretched / width : 0
    }
}

extension EnvironmentValues {
    /// the Board's tabs are behind a pane, unseen: what's in them is off screen (ThreadView doesn't load or
    /// mark itself read)
    @Entry var underCards = false
}

private extension View {
    /// A page where it is now (`offset`, a share of `width`). Off screen (nil) it's kept but not seen,
    /// touched or read out.
    func page(_ offset: CGFloat?, width: CGFloat) -> some View {
        self
            .offset(x: (offset ?? 0) * width)
            .opacity(offset == nil ? 0 : 1)
            .allowsHitTesting(offset != nil)
            .accessibilityHidden(offset == nil)
    }
}

/// The deck's own space: where the ring goes and a pinch's fingers are.
enum PaneDeckSpace {
    static let name = "pane-deck"
}

/// One pane: what it shows, in a stack of its own (the files and profiles it opens). Two fingers pinching in close
/// it, and a hold and a drag opens the ring of what a new pane can show, as on the iPad's tiles (James, 12433
/// [12440]); there's nowhere to move it to.
private struct StackedPane: View {
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    let hands: TileHands
    /// the deck's, which it fills
    let size: CGSize

    var body: some View {
        NavigationStack(path: path) {
            TileContent(panel: panel)
                .gesture(TileTouches(space: .named(PaneDeckSpace.name), allows: allows) { e in
                    hands.handle(e, panel: panel.id, frame: CGRect(origin: .zero, size: size),
                                 items: { TileRing.items(kinds: TileChooser.kinds.filter { $0 != .channel }, menu: ExtensionPanes.menu) },
                                 close: { tiles.close(panel.id) },
                                 open: { tiles.open($0, beside: panel.id) },
                                 drop: { _ in })
                })
                // a workflow's instructions on top (FLOW-4), under the pane's bar
                .paneInstructions(panel) { [tiles, id = panel.id] in
                    if let c = tiles.tree.panel(id)?.content { tiles.set(id, content: c.withoutInstructions) }
                }
                .navigationDestination(for: Route.self) { RouteView(route: $0) }
        }
        .background { SkyBackground().ignoresSafeArea() }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pane-stack")
    }

    private var path: Binding<[Route]> {
        Binding(get: { tiles.paths[panel.id] ?? [] }, set: { tiles.paths[panel.id] = $0 })
    }

    /// the last pane stays, as in the strip's menu
    private func allows(_ g: TileGesture) -> Bool {
        switch g {
        case .pinch: !tiles.isSingle
        case .move: false
        case .ring: true
        }
    }
}

/// The pills on top, on every page: the Board first (as the tab you're on), then each pane in reading
/// order, a dot on those an agent opened that you haven't seen. The lit one glides from pill to pill with
/// the content under it, and a tap on one goes there. VoiceOver's Next and Previous pane are on the lit one.
struct PaneStrip: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @Environment(PaneCards.self) private var motion
    /// where each pill is in the row
    @State private var frames: [CardDeck.Card: CGRect] = [:]

    var body: some View {
        HStack(spacing: 0) {
            ScrollViewReader { reader in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: Space.xs) {
                        pill(.board, number: 0)
                        ForEach(Array(tiles.order.enumerated()), id: \.element.id) { i, p in
                            pill(.pane(p.id), number: i + 1)
                        }
                    }
                    .background(alignment: .topLeading) { lit }
                    .coordinateSpace(.named(Self.space))
                    .padding(.vertical, Space.xs)
                    .padding(.horizontal, Space.s)
                }
                .onChange(of: tiles.front, initial: true) { _, card in
                    withAnimation(PaneCards.settle) { reader.scrollTo(card, anchor: .center) }
                }
            }
            Menu {
                if case .pane(let id) = tiles.front {
                    Button(role: .destructive) { withAnimation(TilesView.spring) { tiles.close(id) } } label: {
                        Label("Close This Pane", systemImage: "xmark")
                    }
                    .disabled(tiles.isSingle)
                }
                if tiles.canReopen {
                    Button { tiles.reopen() } label: { Label("Reopen Closed Pane", systemImage: "arrow.uturn.backward") }
                }
                if tiles.front == .board && !tiles.canReopen {
                    Text("Swipe in from the right edge for your panes")
                }
            } label: {
                Image(systemName: "ellipsis.circle").frame(width: 44, height: 40)
            }
            .accessibilityLabel("Pane actions")
            .padding(.trailing, Space.xs)
        }
        .frame(height: Self.height)
        .background(.bar)                                    // up behind the status bar too
        .overlay(alignment: .bottom) { Divider() }
    }

    /// how tall the strip is: each tab's pages start under it
    static let height: CGFloat = 44
    private static let space = "pane-pills"

    /// The lit pill: on the card in front, or between the two the content is moving between.
    private var lit: some View {
        let frame = litFrame
        return Capsule().fill(Tone.working)
            .frame(width: frame.width, height: frame.height)
            .offset(x: frame.minX, y: frame.minY)
            .opacity(frame == .zero ? 0 : 1)
    }

    private var litFrame: CGRect {
        if let move = motion.move, let a = frames[move.from], let b = frames[move.to] {
            return CardDeck.glide(a, b, move.p)
        }
        return frames[tiles.front] ?? .zero
    }

    /// The card the lit pill is nearest: the one its text is lit for.
    private var nearest: CardDeck.Card {
        if let move = motion.move { return move.p > 0.5 ? move.to : move.from }
        return tiles.front
    }

    private func pill(_ card: CardDeck.Card, number: Int) -> some View {
        let on = card == nearest
        let panel: Panel? = if case .pane(let id) = card { tiles.tree.panel(id) } else { nil }
        let title = panel.map { TileTitles.title($0.content, model: model) } ?? model.tab.name   // the Board's pill: its tab, as the tab bar says
        let symbol = panel.map { $0.content?.symbol ?? "plus.square.dashed" } ?? model.tab.symbol
        let waiting = panel.flatMap { tiles.waiting[$0.id] }
        return Button {
            motion.show(card, tiles: tiles)
        } label: {
            HStack(spacing: 5) {
                Image(systemName: symbol)
                Text(title).lineLimit(1).frame(maxWidth: 120)
            }
            .font(.footnote.weight(.medium))
            .foregroundStyle(on ? Tone.ink : .secondary)
            .padding(.horizontal, Space.s).frame(minWidth: 36, minHeight: 32)
            .background { if !on { Capsule().fill(Color.primary.opacity(0.06)) } }
            .overlay(alignment: .topTrailing) {
                if waiting != nil {
                    Circle().fill(Tone.new).frame(width: 9, height: 9).offset(x: 2, y: -2)
                        .transition(.scale.combined(with: .opacity))
                }
            }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .contextMenu {                          // what the pane names: who opened it, its machine, its channel (MB-660)
            let named = (waiting.map { [RefTarget.member($0)] } ?? []) + TileTitles.refs(panel?.content, model: model)
            if !named.isEmpty { RefMenuItems(named) }
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Self.space)) } action: { frames[card] = $0 }
        .id(card)
        .accessibilityLabel(card == .board ? "Board, \(title)"
                            : "Pane \(number): \(title)" + (waiting.map { ", opened by @\($0)" } ?? ""))
        .accessibilityAddTraits(card == tiles.front ? .isSelected : [])
        .accessibilityActions {
            if card == tiles.front {
                Button("Next pane") { motion.step(.right, tiles: tiles) }
                Button("Previous pane") { motion.step(.left, tiles: tiles) }
            }
        }
        .accessibilityIdentifier("pane-chip-\(number)")
    }
}

/// A swipe in from one edge of the screen: UIKit's screen-edge pan, so it starts only at the bezel and never
/// takes a tap or a scroll from what's on a page. A scroll view's own pan waits for it to fail, so one
/// started at the edge (a code block, a terminal) is the swipe's.
struct EdgeSwipe: UIGestureRecognizerRepresentable {
    struct Event {
        var state: UIGestureRecognizer.State
        /// across since it began, and how fast (points a second), rightwards positive
        var translation: CGFloat
        var velocity: CGFloat
    }

    let edge: CardDeck.Edge
    /// asked as a touch starts: false leaves it to the rest (the tabs' or a pane's back swipe)
    let begins: () -> Bool
    let changed: (Event) -> Void

    /// The recognizer decides for itself, not through a delegate: SwiftUI keeps the delegate for its own.
    final class Recognizer: UIScreenEdgePanGestureRecognizer {
        var begins: () -> Bool = { false }

        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
            guard begins() else {
                state = .failed                              // at once, so nothing waits on it
                return
            }
            super.touchesBegan(touches, with: event)
        }

        override func shouldBeRequiredToFail(by other: UIGestureRecognizer) -> Bool {
            if other is UIPanGestureRecognizer && other.view is UIScrollView { return true }
            return super.shouldBeRequiredToFail(by: other)
        }
    }

    func makeUIGestureRecognizer(context: Context) -> Recognizer {
        let recognizer = Recognizer()
        recognizer.edges = edge == .right ? .right : .left
        recognizer.begins = begins
        return recognizer
    }

    func updateUIGestureRecognizer(_ recognizer: Recognizer, context: Context) {
        recognizer.begins = begins
    }

    func handleUIGestureRecognizerAction(_ recognizer: Recognizer, context: Context) {
        changed(Event(state: recognizer.state,
                      translation: context.converter.localTranslation?.x ?? 0,
                      velocity: context.converter.localVelocity?.x ?? 0))
    }
}
