import SwiftUI

// One look per state, on both apps (Similarity, Common region, Von Restorff). Badges, dots, cards
// and tints in lists and channels come from here, so each look means one thing everywhere. Brand v2
// (MB-800, route-a/system/tokens.md): the brand is black and white, and colour goes only on what asks
// for you, always with a shape or a word beside it:
//
//   red      needs you: what's waiting on you (decisions to you too), mentions of you, failures   Tone.needsYou
//   accent   new, or at work: unread counts and dots, links, agents working        Tone.new, Tone.working
//   orange   a run past its estimate, a warning, a decision waiting on someone else   Tone.warm
//   green    done, or here now: answers, ✅ results, agents online                  Tone.done
//   highlight  what's picked out: an open row, the post you jumped to, primary buttons   Tone.highlight
//   pinned   a post you pinned: its tint, its edge and its pin, grey (MB-624)      Tone.pinned
//
// Lit: the Needs you card and rows get a red tint and edge (Fill.needsCard, .needsEdge), count badges
// are filled, and so is the status pill.
//
// Each is the theme's own shade (Looks.swift, Hues: James, channel 649 [2231], [2233]), read from the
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
    /// and on a fill of the tint (MB-803): the sky's own colour where the theme has a chrome (black on Night's white, white
    /// on Day's black), else the ink, as on its accent
    static var onChrome: AnyShapeStyle {
        ActiveLook.shared.hues.chrome == nil ? AnyShapeStyle(ink) : AnyShapeStyle(SkyEdge.topEdge)
    }
}

enum Radius {
    /// small labels and key caps
    static let chip: CGFloat = 6
    /// buttons, option rows, thumbnails
    static let control: CGFloat = 8
    /// cards: Needs you, results, decisions, working, sync
    static let card: CGFloat = 12
    /// the reply box, the phone's cards
    static let panel: CGFloat = 16
}

/// Spacing steps: 4, 8, 12, 16, 24, and 32 between sections.
enum Space {
    static let xs: CGFloat = 4
    static let s: CGFloat = 8
    static let m: CGFloat = 12
    static let l: CGFloat = 16
    static let xl: CGFloat = 24
    /// the gap between sections
    static let xxl: CGFloat = 32
}

/// Opacities for tints.
enum Fill {
    /// a card's background
    static let card = 0.07
    /// a card's border
    static let edge = 0.3
    /// a label's or a chip's background
    static let chip = 0.15
    /// a post you pinned, behind it in channels and threads (MB-624)
    static let pinned = 0.10
    /// lit: the Needs you card and rows, in Tone.needsYou. By night 7% red on black barely shows; by day it's loud
    static let needsCard = Lit(day: 0.06, night: 0.11)
    /// lit: their edge, in Tone.needsYou
    static let needsEdge = Lit(day: 0.30, night: 0.42)
    /// lit: @you in a post, a chip in Tone.needsYou (its edge at Fill.edge)
    static let mention = Lit(day: 0.12, night: 0.20)
    /// Asked of you's rows in the Inbox (MB-849), in Tone.warm: lower than Needs you, so a tint, never red
    static let askedCard = 0.12
    /// and their edge
    static let askedEdge = 0.45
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

/// An opacity that's one value by day and another by night (brand v2's lit fills): `tone.opacity(Fill.needsCard)`.
struct Lit {
    let day: Double
    let night: Double
}

extension Color {
    /// This colour at a lit fill's opacity: its day value in light, its night value in dark, resolved where it's drawn
    /// (a theme's hues are themselves one colour in light and another in dark).
    func opacity(_ lit: Lit) -> Color {
        #if os(macOS)
        let base = NSColor(self)
        return Color(nsColor: NSColor(name: nil) { appearance in
            let dark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            var resolved = base
            appearance.performAsCurrentDrawingAppearance { resolved = base.usingColorSpace(.sRGB) ?? base }
            return resolved.withAlphaComponent(resolved.alphaComponent * (dark ? lit.night : lit.day))
        })
        #else
        let base = UIColor(self)
        return Color(uiColor: UIColor { traits in
            let resolved = base.resolvedColor(with: traits)
            return resolved.withAlphaComponent(resolved.cgColor.alpha * (traits.userInterfaceStyle == .dark ? lit.night : lit.day))
        })
        #endif
    }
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

/// The mark's colour (brand v2, MB-800: channel 31330), for the mark and the dots made from it (Support/Dots.swift):
/// Night's and Day's highlight on their sky, white by night and black by day. The brand's, not a theme's, so the
/// mark is the same in every theme.
enum Brand {
    /// the mark's five dots: white by night, black by day
    static func mark(_ scheme: ColorScheme) -> Color { scheme == .dark ? .white : .black }
    /// a dot not lit yet (a ring's or a progress's track): the mark at this light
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

/// The one count badge, filled (lit): the theme's ink on a capsule (white on red, mostly). Red when it's yours
/// to see to ("@2" mentions of you, what needs you), else the accent for what's new ("3", "3 new").
struct CountBadge: View {
    let text: String
    var tone: Color = Tone.new
    var label: String? = nil

