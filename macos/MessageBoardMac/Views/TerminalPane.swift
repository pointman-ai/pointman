import AppKit
import GhosttyTerminal
import SwiftUI

// The terminal on the Mac (MB-265): a pane on the right of the thread column (an inspector, as a
// project card is), with the live banner on top and Ghostty's terminal under it. A session opens read-only:
// the agent's pane at its own size, the font made small enough to fit, until "Take the keys". Hide
// (⌥⌘T) puts it away and leaves it open under a banner. The logic is Support/Terminals.swift (shared).

struct TerminalPane: View {
    @Environment(AppModel.self) private var model
    @Environment(\.panelBar) private var bar
    let session: TerminalSession
    /// in a Tiles panel (TerminalPanel): the panel's own strip closes it, so no Hide
    var inPanel = false
    /// in a panel: Open again puts the new session there, and Done gives the panel back its opener
    var reopened: ((TerminalSession) -> Void)? = nil
    var done: (() -> Void)? = nil

    var body: some View {
        if inPanel {
            // the panel is the terminal, under its bar (James, 4841 [5719]: no live box); a session's keys
            // are a button over it, and the bar's close ends it
            screen(UnevenRoundedRectangle(cornerRadii: .init(topLeading: bar == .always ? 0 : Radius.card, bottomLeading: Radius.card,
                                                             bottomTrailing: Radius.card, topTrailing: bar == .always ? 0 : Radius.card),
                                          style: .continuous))
                .overlay(alignment: .bottomTrailing) { if session.outsideApp == nil { keysButton.padding(Space.m) } }
        } else {
            VStack(spacing: Space.s) {
                HStack(spacing: Space.s) {
                    TerminalLiveBanner(session: session)
                    Button { model.terminalShown = false } label: { Image(systemName: "sidebar.trailing") }
                        .buttonStyle(.plain).hoverTarget()
                        .help(Keys.shared.hint("Hide the terminal; it stays open", "view.terminal"))
                        .accessibilityLabel("Hide the terminal")
                }
                screen(MacTerminalCanvas.card)
                if session.outsideApp == nil { keysBar }
            }
            .padding(Space.m)
        }
    }

    private func screen(_ shape: UnevenRoundedRectangle) -> some View {
        ZStack {
            if let app = session.outsideApp, session.isOpen {
                OutsideTerminalPlaceholder(session: session, app: app)        // P9: it's in your own app
            } else {
                MacTerminalCanvas(session: session, shape: shape)
            }
            overlay
        }
        .overlay(alignment: .topTrailing) { TerminalDriverLine(session: session) }   // an agent let in (thread 7347)
        .clipShape(shape)
    }

    @ViewBuilder private var overlay: some View {
        switch session.phase {
        case .connecting, .opening:
            if session.outsideApp == nil { connecting }             // your own app's placeholder says it itself
        case .closed(let why):
            VStack(spacing: Space.m) {
                Image(systemName: "apple.terminal").font(.largeTitle).foregroundStyle(.white.opacity(0.6))
                TerminalClosedReason(why: why).font(.callout)
                HStack(spacing: Space.m) {
                    Button("Open again") {
                        let old = session
                        Task { await model.openTerminal(old.target) { new in reopened?(new); model.dismissTerminal(old) } }
                    }
                        .buttonStyle(.borderedProminent).tint(.white).foregroundStyle(.black)   // on the terminal's dark, in any theme
                    Button("Done") { model.dismissTerminal(session); done?() }      // one word in both apps (loupe, [4096])
                }
            }
            .padding(Space.xl)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(.black.opacity(0.55))
        case .away:
            VStack { Spacer(); TerminalAwayLine(machine: session.target.machine) }
        case .live:
            EmptyView()
        }
    }

    private var connecting: some View {
        VStack(spacing: Space.s) {
            MarkLoader().controlSize(.small)
            Text(session.phase == .connecting ? "Connecting to the board…" : "Opening on \(session.target.machine)…")
                .font(.callout).foregroundStyle(.white.opacity(0.8))
        }
    }

    /// In a panel, a session's keys over its corner: take them to type, give them back to watch.
    @ViewBuilder private var keysButton: some View {
        if session.isLive && session.target.kind == .session {
            if session.keysOn {
                Button { session.takeKeys(false) } label: { Label("Give back the keys", systemImage: "eye") }
                    .buttonStyle(.bordered)
                    .help("Watch again; the agent's session stops taking your typing")
            } else if TerminalTyping.allowed {
                Button { session.takeKeys() } label: { Label("Take the keys", systemImage: "keyboard") }
                    .inkButton()
                    .help("Type into the agent's session")
                    .accessibilityIdentifier("terminal-take-keys")
            }
        }
    }

