import SwiftUI
import UIKit

// The iPhone's panes (MB-342; docs/dev/panes.md, "Layouts"), and an iPad window too narrow for tiles: the
// Board (the app's tabs) and the front tab's panes as cards (James, thread 7235 [7239]; the rules are in
// CardDeck.swift). A swipe in from the right edge pulls the next pane in over the card in front, one
// in from the left edge goes back a card, to the Board from the first pane. Only the screen's edges, so
// swipes on what a pane shows (code blocks, terminals) stay its own, and the left edge stays iOS's back
// swipe while a pane has a screen pushed. Each pane's strip says which one it is and jumps straight to
// another. A pane an agent opens waits behind a badge (on the Panes button and its place in the strip)
// unless you're in that agent's thread, where it comes up at once.

struct PaneStackView<Board: View>: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    private let board: Board

    /// a card moving: under a finger, or settling where it was let go
    @State private var move: CardDeck.Move?
    /// which move is the latest: a settle that ends after another move began leaves that one be
    @State private var moves = 0
    /// the card the move in hand settles in front
    @State private var settling: CardDeck.Card?
    /// the swipe under a finger now, and the card it brings in front (nil: past the last pane, stretching)
    @State private var swiping: (edge: CardDeck.Edge, to: CardDeck.Card?)?
    /// how far the last pane is pulled past its end, in points
    @State private var stretched: CGFloat = 0
    @State private var width: CGFloat = 400
    /// a card change a swipe made: a light tap
    @State private var moved = 0

    static var settle: Animation { .spring(duration: 0.32, bounce: 0.08) }

    init(@ViewBuilder board: () -> Board) {
        self.board = board()
    }

    private var cards: [CardDeck.Card] { CardDeck.cards(tiles.order.map(\.id)) }
    private var front: CardDeck.Card { CardDeck.front(stackShown: tiles.stackShown, focused: tiles.focused) }

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()                     // the table under the cards, round a smaller one
            board
                .environment(\.underCards, look(.board) == nil)
                .card(look(.board), width: width)
            ForEach(shown, id: \.self) { id in
                if let panel = tiles.tree.panel(id) {
                    StackedPane(panel: panel, step: step)
                        .accessibilityAction(.escape) { show(.board) }
                        .card(look(.pane(id)), width: width)
                        .zIndex(Double(cards.firstIndex(of: .pane(id)) ?? 1))
                        .transition(.identity)
                }
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = max($0, 1) }
        .gesture(EdgeSwipe(edge: .right, begins: { begins(.right) }, changed: { swiped(.right, $0) }))
        .gesture(EdgeSwipe(edge: .left, begins: { begins(.left) }, changed: { swiped(.left, $0) }))
        .onChange(of: front) { old, new in follow(from: old, to: new) }
        .sensoryFeedback(.impact(weight: .light), trigger: moved)
    }

    /// the panes on screen: the one in front, or the two a move is between
    private var shown: [UUID] {
        (move.map { [$0.under, $0.top] } ?? [front]).compactMap {
            if case .pane(let id) = $0 { id } else { nil }
        }
    }

    /// How a card looks now; nil for one that's off the deck (the Board stays, unseen, under the panes).
    private func look(_ card: CardDeck.Card) -> CardDeck.Look? {
        if let move {
            if card == move.top { return CardDeck.top(move.t) }
            if card == move.under { return CardDeck.under(move.t) }
            return nil
        }
        return card == front ? CardDeck.Look(offset: -stretched / width) : nil
    }

    /// Whether the pane in front has a screen pushed, whose back swipe the left edge is.
    private var pushed: Bool {
        if case .pane(let id) = front { return !(tiles.paths[id] ?? []).isEmpty }
        return false
    }

    /// From the Board, only while there are panes to show (as the Panes button).
    private var hasPanes: Bool {
        model.paneLayout != nil || tiles.order.contains { $0.content != nil }
    }

    private func begins(_ edge: CardDeck.Edge) -> Bool {
        guard CardDeck.swipe(edge, from: front, in: cards, pushed: pushed) != nil else { return false }
        return front != .board || hasPanes
    }

    // MARK: swipes

    private func swiped(_ edge: CardDeck.Edge, _ e: EdgeSwipe.Event) {
        let along = edge == .right ? -e.translation : e.translation           // in from the edge
        let speed = edge == .right ? -e.velocity : e.velocity
        if e.state == .began {
            guard let swipe = CardDeck.swipe(edge, from: front, in: cards, pushed: pushed) else { return }
            switch swipe {
            case .to(let card):
                swiping = (edge, card)
                moves += 1
                move = CardDeck.Move(from: front, to: card, in: cards)
            case .stretch:
                swiping = (edge, nil)
            }
        }
        guard let now = swiping, now.edge == edge else { return }
        switch e.state {
        case .began, .changed:
            if let to = now.to { move?.t = move?.at(along / width, to: to) ?? 0 }
            else { stretched = CardDeck.stretch(along, limit: width * 0.2) }
        case .ended, .cancelled, .failed:
            swiping = nil
            guard let to = now.to, let m = move else {
                withAnimation(Self.settle) { stretched = 0 }
                return
            }
            let goes = e.state == .ended && CardDeck.commits(progress: along / width, velocity: speed)
            let lands = goes ? to : (m.top == to ? m.under : m.top)
            settle(to: lands)
            if goes {
                moved += 1
                show(to)                                     // follow(from:to:) sees this move and leaves it be
            }
        default:
            break
        }
    }

    /// The move in hand goes the rest of the way to `card` in front, then the other card goes.
    private func settle(to card: CardDeck.Card) {
        let this = moves
        settling = card
        withAnimation(Self.settle) { move?.t = move?.end(card) ?? 1 } completion: {
            if moves == this { move = nil }
        }
    }

    /// The card in front changed somewhere else (a chip in the strip, the Panes button, New pane, an agent's
    /// pane coming up, a pane closed): it moves there as a swipe would have, unless a swipe just did.
    private func follow(from old: CardDeck.Card, to new: CardDeck.Card) {
        if swiping == nil, move != nil, settling == new { return }
        swiping = nil
        stretched = 0
        moves += 1
        guard let m = CardDeck.Move(from: old, to: new, in: cards) else {   // a closed pane's card just goes
            move = nil
            return
        }
        var quiet = Transaction()
        quiet.disablesAnimations = true
        withTransaction(quiet) { move = m }                // where it starts, drawn first
        let this = moves
        DispatchQueue.main.async { if moves == this { settle(to: new) } }
    }

    /// Next or previous, as a swipe in from that edge would (VoiceOver's actions).
    private func step(_ edge: CardDeck.Edge) {
        guard case .to(let card)? = CardDeck.swipe(edge, from: front, in: cards, pushed: false) else { return }
        moved += 1
        show(card)
    }

    private func show(_ card: CardDeck.Card) {
        switch card {
        case .board:
            tiles.stackShown = false
        case .pane(let id):
            tiles.focus(id)
            tiles.stackShown = true
        }
    }
}

