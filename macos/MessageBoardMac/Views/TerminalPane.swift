import AppKit
import GhosttyTerminal
import SwiftUI

// The terminal on the Mac (MB-265): a panel, as every terminal is one (James, 5179 [10123]: an agent's session opened
// from its thread had a pane of its own on the window's right), with Ghostty's terminal under its bar. A session
// opens read-only: the agent's pane at its own size, the font made small enough to fit, until Take over. The logic is
// Support/Terminals.swift (shared).

struct TerminalPane: View {
    @Environment(AppModel.self) private var model
    @Environment(\.panelBar) private var bar
    let session: TerminalSession
    /// Open again puts the new session in its panel, and Done gives the panel back its opener
    var reopened: ((TerminalSession) -> Void)? = nil
    var done: (() -> Void)? = nil

    var body: some View {
        // the panel is the terminal, under its bar (James, 4841 [5719]: no live box), and the bar's close ends it; a
        // session's Take over and Give back are on the bar, and over the terminal's corner when there's no bar
        screen(UnevenRoundedRectangle(cornerRadii: .init(topLeading: bar == .always ? 0 : Radius.card, bottomLeading: Radius.card,
                                                         bottomTrailing: Radius.card, topTrailing: bar == .always ? 0 : Radius.card),
                                      style: .continuous))
            .overlay(alignment: .bottomTrailing) {
                if session.outsideApp == nil && bar == .hidden { TerminalKeysButton(session: session).buttonStyle(.bordered).padding(Space.m) }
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

    /// "Opening on mac-m4…", the machine a link to it (MB-660)
    static func opening(_ machine: String) -> AttributedString {
        var name = AttributedString(machine)
        name.link = Ref.machine(machine)
        return AttributedString("Opening on ") + name + AttributedString("…")
    }

    private var connecting: some View {
        VStack(spacing: Space.s) {
            MarkLoader().controlSize(.small)
            Text(session.phase == .connecting ? AttributedString("Connecting to the board…") : Self.opening(session.target.machine))
                .font(.callout).foregroundStyle(.white.opacity(0.8))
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

/// Ghostty's view for one terminal, and its bytes: the node's in, what's typed out to the session. It is its own
/// surface's delegate, from the start, so it hears its surface, size, bell and links however it's shown. A panel's
/// coordinator was, and lost them: the delegate is weak, and SwiftUI's second host for a panel (MB-334) set its own
/// coordinator and dropped it, so a surface made after that came to nobody and nothing was copied (MB-861).
final class MacTerminalView: AppTerminalView, TerminalSurfaceGridResizeDelegate, TerminalSurfaceFontSizeDelegate,
                             TerminalSurfaceBellDelegate, TerminalSurfaceOpenURLDelegate, TerminalSurfaceLifecycleDelegate {
    let bytes: TerminalBytes
    /// its terminal's id
    let session: UUID
    /// its Ghostty surface, once made: what's selected is read from it
    private(set) weak var ghostty: TerminalSurface?

    init(_ session: TerminalSession) {
        bytes = TerminalBytes(session)
        self.session = session.id
        super.init(frame: .zero)
        delegate = self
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

    /// Copy on select, as iTerm and Ghostty do (James, thread 649 [10047]): what the mouse selected goes on the
    /// clipboard as the button comes up, the text ⌘C copies. A click (its press clears the selection), a drag over
    /// nothing but blanks, and a selection made by keys (⌘A while typing) leave the clipboard as it was.
    override func mouseUp(with event: NSEvent) {
        super.mouseUp(with: event)
        guard let text = ghostty?.readSelection(), text.contains(where: { !$0.isWhitespace }) else { return }
        copySelectedTextToPasteboard()
    }

    // its surface's delegate

    /// its cell, for a session's pane (the size the node hears comes from Ghostty's IO thread: TerminalBytes)
    func terminalDidResize(_ size: TerminalGridMetrics) {
        bytes.measured(size, scale: window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2,
                       font: fontSize ?? TerminalEngine.fontSize)
        matchOpacity()
    }

    /// a new font measures its cell again (a session's pane fitting its font)
    func terminalDidChangeFontSize(_: Float) { fitToSize() }

    func terminalDidRingBell() { NSSound.beep() }

    func terminalDidRequestOpenURL(_ url: String, kind: TerminalOpenURLKind) {
        guard let url = URL(string: url) else { return }
        if ["http", "https"].contains(url.scheme) { NSWorkspace.shared.open(url) }
        // a board link an agent printed (pointman://machine/mac-m4, …/thread/40): here, as a post's opens (MB-660)
        else if AppModel.schemes.contains(url.scheme ?? "") {
            Task { @MainActor in NotificationCenter.default.post(name: .openBoardLink, object: url) }
        }
    }

    /// its surface, for copying what the mouse selects (mouseUp)
    func terminalDidAttachSurface(_ surface: TerminalSurface) { ghostty = surface }
    func terminalDidDetachSurface() { ghostty = nil }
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

    /// the kept Ghostty view this host shows (the view hears its own surface: MacTerminalView)
    final class Coordinator: NSObject {
        let session: TerminalSession
        weak var view: MacTerminalView?

        init(session: TerminalSession) { self.session = session }
    }
}

/// An agent's session's keys (James, 5179 [10123]): Take over to type in it, Give back to watch again. On its panel's
/// bar, or over the terminal's corner when the panel has no bar.
struct TerminalKeysButton: View {
    let session: TerminalSession

    var body: some View {
        if session.isLive && session.target.kind == .session {
            if session.keysOn {
                Button { session.takeKeys(false) } label: { Label("Give back", systemImage: "eye") }
                    .help("Watch again; the agent's session stops taking your typing")
                    .accessibilityIdentifier("terminal-give-back")
            } else if TerminalTyping.allowed {
                Button { session.takeKeys() } label: { Label("Take over", systemImage: "keyboard") }
                    .help("Type into the agent's session")
                    .accessibilityIdentifier("terminal-take-keys")
            }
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

extension Notification.Name {
    /// a board link to open in the main window, from AppKit code with no openURL (a terminal's output): its URL
    static let openBoardLink = Notification.Name("mb.openBoardLink")
}
