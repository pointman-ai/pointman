import AppKit
import SwiftTerm
import SwiftUI

// The terminal on the Mac (MB-265): a pane on the right of the thread column (an inspector, as a
// project card is), with the live banner on top and SwiftTerm under it. A session opens read-only:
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
            ProgressView().controlSize(.small)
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
                    .buttonStyle(.borderedProminent).foregroundStyle(Tone.ink)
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
                        .buttonStyle(.borderedProminent).foregroundStyle(Tone.ink)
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
    static let font: CGFloat = 13
    static let inset: CGFloat = Space.s

    var body: some View {
        // your settings' colours and opacity, followed live (config.updated, the theme)
        let look = TerminalLook.of(model.config, scheme)
        let dark = Color(nsColor: MacTerminalScreen.background(look))
        GeometryReader { geo in
            if session.target.kind == .session, let pane = session.paneSize {
                let scroller = MacTerminalScreen.scroller
                let size = fontSize(CGSize(width: geo.size.width - 2 * Self.inset - scroller, height: geo.size.height - 2 * Self.inset))
                let cell = MacTerminalScreen.cell(at: size)
                ScrollView([.horizontal, .vertical]) {
                    // SwiftTerm takes its scroller's width off the frame before counting columns, and rounds its
                    // cells to the pixel: the scroller added, and half a cell more each way, so none goes short
                    MacTerminalScreen(session: session, fontSize: size, look: look)
                        .frame(width: (CGFloat(pane.cols) + 0.5) * cell.width + scroller, height: (CGFloat(pane.rows) + 0.5) * cell.height)
                        .padding(Self.inset)
                        .terminalBackground(dark, look, in: shape, inset: Self.inset)
                        .frame(minWidth: geo.size.width, minHeight: geo.size.height, alignment: .top)   // at the top, not mid-pane
                }
                .scrollBounceBehavior(.basedOnSize)
            } else {
                MacTerminalScreen(session: session, fontSize: Self.font, look: look)
                    .padding(Self.inset)
                    .terminalBackground(dark, look, in: shape, inset: Self.inset)
            }
        }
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
    /// one per open terminal: each panel has its own (James, 4841 [4843])
    private static var kept: [UUID: TerminalView] = [:]

    static func view(for session: UUID, make: () -> TerminalView) -> (view: TerminalView, new: Bool) {
        if let view = kept[session] { return (view, false) }
        let view = make()
        kept[session] = view
        return (view, true)
    }

    /// Its terminal is done with (AppModel.dismissTerminal).
    static func forget(_ session: UUID) { kept[session] = nil }

    /// Its terminal takes the keys (⌥⌘→ into its panel).
    static func focus(_ session: UUID) {
        if let view = kept[session] { view.window?.makeFirstResponder(view) }
    }
}

/// SwiftTerm's view, with the theme's colours it has.
final class ThemedTerminalView: TerminalView {
    /// the look it was painted in, and whether a theme's 16 colours are installed
    var painted: TerminalLook?
    var themePalette = false
}

struct MacTerminalScreen: NSViewRepresentable {
    /// today's dark terminal, for a theme with no [terminal] of its own (MB-380)
    static let standardBackground = NSColor(red: 0.055, green: 0.063, blue: 0.082, alpha: 1)
    static let standardForeground = NSColor(white: 0.9, alpha: 1)

    /// A terminal's background, solid: its colours' (the theme's, or the one your settings name), or today's.
    static func background(_ look: TerminalLook) -> NSColor {
        look.palette.map { NSColor($0.background.color) } ?? standardBackground
    }