extension EnvironmentValues {
    /// the Board's tabs are under a pane's card, unseen: what's in them is off screen (ThreadView doesn't
    /// load or mark itself read)
    @Entry var underCards = false
}

private extension View {
    /// A card as it looks now (`look`): across by a share of `width`, smaller and darker. Off the deck (nil)
    /// it's kept but not seen, touched or read out.
    func card(_ look: CardDeck.Look?, width: CGFloat) -> some View {
        let l = look ?? CardDeck.Look()
        return self
            .overlay { Color.black.opacity(l.dim).ignoresSafeArea().allowsHitTesting(false) }
            .scaleEffect(l.scale)
            .offset(x: l.offset * width)
            .opacity(look == nil ? 0 : 1)
            .allowsHitTesting(look != nil && l.dim == 0)
            .accessibilityHidden(look == nil || l.dim > 0)
    }
}

/// One pane as a card: its strip on top, then what it shows, in a stack of its own (the files and
/// profiles it opens).
private struct StackedPane: View {
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    let step: (CardDeck.Edge) -> Void

    var body: some View {
        VStack(spacing: 0) {
            PaneStrip(pane: panel.id, step: step)
            NavigationStack(path: path) {
                TileContent(panel: panel)
                    .navigationDestination(for: Route.self) { RouteView(route: $0) }
            }
        }
        .background { SkyBackground().ignoresSafeArea() }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)                    // VoiceOver stays on it, not the tabs under it
        .accessibilityIdentifier("pane-stack")
    }

    private var path: Binding<[Route]> {
        Binding(get: { tiles.paths[panel.id] ?? [] }, set: { tiles.paths[panel.id] = $0 })
    }
}

