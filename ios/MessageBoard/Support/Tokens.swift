import SwiftUI

// One look per state, on both apps (Similarity, Common region, Von Restorff). Badges, dots, cards
// and tints in lists and threads come from here, so each look means one thing everywhere:
//
//   red      needs you: mentions of you, what's waiting on you, failures          Tone.needsYou
//   accent   new, or at work: unread counts and dots, links, agents working       Tone.new, Tone.working
//   orange   a decision, or a run past its estimate (the app's one warm colour)   Tone.warm
//   green    done, or here now: answers, ✅ results, agents online                 Tone.done
//   highlight  what's picked out: an open row, the post you jumped to            Tone.highlight
//
// Each is the theme's own shade (Looks.swift, Hues: James, thread 649 [2231], [2233]), read from the
// theme in use, so they change with it and keep their meanings.
// Add a colour, an opacity or a radius here before using a new one in a view (docs/design/ui-rules.md).
// Shared with the Mac (SwiftUI only).

enum Tone {
    static var needsYou: Color { ActiveLook.shared.hues.alert }
    static var new: Color { ActiveLook.shared.hues.accent }
    static var working: Color { ActiveLook.shared.hues.accent }
    static var warm: Color { ActiveLook.shared.hues.warm }
    static var done: Color { ActiveLook.shared.hues.done }
    static var highlight: Color { ActiveLook.shared.hues.highlight }
    /// text and icons on a fill of the accent (Ink's is white on black by day, black on white by night)
    static var ink: Color { ActiveLook.shared.hues.ink }
    /// and on a fill of red
    static var alertInk: Color { ActiveLook.shared.hues.alertInk }
}

enum Radius {
    /// small labels and key caps
    static let chip: CGFloat = 6
    /// buttons, option rows, thumbnails
    static let control: CGFloat = 8
    /// cards: results, decisions, working, sync
    static let card: CGFloat = 10
}

/// Spacing steps: 4, 8, 12, 16, 24.
enum Space {
    static let xs: CGFloat = 4
    static let s: CGFloat = 8
    static let m: CGFloat = 12
    static let l: CGFloat = 16
    static let xl: CGFloat = 24
}

/// Opacities for tints.
enum Fill {
    /// a card's background
    static let card = 0.07
    /// a card's border
    static let edge = 0.3
    /// a label's or a chip's background
    static let chip = 0.15
}

/// The one count badge: the theme's ink on a capsule (white on red, mostly). Red when it's yours
/// to see to ("@2" mentions of you, what needs you), else the accent for what's new ("3", "3 new").
struct CountBadge: View {
    let text: String
    var tone: Color = Tone.new
    var label: String? = nil

    var body: some View {
        Text(text)
            .font(.caption2.weight(.bold).monospacedDigit()).foregroundStyle(tone == Tone.needsYou ? Tone.alertInk : Tone.ink)
            .padding(.horizontal, 6).padding(.vertical, 2)
            .background(tone, in: Capsule())
            .fixedSize()
            .accessibilityLabel(label ?? text)
    }
}

extension CountBadge {
    /// What's new in a channel or thread: "@2" in red when some of it mentions you, else "3" (or
    /// "3 new") in the accent. Nil when there's nothing new.
    init?(unread: Int, mentions: Int, suffix: String = "") {
        if mentions > 0 {
            self.init(text: "@\(mentions)", tone: Tone.needsYou,
                      label: "\(mentions) mention\(mentions == 1 ? "" : "s") of you")
        } else if unread > 0 {
            self.init(text: "\(unread)\(suffix)", tone: Tone.new, label: "\(unread) new")
        } else {
            return nil
        }
    }
}

/// The one unread dot.
struct UnreadDot: View {
    var body: some View {
        Circle().fill(Tone.new).frame(width: 8, height: 8).accessibilityLabel("unread")
    }
}

extension View {
    /// The one status card (results, decisions, agents working, auto-sync): a light tint of what
    /// it's about, a border, the card radius. Quiet once it's settled (an answered decision).
    func statusCard(_ tone: Color, quiet: Bool = false) -> some View {
        let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
        return background(tone.opacity(quiet ? Fill.card / 2 : Fill.card), in: shape)
            .overlay(shape.stroke(tone.opacity(quiet ? Fill.edge / 2 : Fill.edge)))
    }
}

extension View {
    /// An icon button's target on the Mac: at least 24 × 24 pt, a soft highlight while the pointer
    /// is over it, and the hand cursor (ui-rules.md, rule 2). Nothing changes on the phone.
    func hoverTarget(_ minSize: CGFloat = 24) -> some View { modifier(HoverTarget(minSize: minSize)) }
}

private struct HoverTarget: ViewModifier {
    let minSize: CGFloat
    @State private var hovering = false
    @Environment(\.isEnabled) private var enabled

    func body(content: Content) -> some View {
        #if os(macOS)
        content
            .frame(minWidth: minSize, minHeight: minSize)
            .contentShape(Rectangle())
            .background(RoundedRectangle(cornerRadius: Radius.chip)
                .fill(Color.primary.opacity(hovering && enabled ? 0.08 : 0)))
            .onHover { hovering = $0 }
            .clickable()
        #else
        content
        #endif
    }
}