    /// The terminal's colours on SwiftTerm's view, as it's made and when they change (the theme, the colour
    /// scheme, your settings). Its 16 only once a theme has given some (Terminal.app's put back after), so a
    /// view no theme coloured draws as it always has. See-through, SwiftTerm fills each line at the
    /// opacity (AppKit's fill replaces what's under it, so once) over a clear layer.
    static func paint(_ tv: ThemedTerminalView, _ look: TerminalLook) {
        guard tv.painted != look else { return }
        tv.painted = look
        let t = look.palette
        tv.nativeBackgroundColor = background(look).withAlphaComponent(look.opacity)
        tv.layer?.backgroundColor = NSColor.clear.cgColor     // SwiftTerm made it its first background's
        tv.nativeForegroundColor = t.map { NSColor($0.foreground.color) } ?? standardForeground
        tv.caretColor = t.map { NSColor($0.cursor.color) } ?? NSColor(Tone.working)
        tv.selectedTextBackgroundColor = t.map { NSColor($0.selection.color) } ?? .selectedTextBackgroundColor
        if let palette = t?.palette {
            tv.installColors(palette.map(\.terminalColor))
            tv.themePalette = true
        } else if tv.themePalette {
            tv.installColors(TerminalPalette.terminalApp.map(\.terminalColor))
            tv.themePalette = false
        }
    }

    let session: TerminalSession
    let fontSize: CGFloat
    let look: TerminalLook

    /// the width SwiftTerm's view keeps for its scroller (MacTerminalView: a legacy-style one)
    static var scroller: CGFloat { NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy) }

    /// one cell at a size of the terminal's font, as SwiftTerm measures it: "W"'s advance and the
    /// line's height, each snapped to the screen's pixels (AppleTerminalView.computeFontDimensions)
    static func cell(at size: CGFloat) -> CGSize {
        let font = NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        let width = (font.advancement(forGlyph: font.glyph(withName: "W")).width * scale).rounded() / scale
        let height = ceil(ceil(font.ascender - font.descender + font.leading) * scale) / scale
        return CGSize(width: max(1, width), height: max(1, height))
    }

    func makeCoordinator() -> Coordinator { Coordinator(session: session) }

    /// The kept SwiftTerm view in a host of its own: SwiftUI made a second one as a panel appeared and
    /// dropped it, taking the view with it, and the panel's terminal was blank (MB-334; KeptViewHost).
    func makeNSView(context: Context) -> KeptViewHost {
        let (tv, _) = MacTerminalViewCache.view(for: session.id) {
            let tv = ThemedTerminalView(frame: .zero, font: .monospacedSystemFont(ofSize: fontSize, weight: .regular))
            Self.paint(tv, look)
            tv.optionAsMetaKey = true
            return tv
        }
        let host = KeptViewHost()
        host.keep(tv)
        tv.terminalDelegate = context.coordinator
        context.coordinator.fontSize = tv.font.pointSize
        context.coordinator.view = tv
        session.output = { [weak tv] data in tv?.feed(byteArray: ArraySlice(data)) }
        DispatchQueue.main.async { tv.window?.makeFirstResponder(tv) }
        return host
    }

    func updateNSView(_ host: KeptViewHost, context: Context) {
        guard let tv = context.coordinator.view else { return }
        host.keep(tv, force: false)
        if let themed = tv as? ThemedTerminalView { Self.paint(themed, look) }
        if context.coordinator.fontSize != fontSize {
            context.coordinator.fontSize = fontSize
            tv.font = .monospacedSystemFont(ofSize: fontSize, weight: .regular)
        }
        // a session's pane, at the agent's own columns and rows whatever the frame
        if session.target.kind == .session, let pane = session.paneSize,
           tv.getTerminal().cols != pane.cols || tv.getTerminal().rows != pane.rows {
            tv.resize(cols: pane.cols, rows: pane.rows)
        }
    }

    final class Coordinator: NSObject, TerminalViewDelegate {
        let session: TerminalSession
        var fontSize: CGFloat = 0
        /// the kept SwiftTerm view this host shows
        weak var view: TerminalView?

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

extension ThemeColor {
    /// As SwiftTerm takes a colour: 16 bits a channel.
    var terminalColor: SwiftTerm.Color {
        guard case .rgba(let r, let g, let b, _) = spec else {
            let c = NSColor(color).usingColorSpace(.sRGB) ?? .black
            func v(_ x: CGFloat) -> UInt16 { UInt16(max(0, min(1, x)) * 65535) }
            return SwiftTerm.Color(red: v(c.redComponent), green: v(c.greenComponent), blue: v(c.blueComponent))
        }
        return SwiftTerm.Color(red: UInt16(r) * 257, green: UInt16(g) * 257, blue: UInt16(b) * 257)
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