    var body: some View {
        Text(text)
            .font(.mono(.caption2).weight(.bold)).foregroundStyle(tone == Tone.needsYou ? Tone.alertInk : Tone.ink)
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
    /// it's about, a border, the card radius. Quiet once it's settled (an answered decision). Lit when it waits on
    /// you (brand v2): Needs you's stronger tint and edge (Fill.needsCard, .needsEdge), as NeedsYouLit.
    func statusCard(_ tone: Color, quiet: Bool = false, lit: Bool = false) -> some View {
        let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
        return background(lit ? tone.opacity(Fill.needsCard) : tone.opacity(quiet ? Fill.card / 2 : Fill.card), in: shape)
            .overlay(shape.stroke(lit ? tone.opacity(Fill.needsEdge) : tone.opacity(quiet ? Fill.edge / 2 : Fill.edge)))
    }
}

/// Lit (brand v2): what waits on you, tinted red with a red edge. Behind the Needs you card (`Radius.card`) and its rows
/// in a list (`Radius.control`).
struct NeedsYouLit: View {
    var radius: CGFloat = Radius.card

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        shape.fill(Tone.needsYou.opacity(Fill.needsCard))
            .overlay(shape.strokeBorder(Tone.needsYou.opacity(Fill.needsEdge)))
    }
}

/// An Asked of you row's tint (MB-849, the design page's): Tone.warm at Fill.askedCard with its edge at Fill.askedEdge,
/// as Needs you's red is NeedsYouLit; orange, so red keeps one meaning.
struct AskedLit: View {
    var radius: CGFloat = Radius.control

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        shape.fill(Tone.warm.opacity(Fill.askedCard))
            .overlay(shape.strokeBorder(Tone.warm.opacity(Fill.askedEdge)))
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
    /// The primary button (brand v2): the theme's highlight (white by night, black by day) with the sky's colour as
    /// its text, never the accent. Disabled, or in a window that isn't in front (where the Mac draws the bezel grey),
    /// the label is the system's: the sky's colour on that grey hid it, as New Channel's Post until there was a title,
    /// and an empty channel's Start a Thread behind other windows.
    func inkButton() -> some View { modifier(InkButton()) }
}

private struct InkButton: ViewModifier {
    @Environment(\.isEnabled) private var enabled
    #if os(macOS)
    @Environment(\.controlActiveState) private var active
    #endif

    func body(content: Content) -> some View {
        content.buttonStyle(.borderedProminent).tint(Tone.highlight).foregroundStyle(style)
    }

    private var style: AnyShapeStyle {
        if !enabled { return AnyShapeStyle(.secondary) }
        #if os(macOS)
        if active == .inactive { return AnyShapeStyle(.primary) }
        #endif
        return AnyShapeStyle(SkyEdge.topEdge)       // the sky's own colour: black by night, white by day
    }
}

/// A switch in the chrome's colour (MB-803; loupe, channel 31543 [31752]): on, its track is the chrome (Night and Day's
/// highlight, white by night and black by day) and its knob the sky's colour, as Geist's own switch, since the system's
/// white knob vanishes on a white track; off, as the system draws it. Never blue or green for on: both mean something.
/// A theme without its own chrome keeps the system's switch, in its accent. It comes with `lookPalette`, so a switch on
/// iOS sets no toggle style of its own (`.switch` there would be the system's, white on white by night); one with its
/// labels hidden is the track alone, for a list row.
struct ChromeSwitch: ToggleStyle {
    /// the theme's own chrome, or nil when it has none
    let chrome: Color?

    func makeBody(configuration: Configuration) -> some View {
        if let chrome {
            ChromeSwitchRow(configuration: configuration, chrome: chrome)
        } else {
            Toggle(configuration).toggleStyle(.switch)
        }
    }
}

private struct ChromeSwitchRow: View {
    let configuration: ToggleStyleConfiguration
    let chrome: Color
    @Environment(\.isEnabled) private var enabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.labelsVisibility) private var labels

    var body: some View {
        let on = configuration.isOn
        HStack {
            if labels != .hidden {
                configuration.label
                Spacer(minLength: Space.s)
            }
            ZStack(alignment: on ? .trailing : .leading) {
                Capsule().fill(on ? AnyShapeStyle(chrome) : AnyShapeStyle(Color.primary.opacity(0.16)))
                Circle().fill(on ? AnyShapeStyle(SkyEdge.topEdge) : AnyShapeStyle(Color.white))
                    .shadow(color: .black.opacity(on ? 0 : 0.2), radius: 2, y: 1)
                    .padding(2)
            }
            .frame(width: 51, height: 31)
            .opacity(enabled ? 1 : 0.4)
        }
        .contentShape(Rectangle())
        .onTapGesture { withAnimation(reduceMotion ? nil : .snappy(duration: 0.2)) { configuration.isOn.toggle() } }
        .accessibilityRepresentation { Toggle(isOn: configuration.$isOn) { configuration.label } }   // a switch to VoiceOver and UI tests
    }
}

/// The Mac's switches and checkboxes stay the system's, in the theme's accent as before MB-803: their knob and tick are
/// always white, so the chrome (white by night) would hide them, and a switch drawn here would lose the keys the system's
/// has, Tab, Space and a settings row's own (boardsmith and loupe, channel 31543 [32517], [32518]). Each keeps its kind (a
/// switch in a form, a checkbox elsewhere): this only tints it. One that sets its own style tints itself, with `inAccent`.
struct AccentToggle: ToggleStyle {
    let accent: Color

    func makeBody(configuration: Configuration) -> some View {
        Toggle(configuration).inAccent(accent)
    }
}

extension View {
    /// A Mac toggle in the theme's accent, as tint and as `Color.accentColor` both, as every toggle had before MB-803:
    /// lookPalette now sets both to the chrome, and a system control may draw from either (cairn, channel 31543 [32537]).
    func inAccent(_ accent: Color) -> some View { tint(accent).accentColor(accent) }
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