    /// A session: read-only until you take the keys, and back. A shell has them from the start.
    @ViewBuilder private var keysBar: some View {
        if session.isLive && session.target.kind == .session {
            HStack(spacing: Space.m) {
                Label(session.keysOn ? "You have the keys" : "Watching", systemImage: session.keysOn ? "keyboard" : "eye")
                    .font(.callout).foregroundStyle(.secondary)
                Spacer(minLength: Space.s)
                if session.keysOn {
                    Button("Give back the keys") { session.takeKeys(false) }
                } else if TerminalTyping.allowed {
                    Button { session.takeKeys() } label: { Label("Take the keys", systemImage: "keyboard") }
                        .inkButton()
                        .help("Type into the agent's session")
                        .accessibilityIdentifier("terminal-take-keys")
                }
            }
        }
    }
}

/// A shell fills the pane and follows its size. A session's pane keeps the agent's size, its exact
/// columns and rows: the font shrinks (to 7 pt at the least) until it fits, and past that it scrolls,
/// rather than wrap Claude Code's lines (loupe, thread 2800 [4096]). The dark ends at the pane's edge,
/// with the text inset from it.
struct MacTerminalCanvas: View {
    let session: TerminalSession
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var scheme
    /// where its dark ends: a card's rounded corners, or a panel's (square under its bar)
    var shape = Self.card
    static let card = UnevenRoundedRectangle(cornerRadii: .init(topLeading: Radius.card, bottomLeading: Radius.card,
                                                                bottomTrailing: Radius.card, topTrailing: Radius.card),
                                             style: .continuous)
    static let font = CGFloat(TerminalEngine.fontSize)
    static let inset: CGFloat = Space.s
    /// the window's zoom: the terminal itself is drawn 1:1 (KeptViewHost), so its cells are the screen's points
    @Environment(\.appZoom) private var zoom

    var body: some View {
        // your settings' colours and opacity, followed live (config.updated, the theme)
        let look = TerminalLook.of(model.config, scheme)
        let dark = Color(nsColor: MacTerminalScreen.background(look))
        let own = TerminalFonts.shared.size(session.id)            // View › Zoom In with it focused
        GeometryReader { geo in
            if session.target.kind == .session, let pane = session.paneSize {
                let bytes = MacTerminalViewCache.view(for: session).bytes
                let size = own ?? fontSize(CGSize(width: (geo.size.width - 2 * Self.inset) * zoom,
                                                  height: (geo.size.height - 2 * Self.inset) * zoom), bytes)
                let cell = bytes.cell(at: Float(size))
                ScrollView([.horizontal, .vertical]) {
                    // Ghostty counts the whole cells in its frame: half a cell more each way, so none goes short
                    MacTerminalScreen(session: session, fontSize: size, look: look)
                        .frame(width: (CGFloat(pane.cols) + 0.5) * cell.width / zoom,
                               height: (CGFloat(pane.rows) + 0.5) * cell.height / zoom)
                        .padding(Self.inset)
                        .terminalBackground(dark, look, in: shape, inset: Self.inset)
                        .frame(minWidth: geo.size.width, minHeight: geo.size.height, alignment: .top)   // at the top, not mid-pane
                }
                .scrollBounceBehavior(.basedOnSize)
            } else {
                MacTerminalScreen(session: session, fontSize: own ?? Self.font, look: look)
                    .padding(Self.inset)
                    .terminalBackground(dark, look, in: shape, inset: Self.inset)
            }
        }
        .accessibilityIdentifier("terminal-screen")
        .onAppear { session.onScreen = true }
        .onDisappear { session.onScreen = false }
    }

    private func fontSize(_ space: CGSize, _ bytes: TerminalBytes) -> CGFloat {
        guard session.target.kind == .session, let pane = session.paneSize else { return Self.font }
        // by the cell at its own font, never the one it has now: from that, each font it picked moved the fit, and two
        // took turns for ever, the main thread busy (thread 1018 [10195])
        let cell = bytes.fitCell
        let fit = min(space.width / (CGFloat(pane.cols) * cell.width), space.height / (CGFloat(pane.rows) * cell.height))
        return max(7, min(Self.font, (Self.font * fit * 2).rounded(.down) / 2))     // half points
    }
}

/// The open terminal's Ghostty view, kept while its pane is hidden: it goes on drawing what the node
/// sends, so the screen is all there when the pane comes back.
@MainActor
enum MacTerminalViewCache {
    /// one per open terminal: each panel has its own (James, 4841 [4843])
    private static var kept: [UUID: MacTerminalView] = [:]

