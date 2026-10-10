import CoreGraphics
import Foundation

// The iPhone's panes as cards (James, thread 7235 [7239]): the Board, which is the app's tabs, is card 0,
// then each pane in reading order. A swipe in from the right edge pulls the next card in over the one in
// front; a swipe in from the left edge slides the one in front away to show the one before it. Each
// follows the finger and goes on past 30% of the way or on a flick, else springs back. The view is
// PaneStackView.swift; these are its plain values and rules, so the tests run them on their own
// (CardDeckTests).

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

    /// A card coming in over another, or going off it: `top` is the later of the two in the order, and
    /// `t` how far it covers `under` (0 not at all, off to the right; 1 all of it).
    struct Move: Equatable {
        var top: Card
        var under: Card
        var t: CGFloat

        /// From `from` in front to `to` in front: where it starts, and (`end`) the `t` it settles at.
        init?(from: Card, to: Card, in cards: [Card]) {
            guard let a = cards.firstIndex(of: from), let b = cards.firstIndex(of: to), a != b else { return nil }
            if a < b { (top, under, t) = (to, from, 0) } else { (top, under, t) = (from, to, 1) }
        }

        /// the `t` with `card` in front
        func end(_ card: Card) -> CGFloat { card == top ? 1 : 0 }

        /// `t` with the card it goes to `progress` of the way in front
        func at(_ progress: CGFloat, to card: Card) -> CGFloat {
            let p = min(max(progress, 0), 1)
            return card == top ? p : 1 - p
        }
    }

    /// How a card looks: moved across (a share of the width), smaller and darker.
    struct Look: Equatable {
        var offset: CGFloat = 0
        var scale: CGFloat = 1
        var dim: CGFloat = 0
    }

    /// The card on top is `t` of the way across; the one under it slides a little the other way, shrinks to
    /// 0.94 and dims as it's covered.
    static func top(_ t: CGFloat) -> Look { Look(offset: 1 - t) }
    static func under(_ t: CGFloat) -> Look { Look(offset: -0.08 * t, scale: 1 - 0.06 * t, dim: 0.3 * t) }
}