/// Which pane this card is: a chip per pane in reading order, this one lit, a dot on those an agent opened
/// that you haven't seen. Tap one to go straight to it; the chevron goes back to the Board. VoiceOver's
/// Next and Previous pane are on the lit one.
private struct PaneStrip: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    let pane: UUID
    let step: (CardDeck.Edge) -> Void

    var body: some View {
        HStack(spacing: Space.s) {
            Button { tiles.stackShown = false } label: {
                Image(systemName: "chevron.backward").font(.body.weight(.semibold)).frame(width: 44, height: 44)
            }
            .accessibilityLabel("Back to the Board")
            .accessibilityIdentifier("pane-stack-close")
            ScrollViewReader { reader in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: Space.xs) {
                        ForEach(Array(tiles.order.enumerated()), id: \.element.id) { i, p in
                            chip(p, number: i + 1).id(p.id)
                        }
                    }
                    .padding(.vertical, Space.xs)
                }
                .onAppear { reader.scrollTo(pane, anchor: .center) }
            }
            Menu {
                if let p = tiles.tree.panel(pane) {
                    Button(role: .destructive) { withAnimation(TilesView.spring) { tiles.close(p.id) } } label: {
                        Label("Close This Pane", systemImage: "xmark")
                    }
                    .disabled(tiles.isSingle)
                }
                if tiles.canReopen {
                    Button { tiles.reopen() } label: { Label("Reopen Closed Pane", systemImage: "arrow.uturn.backward") }
                }
            } label: {
                Image(systemName: "ellipsis.circle").frame(width: 44, height: 44)
            }
            .accessibilityLabel("Pane actions")
        }
        .padding(.horizontal, Space.s)
        .background(.bar)
        .overlay(alignment: .bottom) { Divider() }
    }

    private func chip(_ p: Panel, number: Int) -> some View {
        let on = p.id == pane
        return Button {
            tiles.focus(p.id)
        } label: {
            HStack(spacing: 5) {
                Image(systemName: p.content?.kind.symbol ?? "plus.square.dashed")
                if on { Text(TileTitles.title(p.content, model: model)).lineLimit(1).frame(maxWidth: 160) }
            }
            .font(.footnote.weight(on ? .semibold : .regular))
            .foregroundStyle(on ? Tone.ink : .secondary)
            .padding(.horizontal, Space.s).frame(minWidth: 36, minHeight: 32)
            .background(Capsule().fill(on ? Tone.working : Color.primary.opacity(0.06)))
            .overlay(alignment: .topTrailing) {
                if tiles.waiting[p.id] != nil {
                    Circle().fill(Tone.new).frame(width: 9, height: 9).offset(x: 2, y: -2)
                        .transition(.scale.combined(with: .opacity))
                }
            }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Pane \(number): \(TileTitles.title(p.content, model: model))"
                            + (tiles.waiting[p.id].map { ", opened by @\($0)" } ?? ""))
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityActions {
            if on {
                Button("Next pane") { step(.right) }
                Button("Previous pane") { step(.left) }
            }
        }
        .accessibilityIdentifier("pane-chip-\(number)")
    }
}

/// A swipe in from one edge of the screen: UIKit's screen-edge pan, so it starts only at the bezel and never
/// takes a tap or a scroll from what's on a card. A scroll view's own pan waits for it to fail, so one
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

/// The way to the stack on the iPhone: how many panes there are, and a badge for those an agent opened
/// that you haven't seen.
struct PanesButton: View {
    @Environment(TouchTiles.self) private var tiles

    var body: some View {
        Button { tiles.stackShown = true } label: {
            Image(systemName: "square.on.square")
                .overlay(alignment: .topTrailing) {
                    if !tiles.waiting.isEmpty {
                        Text("\(tiles.waiting.count)")
                            .font(.caption2.weight(.bold)).monospacedDigit()
                            .foregroundStyle(.white)
                            .padding(.horizontal, 4).frame(minWidth: 16, minHeight: 16)
                            .background(Capsule().fill(Tone.new))
                            .offset(x: 9, y: -8)
                            .transition(.scale.combined(with: .opacity))
                    }
                }
                .animation(.spring(duration: 0.3, bounce: 0.4), value: tiles.waiting.count)
        }
        .accessibilityLabel(tiles.waiting.isEmpty ? "Panes" : "Panes, \(tiles.waiting.count) new")
        .accessibilityIdentifier("panes-button")
    }
}
