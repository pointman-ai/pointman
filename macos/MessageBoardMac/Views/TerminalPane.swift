import AppKit
import SwiftTerm
import SwiftUI

// The terminal on the Mac (MB-265): a pane on the right of the thread column (an inspector, as a
// project card is), with the live banner on top and SwiftTerm under it. A session opens read-only:
// the agent's pane at its own size, the font made small enough to fit, until "Take the keys". Hide
// (⌥⌘T) puts it away and leaves it open under a banner. The logic is Support/Terminals.swift (shared).

struct TerminalPane: View {
    @Environment(AppModel.self) private var model
    let session: TerminalSession

    var body: some View {
        VStack(spacing: Space.s) {
            HStack(spacing: Space.s) {
                TerminalLiveBanner(session: session)
                Button { model.terminalShown = false } label: { Image(systemName: "sidebar.trailing") }
                    .buttonStyle(.plain).hoverTarget()
                    .help("Hide the terminal; it stays open (⌥⌘T)")
                    .accessibilityLabel("Hide the terminal")
            }
            ZStack {
                MacTerminalCanvas(session: session)
                overlay
            }
            .clipShape(RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
            keysBar
        }
        .padding(Space.m)
    }

    @ViewBuilder private var overlay: some View {
        switch session.phase {
        case .connecting, .opening:
            VStack(spacing: Space.s) {
                ProgressView().controlSize(.small)
                Text(session.phase == .connecting ? "Connecting to the board…" : "Opening on \(session.target.machine)…")
                    .font(.callout).foregroundStyle(.white.opacity(0.8))
            }
        case .closed(let why):
            VStack(spacing: Space.m) {
                Image(systemName: "apple.terminal").font(.largeTitle).foregroundStyle(.white.opacity(0.6))
                Text(why).font(.callout).foregroundStyle(.white).multilineTextAlignment(.center)
                HStack(spacing: Space.m) {
                    Button("Open again") { Task { await model.openTerminal(session.target) } }
                        .buttonStyle(.borderedProminent).tint(.white).foregroundStyle(.black)   // on the terminal's dark, in any theme
                    Button("Close") { model.terminal = nil }
                }
            }
            .padding(Space.xl)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(.black.opacity(0.55))
        case .live:
            EmptyView()
        }
    }

    /// A session: read-only until you take the keys, and back. A shell has them from the start.
    @ViewBuilder private var keysBar: some View {
        if session.isLive && session.target.kind == .session {
            HStack(spacing: Space.m) {
                Label(session.keysOn ? "You have the keys: what you type goes into its session"
                                     : "Read-only: you're watching", systemImage: session.keysOn ? "keyboard" : "eye")
                    .font(.callout).foregroundStyle(.secondary)
                Spacer(minLength: Space.s)
                if session.keysOn {
                    Button("Give back the keys") { session.takeKeys(false) }
                } else if TerminalTyping.allowed {
                    Button { session.takeKeys() } label: { Label("Take the keys", systemImage: "keyboard") }
                        .buttonStyle(.borderedProminent).foregroundStyle(Tone.ink)
                        .help("Type into the agent's session")
                        .accessibilityIdentifier("terminal-take-keys")
                }
            }
        }
    }
}

/// A shell fills the pane and follows its size. A session's pane keeps the agent's size: the font
/// shrinks (to 7 pt at the least) until its columns and rows fit.
struct MacTerminalCanvas: View {
    let session: TerminalSession
    static let font: CGFloat = 13

    var body: some View {
        GeometryReader { geo in
            MacTerminalScreen(session: session, fontSize: fontSize(geo.size))
        }
        .background(Color(nsColor: MacTerminalScreen.background))
        .accessibilityIdentifier("terminal-screen")
        .onAppear { session.onScreen = true }
        .onDisappear { session.onScreen = false }
    }

    private func fontSize(_ space: CGSize) -> CGFloat {
        guard session.target.kind == .session, let pane = session.paneSize else { return Self.font }
        let cell = MacTerminalScreen.cell(at: Self.font)
        let fit = min(space.width / (CGFloat(pane.cols) * cell.width), space.height / (CGFloat(pane.rows) * cell.height))
        return max(7, min(Self.font, (Self.font * fit * 2).rounded(.down) / 2))     // half points, so it settles
    }
}

/// The open terminal's SwiftTerm view, kept while its pane is hidden: it goes on drawing what the
/// node sends, so the screen is all there when the pane comes back.
@MainActor
enum MacTerminalViewCache {
    private static var kept: (session: UUID, view: TerminalView)?

