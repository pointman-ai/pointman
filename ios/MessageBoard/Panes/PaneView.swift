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
        return !connected && pane.phase != .opening && pane.format != .video      // video's frames never go through core
    }

    var body: some View {
        VStack(spacing: 0) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                // blocks grey themselves (they still scroll); the rest is greyed here
                .saturation(dim && pane.format != .blocks ? 0 : 1)
                .opacity(dim && pane.format != .blocks ? 0.6 : 1)
                .allowsHitTesting(live || pane.format == .blocks)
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
        case .blocks?:
            let decoded = PaneBlocks.decode(pane.content ?? .array([]))
            PaneBlocksView(blocks: decoded.blocks, enabled: live, revision: pane.revision, refusal: pane.refusal,
                           problems: decoded.problems) { pane.send($0) }
                .environment(\.paneSource, PaneSource(ext: pane.ext, machine: pane.machine))
                // a patch changes what it names in place: rows slide, values move, nothing flashes
                .animation(.snappy(duration: 0.22), value: pane.revision)
        case .board?:
            PaneBoardView(pane: pane)                                  // the projects board, fed by the pane
        case .terminal?:
            ContentUnavailableView("Terminals open as their own panels", systemImage: "apple.terminal")
        case .video?:
            if let feed = pane.video { PaneVideoView(pane: pane, feed: feed) }         // its frames come to its opener only
            else { ExtensionPane.line("This video was opened on another device.") }
        case nil:
            opening
        }
    }

    private var opening: some View {
        VStack(spacing: 8) {
            MarkLoader()
            Text(pane.title ?? "Opening \(pane.ext)…").font(.callout).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .transition(.opacity)
    }

    /// what the footer says: how old the content is and why, a refusal, or nothing
    private var note: String? {
        // blocks say a refusal under the block that sent it; the board snaps the card back with its own
        if let refusal = pane.refusal, pane.format == .page { return refusal }
        switch pane.phase {
        case .away(let at):
            let when = at.map { $0.formatted(date: .omitted, time: .shortened) } ?? "a while ago"
            return "As of \(when) · \(pane.machine ?? "its machine") is away"
        case .closed(let why):
            return why
        default:
            if !connected, pane.format != .video { return "Reconnecting…" }
            if pane.stale { return "Catching up…" }
            return nil
        }
    }
}
