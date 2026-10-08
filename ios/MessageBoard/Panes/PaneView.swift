import SwiftUI

// One pane, whatever its format (docs/dev/panes.md; MB-342). It draws at once from what core kept,
// and the node's live content fades in over it; patches change only what they name, and a refused
// input springs back with the node's reason. While the node is away, or this app's stream is, the
// content stays, greyed, with how old it is. Shared with the Mac.

struct PaneView: View {
    let pane: PaneSession
    /// this app's stream is up (else what shows may be behind)
    var connected = true

    private var live: Bool { pane.phase.takesInput && connected }
    private var dim: Bool {
        if case .away = pane.phase { return true }
        return !connected && pane.phase != .opening
    }

    var body: some View {
        VStack(spacing: 0) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .saturation(dim ? 0 : 1)
                .opacity(dim ? 0.6 : 1)
                .allowsHitTesting(live)
            if let note {
                Text(note)
                    .font(.caption).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 6)
                    .background(.bar)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
                    .accessibilityIdentifier("pane-note")
            }
        }
        .animation(.smooth(duration: 0.25), value: dim)
        .animation(.smooth(duration: 0.25), value: note)
        .accessibilityIdentifier("pane")
    }

    @ViewBuilder private var content: some View {
        switch pane.format {
        case .page?:
            if let path = pane.pagePath { PanePageView(pane: pane, path: path) }
            else { opening }
        case .blocks?, .board?:
            ScrollView {
                Text(pane.content.map { "\($0)" } ?? "")              // stand-in until blocks2's and paneboard's views land
                    .font(.caption.monospaced())
                    .padding()
            }
        case .terminal?:
            ContentUnavailableView("Terminals open as their own panels", systemImage: "apple.terminal")
        case nil:
            opening
        }
    }

    private var opening: some View {
        VStack(spacing: 8) {
            ProgressView()
            Text(pane.title ?? "Opening \(pane.ext)…").font(.callout).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .transition(.opacity)
    }

    /// what the footer says: how old the content is and why, a refusal, or nothing
    private var note: String? {
        if let refusal = pane.refusal { return refusal }
        switch pane.phase {
        case .away(let at):
            let when = at.map { $0.formatted(date: .omitted, time: .shortened) } ?? "a while ago"
            return "As of \(when) · \(pane.machine ?? "its machine") is away"
        case .closed(let why):
            return why
        default:
            if !connected { return "Reconnecting…" }
            if pane.stale { return "Catching up…" }
            return nil
        }
    }
}
