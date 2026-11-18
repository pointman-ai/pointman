import SwiftUI

// A pane's instructions (docs/dev/panes.md, "Pane state, both ways"; FLOW-4): text a workflow's panel step (or an
// agent) puts on a pane in your layout, for you as you look at it. A card over the pane's top says who put it there and
// the text as written (no Markdown run, no link opened), scrolling inside a capped height, so 4,000 characters still
// leave the pane showing. Done drops `instructions` from the pane's layout entry, so the app's next layout save leaves
// it out; Hide only puts it away here, until other instructions come (the Mac's keys: Esc hides, ⌘↩ is Done).
// Shared by the Mac's panels, the iPad's tiles and the iPhone's panes.

/// A pane's instructions, as its layout entry has them.
struct PaneInstructions: Hashable {
    /// the most core keeps
    static let most = 4000
    let text: String
    /// who opened the pane with them (`opened_by`): `board` for a workflow's panel step
    let by: String?

    init?(_ spec: PaneLayout.Spec?) {
        guard let text = spec?.raw["instructions"]?.string, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }
        self.text = String(text.prefix(Self.most))
        by = spec?.raw["opened_by"]?.string
    }
}

extension PanelContent {
    /// the instructions on top of it, when its layout entry has some
    var instructions: PaneInstructions? { PaneInstructions(pane) }

    /// Done: the same, without its instructions, so the next layout save leaves them out (who opened it stays)
    var withoutInstructions: PanelContent {
        var c = self
        c.pane?.raw["instructions"] = nil
        return c
    }
}

/// Instructions put away with Hide, by panel: they're back only when others come (a new text), or the app opens again.
/// This app's alone, never the layout's.
@MainActor @Observable
final class PaneInstructionsHidden {
    static let shared = PaneInstructionsHidden()
    private var hidden: [UUID: String] = [:]

    func hides(_ panel: UUID, _ i: PaneInstructions) -> Bool { hidden[panel] == i.text }
    func hide(_ panel: UUID, _ i: PaneInstructions) { hidden[panel] = i.text }
    func show(_ panel: UUID) { hidden[panel] = nil }

    /// the panel's instructions while they show (not put away)
    func shown(_ panel: Panel?) -> PaneInstructions? {
        guard let panel, let i = panel.content?.instructions, !hides(panel.id, i) else { return nil }
        return i
    }
}

extension View {
    /// The panel's instructions over its top, `top` below it (under a bar drawn over it); `done` drops them.
    func paneInstructions(_ panel: Panel, top: CGFloat = 0, done: @escaping () -> Void) -> some View {
        modifier(PaneInstructionsOver(panel: panel, top: top, done: done))
    }
}

private struct PaneInstructionsOver: ViewModifier {
    let panel: Panel
    let top: CGFloat
    let done: () -> Void
    @State private var height: CGFloat = 0

    func body(content: Content) -> some View {
        let hidden = PaneInstructionsHidden.shared
        content
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
            .overlay(alignment: .top) {
                if let i = panel.content?.instructions {
                    Group {
                        if hidden.hides(panel.id, i) {
                            PaneInstructionsTab { withAnimation(.snappy(duration: 0.2)) { hidden.show(panel.id) } }
                                .frame(maxWidth: .infinity, alignment: .trailing)
                        } else {
                            PaneInstructionsCard(instructions: i, cap: PaneInstructionsCard.cap(height - top),
                                                 done: { withAnimation(.snappy(duration: 0.2)) { done() } },
                                                 hide: { withAnimation(.snappy(duration: 0.2)) { hidden.hide(panel.id, i) } })
                        }
                    }
                    .padding(.horizontal, Space.m).padding(.top, top + Space.s)
                    .transition(.move(edge: .top).combined(with: .opacity))
                }
            }
    }
}

/// The card: who put it there, the text as written, Done and Hide (with their keys on the Mac).
struct PaneInstructionsCard: View {
    let instructions: PaneInstructions
    /// the most height the text takes before it scrolls
    let cap: CGFloat
    let done: () -> Void
    let hide: () -> Void
    /// the text's own height, laid out at the card's width
    @State private var textHeight: CGFloat = 0
    /// scrolled to the text's end
    @State private var atEnd = false

    /// how tall the fade at the foot is, while there's more below
    static let fade: CGFloat = 28