    static func view(for session: UUID, make: () -> TerminalView) -> (view: TerminalView, new: Bool) {
        if let kept, kept.session == session { return (kept.view, false) }
        let view = make()
        kept = (session, view)
        return (view, true)
    }
}

struct MacTerminalScreen: NSViewRepresentable {
    static let background = NSColor(red: 0.055, green: 0.063, blue: 0.082, alpha: 1)
    static let foreground = NSColor(white: 0.9, alpha: 1)

    let session: TerminalSession
    let fontSize: CGFloat

    /// one cell at a size of the terminal's font, as SwiftTerm measures it ("W", the line's height)
    static func cell(at size: CGFloat) -> CGSize {
        let font = NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
        let width = font.advancement(forGlyph: font.glyph(withName: "W")).width
        return CGSize(width: max(1, width), height: ceil(font.ascender - font.descender + font.leading))
    }

    func makeCoordinator() -> Coordinator { Coordinator(session: session) }

    func makeNSView(context: Context) -> TerminalView {
        let (tv, new) = MacTerminalViewCache.view(for: session.id) {
            let tv = TerminalView(frame: .zero, font: .monospacedSystemFont(ofSize: fontSize, weight: .regular))
            tv.nativeBackgroundColor = Self.background
            tv.nativeForegroundColor = Self.foreground
            tv.caretColor = NSColor(Tone.working)
            tv.optionAsMetaKey = true
            return tv
        }
        if !new { tv.removeFromSuperview() }
        tv.terminalDelegate = context.coordinator
        context.coordinator.fontSize = tv.font.pointSize
        session.output = { [weak tv] data in tv?.feed(byteArray: ArraySlice(data)) }
        DispatchQueue.main.async { tv.window?.makeFirstResponder(tv) }
        return tv
    }

    func updateNSView(_ tv: TerminalView, context: Context) {
        if context.coordinator.fontSize != fontSize {
            context.coordinator.fontSize = fontSize
            tv.font = .monospacedSystemFont(ofSize: fontSize, weight: .regular)
        }
    }

    final class Coordinator: NSObject, TerminalViewDelegate {
        let session: TerminalSession
        var fontSize: CGFloat = 0

        init(session: TerminalSession) { self.session = session }

        /// typed keys: the session drops them while it's read-only
        func send(source: TerminalView, data: ArraySlice<UInt8>) {
            MainActor.assumeIsolated { session.send(Data(data)) }
        }

        func sizeChanged(source: TerminalView, newCols: Int, newRows: Int) {
            MainActor.assumeIsolated { session.resized(cols: newCols, rows: newRows) }
        }

        func setTerminalTitle(source: TerminalView, title: String) {}
        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}
        func scrolled(source: TerminalView, position: Double) {}
        func requestOpenLink(source: TerminalView, link: String, params: [String: String]) {
            if let url = URL(string: link), ["http", "https"].contains(url.scheme) { NSWorkspace.shared.open(url) }
        }
        func bell(source: TerminalView) { NSSound.beep() }
        func clipboardCopy(source: TerminalView, content: Data) {
            guard let text = String(data: content, encoding: .utf8) else { return }
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        }
        func iTermContent(source: TerminalView, content: ArraySlice<UInt8>) {}
        func rangeChanged(source: TerminalView, startY: Int, endY: Int) {}
    }
}

extension View {
    /// The terminal's pane on the right of the thread, while one is open and shown.
    func terminalPane(_ model: AppModel) -> some View {
        inspector(isPresented: Binding(get: { model.terminalShown && model.terminal != nil },
                                       set: { model.terminalShown = $0 })) {
            Group {
                if let session = model.terminal { TerminalPane(session: session) }
            }
            .paneBackdrop(.sky)
            .inspectorColumnWidth(min: 420, ideal: 640, max: 1200)
        }
    }
}

/// Over the window's columns while a terminal is open and its pane is hidden.
struct MacTerminalBanner: View {
    @Environment(AppModel.self) private var model
    /// a project's board has the window: there's no pane, so the banner stays
    var always = false

    var body: some View {
        if let session = model.terminal, always || !model.terminalShown {
            TerminalLiveBanner(session: session, show: always ? nil : { model.terminalShown = true })
                .frame(maxWidth: 640)
                .padding(.horizontal, Space.m).padding(.vertical, Space.xs)
                .transition(.move(edge: .top).combined(with: .opacity))
        }
    }
}