    /// The session's view, made the first time; its Ghostty surface comes once it's in a window.
    static func view(for session: TerminalSession) -> MacTerminalView {
        if let view = kept[session.id] { return view }
        let view = MacTerminalView(session)
        kept[session.id] = view
        return view
    }

    /// Its terminal is done with (AppModel.dismissTerminal).
    static func forget(_ session: UUID) {
        kept[session] = nil
        TerminalFonts.shared.zoom(session, 0, from: 0)
    }

    /// Its terminal takes the keys (⌥⌘→ into its panel).
    static func focus(_ session: UUID) {
        if let view = kept[session] { view.window?.makeFirstResponder(view) }
    }
}

/// Each terminal's own font size, from View › Zoom In and Zoom Out while it has the keys, a point a step as
/// Ghostty's own keys, until Actual Size (James, thread 649 [8140]). The app's zoom leaves terminals 1:1
/// (KeptViewHost), so their text stays sharp.
@MainActor @Observable
final class TerminalFonts {
    static let shared = TerminalFonts()
    static let sizes: ClosedRange<CGFloat> = 6...48
    private var own: [UUID: CGFloat] = [:]

    /// its size, nil for the terminal's own
    func size(_ session: UUID) -> CGFloat? { own[session] }

    /// A point bigger (1) or smaller (-1) than its size (`now`, the terminal's, until it has its own), or back to its own (0).
    func zoom(_ session: UUID, _ by: Int, from now: CGFloat) {
        guard by != 0 else {
            if own[session] != nil { own[session] = nil }
            return
        }
        let next = min(max((own[session] ?? now) + CGFloat(by), Self.sizes.lowerBound), Self.sizes.upperBound)
        if own[session] != next { own[session] = next }
    }
}

/// Ghostty's view for one terminal, and its bytes: the node's in, what's typed out to the session.
final class MacTerminalView: AppTerminalView {
    let bytes: TerminalBytes
    /// its terminal's id
    let session: UUID

    init(_ session: TerminalSession) {
        bytes = TerminalBytes(session)
        self.session = session.id
        super.init(frame: .zero)
        controller = TerminalEngine.controller
        configuration = TerminalSurfaceOptions(backend: .inMemory(bytes.memory), fontSize: TerminalEngine.fontSize)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    /// A session's pane at the font that fits it; a shell's stays at the terminal's own.
    func setFont(_ size: CGFloat) {
        guard let now = fontSize, abs(CGFloat(now) - size) > 0.01 else { return }
        performBindingAction("set_font_size:\(size)")
    }

    /// Ghostty's layer (this view's, once its surface is made) opaque only while the terminal is solid.
    func matchOpacity() {
        let opaque = !TerminalEngine.seeThrough
        if let layer, layer.isOpaque != opaque { layer.isOpaque = opaque }
    }

    override func layout() {
        super.layout()
        matchOpacity()
    }
}

struct MacTerminalScreen: NSViewRepresentable {
    /// today's dark terminal, for a theme with no [terminal] of its own (MB-380)
    static let standardBackground = NSColor(red: 0.055, green: 0.063, blue: 0.082, alpha: 1)

    /// A terminal's background, solid: its colours' (the theme's, or the one your settings name), or today's.
    static func background(_ look: TerminalLook) -> NSColor {
        look.palette.map { NSColor($0.background.color) } ?? standardBackground
    }

    let session: TerminalSession
    let fontSize: CGFloat
    let look: TerminalLook

    func makeCoordinator() -> Coordinator { Coordinator(session: session) }

    /// The kept Ghostty view in a host of its own: SwiftUI made a second one as a panel appeared and
    /// dropped it, taking the view with it, and the panel's terminal was blank (MB-334; KeptViewHost).
    func makeNSView(context: Context) -> KeptViewHost {
        TerminalEngine.apply(look)
        let tv = MacTerminalViewCache.view(for: session)
        let host = KeptViewHost()
        host.keep(tv)
        tv.delegate = context.coordinator
        context.coordinator.view = tv
        tv.setFont(fontSize)
        if session.target.takesKeysOnOpen { DispatchQueue.main.async { tv.window?.makeFirstResponder(tv) } }
        return host
    }

    func updateNSView(_ host: KeptViewHost, context: Context) {
        guard let tv = context.coordinator.view else { return }
        host.keep(tv, force: false)
        TerminalEngine.apply(look)
        tv.matchOpacity()
        tv.setFont(fontSize)
    }

