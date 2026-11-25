import CoreGraphics
import Foundation

// The iPhone's panes as pages (James, channel 7235 [7239], [7392]): the Board, which is the app's tabs, is
// page 0, then each pane in reading order. Between the pill strip on top and the tab bar, which stay put,
// the content pages edge to edge under the finger: a swipe in from the right edge brings the next pane, one
// in from the left edge the one before. It goes on past 30% of the way or on a flick, else springs back, and
// the lit pill glides along with it. The views are in PaneStackView.swift; these are their plain values and
// rules, so the tests run them on their own (CardDeckTests).

enum CardDeck {
    enum Card: Hashable {
        case board
        case pane(UUID)
    }

    enum Edge {
        case left, right
    }

    /// What a swipe in from an edge does: brings this card to the front, or (past the last pane) stretches.
    enum Swipe: Equatable {
        case to(Card)
        case stretch
    }

    /// The Board, then the panes in reading order.
    static func cards(_ panes: [UUID]) -> [Card] {
        [.board] + panes.map(Card.pane)
    }

    /// The card in front: the focused pane while the stack's up, else the Board.
    static func front(stackShown: Bool, focused: UUID) -> Card {
        stackShown ? .pane(focused) : .board
    }

    /// A swipe in from `edge` with `front` in front, nil when the edge isn't the cards': there are no panes,
    /// the left edge on the Board (the tabs' own back swipe), or the left edge while the pane in front has a
    /// screen pushed (`pushed`: iOS's back swipe wins).
    static func swipe(_ edge: Edge, from front: Card, in cards: [Card], pushed: Bool) -> Swipe? {
        guard cards.count > 1, let i = cards.firstIndex(of: front) else { return nil }
        switch edge {
        case .right:
            return i + 1 < cards.count ? .to(cards[i + 1]) : .stretch
        case .left:
            guard i > 0, !pushed else { return nil }
            return .to(cards[i - 1])
        }
    }

    /// points a second the way the card moves: faster than this, a let-go swipe goes on (or, the other
    /// way, goes back) wherever it is
    static let flick: CGFloat = 500

    /// Whether a swipe let go `progress` of the way (0 to 1), at `velocity` (points a second, positive the
    /// way the card moves), brings the card in: a flick decides, else past 30% of the way.
    static func commits(progress: CGFloat, velocity: CGFloat) -> Bool {
        if velocity > flick { return true }
        if velocity < -flick { return false }
        return progress > 0.3
    }

    /// How far a swipe past the last pane moves it: less and less the further it goes, never `limit`.
    static func stretch(_ distance: CGFloat, limit: CGFloat) -> CGFloat {
        guard distance > 0, limit > 0 else { return 0 }
        return (1 - 1 / (distance * 0.55 / limit + 1)) * limit
    }

    /// The content moving from one card to another, `p` of the way (0 `from` in place, 1 `to`). The two
    /// sit side by side and move together: `to` comes in from the right when it's later in the order, from
    /// the left when it's earlier, however far apart they are (a pill tapped).
    struct Move: Equatable {
        var from: Card
        var to: Card
        var p: CGFloat = 0
        /// `to` is later in the order: everything moves left
        let forward: Bool

        init?(from: Card, to: Card, in cards: [Card]) {
            guard let a = cards.firstIndex(of: from), let b = cards.firstIndex(of: to), a != b else { return nil }
            self.from = from
            self.to = to
            forward = b > a
        }

        /// where `card` is now, as a share of the width (0 in place, 1 one width to the right); nil for a card
        /// that isn't moving
        func offset(_ card: Card) -> CGFloat? {
            let way: CGFloat = forward ? 1 : -1
            if card == from { return -way * p }
            if card == to { return way * (1 - p) }
            return nil
        }

        /// `p` with `progress` of the swipe made (0 to 1)
        static func at(_ progress: CGFloat) -> CGFloat { min(max(progress, 0), 1) }
    }

    /// The lit pill between two pills' frames, `p` of the way from one to the other.
    static func glide(_ a: CGRect, _ b: CGRect, _ p: CGFloat) -> CGRect {
        func mix(_ x: CGFloat, _ y: CGFloat) -> CGFloat { x + (y - x) * p }
        return CGRect(x: mix(a.minX, b.minX), y: mix(a.minY, b.minY), width: mix(a.width, b.width), height: mix(a.height, b.height))
    }
}