    /// The foot fades while there's more of the text below than shows: a long text says it goes on (loupe, 18010
    /// [18896]: it stopped at "Step 7" with nothing to say there was more).
    static func fades(textHeight: CGFloat, cap: CGFloat, atEnd: Bool) -> Bool { textHeight > cap + 1 && !atEnd }

    /// Under half the pane, so the pane always shows below the card; a few lines at least.
    static func cap(_ height: CGFloat) -> CGFloat { max(66, min(height * 0.4, 360)) }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
        VStack(alignment: .leading, spacing: Space.s) {
            HStack(spacing: Space.xs) {
                Image(systemName: "bolt.fill").foregroundStyle(Tone.warm).accessibilityHidden(true)
                Text("Instructions").font(.subheadline.weight(.semibold))
                if let by = instructions.by {
                    Text(RefLinks.linked("· from @\(by)", [("@" + by, Ref.member(by))]))   // who asked opens (MB-660)
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            // as written: verbatim, so nothing in it is run as Markdown or made a link. As tall as the text, up to the cap,
            // then it scrolls
            ScrollView {
                text.onGeometryChange(for: CGFloat.self) { $0.size.height } action: { textHeight = $0 }
            }
            .scrollIndicators(textHeight > cap ? .visible : .hidden)
            .scrollBounceBehavior(.basedOnSize)
            .onScrollGeometryChange(for: Bool.self) { g in
                g.contentOffset.y + g.containerSize.height >= g.contentSize.height - 2
            } action: { _, end in atEnd = end }
            .mask {
                VStack(spacing: 0) {
                    Color.black
                    if Self.fades(textHeight: textHeight, cap: cap, atEnd: atEnd) {
                        LinearGradient(colors: [.black, .black.opacity(0)], startPoint: .top, endPoint: .bottom).frame(height: Self.fade)
                    }
                }
            }
            .frame(height: min(textHeight, cap))
            .accessibilityIdentifier("pane-instructions-text")
            HStack(spacing: Space.s) {
                Button(action: done) { label("Done", key: "instructions.done") }
                    .buttonStyle(CardButton(prominent: true))
                    .accessibilityIdentifier("pane-instructions-done")
                Button(action: hide) { label("Hide", key: "instructions.hide") }
                    .buttonStyle(CardButton(prominent: false))
                    .accessibilityIdentifier("pane-instructions-hide")
            }
        }
        .padding(Space.m)
        .frame(maxWidth: 680, alignment: .leading)
        .background(Tone.working.opacity(Fill.card), in: shape)
        .background(.regularMaterial, in: shape)
        .overlay(shape.strokeBorder(Tone.working.opacity(0.6), lineWidth: 1))
        .shadow(color: .black.opacity(0.12), radius: 10, y: 3)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pane-instructions")
    }

    private var text: some View {
        Text(verbatim: instructions.text).font(.callout).frame(maxWidth: .infinity, alignment: .leading)
    }

    /// "Done ⌘↩": the action's key on the Mac, in a chip
    private func label(_ what: String, key id: String) -> some View {
        HStack(spacing: 6) {
            Text(what).fontWeight(.semibold)
            #if os(macOS)
            let k = Keys.shared.symbols(id)
            if !k.isEmpty {
                Text(k).font(.caption2.weight(.semibold)).padding(.horizontal, 5).padding(.vertical, 1)
                    .overlay(Capsule().strokeBorder(ForegroundStyle().opacity(0.5)))
            }
            #endif
        }
    }
}

/// Done filled with the accent and Hide on a tint of it, as the mock has them: the same with the window in front or not (a
/// Mac's prominent button goes grey in a window that isn't).
private struct CardButton: ButtonStyle {
    let prominent: Bool

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.horizontal, Space.m).padding(.vertical, 7)
            .foregroundStyle(prominent ? Tone.ink : Tone.working)
            .background(Capsule().fill(Tone.working.opacity(prominent ? 1 : Fill.chip)))
            .contentShape(Capsule())
            .opacity(configuration.isPressed ? 0.7 : 1)
    }
}

/// Put away: a small tab at the pane's top that brings them back.
private struct PaneInstructionsTab: View {
    let show: () -> Void

    var body: some View {
        Button(action: show) { Label("Instructions", systemImage: "bolt.fill") }
            .buttonStyle(.bordered).controlSize(.small).font(.smallControl)
            .help("Show the instructions again")
            .accessibilityIdentifier("pane-instructions-show")
    }
}