    final class Coordinator: NSObject, TerminalSurfaceGridResizeDelegate, TerminalSurfaceFontSizeDelegate,
                             TerminalSurfaceBellDelegate, TerminalSurfaceOpenURLDelegate {
        let session: TerminalSession
        /// the kept Ghostty view this host shows
        weak var view: MacTerminalView?

        init(session: TerminalSession) { self.session = session }

        /// its cell, for a session's pane (the size the node hears comes from Ghostty's IO thread: TerminalBytes)
        func terminalDidResize(_ size: TerminalGridMetrics) {
            guard let view else { return }
            view.bytes.measured(size, scale: view.window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2,
                                font: view.fontSize ?? TerminalEngine.fontSize)
            view.matchOpacity()
        }

        /// a new font measures its cell again (a session's pane fitting its font)
        func terminalDidChangeFontSize(_ fontSize: Float) { view?.fitToSize() }

        func terminalDidRingBell() { NSSound.beep() }

        func terminalDidRequestOpenURL(_ url: String, kind: TerminalOpenURLKind) {
            if let url = URL(string: url), ["http", "https"].contains(url.scheme) { NSWorkspace.shared.open(url) }
        }
    }
}

extension View {
    /// The terminal's pane on the right of the thread, while one is open and shown, and no panel has it.
    func terminalPane(_ model: AppModel, inPanel: Bool = false) -> some View {
        inspector(isPresented: Binding(get: { model.terminalShown && model.terminal != nil && !inPanel },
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
    /// a Tiles panel shows the terminal: no banner over it
    var inPanel = false

    var body: some View {
        if let session = model.terminal, always || (!model.terminalShown && !inPanel) {
            TerminalLiveBanner(session: session, show: always ? nil : { model.terminalShown = true })
                .frame(maxWidth: 640)
                .padding(.horizontal, Space.m).padding(.vertical, Space.xs)
                .transition(.move(edge: .top).combined(with: .opacity))
        }
    }
}

/// A terminal open in your own terminal app (P9): this pane keeps its place and says where it is;
/// "In Ghostty ↗" brings that window forward, and Close closes both.
private struct OutsideTerminalPlaceholder: View {
    let session: TerminalSession
    let app: String

    private var terminalApp: TerminalApp? { TerminalApp.allCases.first { $0.name == app } }

    var body: some View {
        VStack(spacing: Space.m) {
            Image(systemName: "macwindow.on.rectangle").font(.largeTitle).foregroundStyle(.white.opacity(0.7))
            Text(session.outsideLinked ? session.target.title : "Opening \(app)…")
                .font(.callout).foregroundStyle(.white.opacity(0.85))
                .multilineTextAlignment(.center)
            HStack(spacing: Space.m) {
                Button { terminalApp?.bringForward() } label: { Label("In \(app)", systemImage: "arrow.up.forward.app") }
                    .buttonStyle(.borderedProminent).tint(.white).foregroundStyle(.black)
                    .disabled(!session.outsideLinked)
                    .accessibilityIdentifier("terminal-outside")
                Button("Close") { session.close() }
            }
        }
        .padding(Space.xl)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color.black.opacity(0.9))
        .animation(.smooth(duration: 0.25), value: session.outsideLinked)
    }
}

/// Let an Agent into the Terminal (⌃⌘A; thread 7347): each agent, the thread's first, to read or to type in
/// the terminal for an hour, by keyboard (KeyPicker). Esc puts it away.
struct LetAgentSheet: View {
    struct Ask: Identifiable { let id: String }

    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.dismiss) private var dismiss
    let session: TerminalSession

    private var rows: [KeyPick] {
        model.handOverAgents(thread: nav.thread).flatMap { a in [
            KeyPick(id: "type:\(a.handle)", title: "Let @\(a.handle) type", mark: .symbol("keyboard")),
            KeyPick(id: "read:\(a.handle)", title: "Let @\(a.handle) read", mark: .symbol("eye")),
        ] }
    }

    var body: some View {
        KeyPicker(title: "Let an agent into \(session.target.title)", prompt: "Find an agent", rows: rows,
                  pick: { r, _ in
                      let parts = r.id.split(separator: ":", maxSplits: 1).map(String.init)
                      if parts.count == 2 { session.hand(to: parts[1], parts[0] == "read" ? .read : .type) }
                      dismiss()
                  },
                  back: { dismiss() })
            .padding(Space.l)
            .frame(width: 440, height: 420)
    }
}

/// Where Let an Agent into the Terminal's picker comes up (MainWindow): on `.letAgent`, for that session.
struct LetAgentHost: ViewModifier {
    @Environment(AppModel.self) private var model
    @State private var ask: LetAgentSheet.Ask?

    func body(content: Content) -> some View {
        content
            .onReceive(NotificationCenter.default.publisher(for: .letAgent)) { note in
                ask = (note.object as? String).map(LetAgentSheet.Ask.init)
            }
            .sheet(item: $ask) { ask in
                if let s = model.terminals.first(where: { $0.id.uuidString == ask.id }) { LetAgentSheet(session: s) }
            }
    }
}
