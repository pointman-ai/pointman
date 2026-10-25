import SwiftUI

// One look per state, on both apps (Similarity, Common region, Von Restorff). Badges, dots, cards
// and tints in lists and threads come from here, so each look means one thing everywhere:
//
//   red      needs you: mentions of you, what's waiting on you, failures          Tone.needsYou
//   accent   new, or at work: unread counts and dots, links, agents working       Tone.new, Tone.working
//   orange   a decision, or a run past its estimate (the app's one warm colour)   Tone.warm
//   green    done, or here now: answers, ✅ results, agents online                 Tone.done
//   highlight  what's picked out: an open row, the post you jumped to            Tone.highlight
//   pinned   a post you pinned: its tint, its edge and its pin (MB-624)           Tone.pinned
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
    /// a post you pinned (MB-624): its tint (at Fill.pinned), its edge and its pin
    static var pinned: Color { ActiveLook.shared.hues.pinned }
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
    /// a post you pinned, behind it in threads and side threads (MB-624)
    static let pinned = 0.12
    /// the post a jump landed on, as it lands: a flash of the highlight over it (LandedMark)
    static let pulse = 0.28
    /// a chart's grid lines (the Timeline's days, weeks or months)
    static let grid = 0.06
    /// a row under the pointer, or picked out, in a chart
    static let hover = 0.05
    /// what's done, in a chart: a muted bar that steps back from the work still going
    static let muted = 0.22
    /// how far along it is, filled in a bar of its colour
    static let progress = 0.4
}

/// A workflow graph's port types (FLOW-12): one hue each, the same on every node, wire and key, by day and by night. The
/// eight categorical hues in their fixed order (most used first; `bool`, the rarest, takes red), each stepped for the
/// light and the dark surface, and `any` grey; the key and a node's details say each type in words.
enum PortHue {
    static let types = ["text", "number", "record", "list", "handle", "post", "time", "bool", "any"]

    static func of(_ type: String) -> Color {
        switch type {
        case "text": .adaptive(light: Sky.hex(0x2A78D6), dark: Sky.hex(0x3987E5))
        case "number": .adaptive(light: Sky.hex(0xEB6834), dark: Sky.hex(0xD95926))
        case "record": .adaptive(light: Sky.hex(0x1BAF7A), dark: Sky.hex(0x199E70))
        case "list": .adaptive(light: Sky.hex(0xEDA100), dark: Sky.hex(0xC98500))
        case "handle": .adaptive(light: Sky.hex(0xE87BA4), dark: Sky.hex(0xD55181))
        case "post": .adaptive(light: Sky.hex(0x008300), dark: Sky.hex(0x008300))
        case "time": .adaptive(light: Sky.hex(0x6250D6), dark: Sky.hex(0x9085E9))
        case "bool": .adaptive(light: Sky.hex(0xE34948), dark: Sky.hex(0xE66767))
        default: .secondary
        }
    }
}

/// Pointman's own light (brand v1: James, thread 7991 [8899]; tokens.css in the brand system), for the
/// mark and the dots made from it (Support/Dots.swift). The brand's, not a theme's, so the mark is the
/// same in every theme: First Light leads by night, Ember by day.
enum Brand {
    static let firstLight = Sky.hex(0xFFD9B8)
    /// First Light lit up: the lead's flash as a wave starts, by night
    static let flash = Sky.hex(0xFFF4EA)
    static let ember = Sky.hex(0xEE5C2A)
    static let snow = Sky.hex(0xF2F2F7)
    static let ink = Sky.hex(0x0A0D14)

    /// the lead dot: First Light by night, Ember by day
    static func lead(_ scheme: ColorScheme) -> Color { scheme == .dark ? firstLight : ember }
    /// the dots that follow it: Snow by night, Ink by day
    static func follower(_ scheme: ColorScheme) -> Color { scheme == .dark ? snow : ink }
    /// a dot not lit yet (a ring's or a progress's track): the follower at this light
    static let unlit = 0.2
}

/// How light moves on the dots (brand v1 §1): the dots never move, only light does. Seconds.
enum Light {
    /// from one rank of the V to the next
    static let waveStep = 0.16
    /// the loader's loop
    static let loading = 1.6
    /// light passing along a progress's dots: its loop, and from one dot to the next
    static let passing = 1.8
    static let passStep = 0.09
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
    /// A sideways row that scrolls, fading out at its trailing edge: one longer than its place reads as a row that
    /// scrolls on, not as its last chip cut mid-word ("Settings proposal with a lo", "Fil")
    func fadesAtTrailingEdge(_ width: CGFloat = 20) -> some View {
        mask {
            HStack(spacing: 0) {
                Rectangle()
                LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing).frame(width: width)
            }
        }
    }
}

extension View {
    /// A prominent button on the theme's accent with its ink. Disabled, or in a window that isn't in front (where the
    /// Mac draws the bezel grey, not in the accent), the label is the system's: ink on that grey (white by day) hid
    /// it, as New Thread's Post until there was a title, and an empty channel's Start a Thread behind other windows.
    func inkButton() -> some View { modifier(InkButton()) }
}

private struct InkButton: ViewModifier {
    @Environment(\.isEnabled) private var enabled
    #if os(macOS)
    @Environment(\.controlActiveState) private var active
    #endif

    func body(content: Content) -> some View {
        content.buttonStyle(.borderedProminent).foregroundStyle(style)
    }

    private var style: AnyShapeStyle {
        if !enabled { return AnyShapeStyle(.secondary) }
        #if os(macOS)
        if active == .inactive { return AnyShapeStyle(.primary) }
        #endif
        return AnyShapeStyle(Tone.ink)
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
