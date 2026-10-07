import SwiftTerm
import SwiftUI
import UIKit

// The terminal on the iPhone and iPad (MB-265): a sheet with the live banner on top, SwiftTerm in the
// middle and, while you have the keys, a key bar for what the on-screen keyboard lacks (Esc, Ctrl,
// Tab, the arrows; Blink's and Termius's pattern). A session opens read-only: you watch the agent's
// pane at its own size, scaled to fit, until "Take the keys". Hide puts the sheet away and leaves it
// open under the banner over the tabs. The terminal's logic is Support/Terminals.swift (shared).

struct TerminalSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let session: TerminalSession
    @State private var screen = TerminalScreenBox()

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                TerminalLiveBanner(session: session)
                    .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                ZStack {
                    TerminalCanvas(session: session, box: screen)
                    phaseOverlay
                }
                .clipShape(RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
                .padding(.horizontal, Space.s)
                bottomBar
            }
            .lookSky()
            .navigationTitle(session.target.kind == .shell ? "Shell" : "Session")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Hide") { dismiss() }
                        .accessibilityHint("Keeps it open under a banner")
                        .accessibilityIdentifier("terminal-hide")
                }
                if session.isOpen {
                    ToolbarItem(placement: .primaryAction) {
                        Menu {
                            if session.target.kind == .session && session.keysOn {
                                Button { giveBack() } label: { Label("Give back the keys", systemImage: "eye") }
                            }
                            Button(role: .destructive) { session.close() } label: { Label("End", systemImage: "xmark.circle") }
                        } label: {
                            Image(systemName: "ellipsis.circle").accessibilityLabel("More")
                        }
                    }
                }
            }
        }
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
    }

    // MARK: - over the terminal: connecting, closed

    @ViewBuilder private var phaseOverlay: some View {
        switch session.phase {
        case .connecting, .opening:
            VStack(spacing: Space.s) {
                ProgressView().tint(.white)
                Text(session.phase == .connecting ? "Connecting to the board…" : "Opening on \(session.target.machine)…")
                    .font(.subheadline).foregroundStyle(.white.opacity(0.8))
            }
        case .closed(let why):
            VStack(spacing: Space.m) {
                Image(systemName: "terminal").font(.largeTitle).foregroundStyle(.white.opacity(0.6))
                Text(why).font(.subheadline).foregroundStyle(.white).multilineTextAlignment(.center)
                HStack(spacing: Space.m) {
                    Button("Open again") { Task { await model.openTerminal(session.target) } }
                        .buttonStyle(.borderedProminent).tint(.white).foregroundStyle(.black)   // on the terminal's dark, in any theme
                        .accessibilityIdentifier("terminal-reopen")
                    Button("Done") {
                        model.terminal = nil
                        dismiss()
                    }
                    .buttonStyle(.bordered).tint(.white)
                }
            }
            .padding(Space.xl)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(.black.opacity(0.55))
        case .live:
            EmptyView()
        }
    }

    // MARK: - under it: the keys

    @ViewBuilder private var bottomBar: some View {
        if session.isOpen && session.keysOn {
            KeyBar(box: screen)
        } else if session.isLive && session.target.kind == .session {
            HStack(spacing: Space.m) {
                Label("Read-only: you're watching", systemImage: "eye")
                    .font(.subheadline).foregroundStyle(.secondary)
                Spacer(minLength: Space.s)
                if TerminalTyping.allowed { takeKeys }
            }
            .padding(.horizontal, Space.m).padding(.vertical, Space.s)
            .frame(minHeight: 44)
        }
    }

    private var takeKeys: some View {
        Button {
            session.takeKeys()
            screen.view?.becomeFirstResponder()
        } label: {
            Label("Take the keys", systemImage: "keyboard")
                .frame(minHeight: 30)
        }
        .buttonStyle(.borderedProminent).foregroundStyle(Tone.ink)
        .accessibilityHint("Lets you type into the agent's session")
        .accessibilityIdentifier("terminal-take-keys")
    }

    private func giveBack() {
        session.takeKeys(false)
        screen.view?.resignFirstResponder()
    }
}

/// The SwiftTerm view and what the key bar and layout need from it.
@Observable
final class TerminalScreenBox {
    @ObservationIgnored weak var view: KeyedTerminalView?
    /// one cell's size at the terminal's font, for drawing a session's pane at its own size
    var cell: CGSize = .zero
    /// Ctrl is held for the next key
    var ctrl = false
}

/// The terminal's area: a shell fills it and follows its size; a session's pane is drawn at the size
/// the node said it is, scaled down to fit (the agent's pane keeps its size).
struct TerminalCanvas: View {
    let session: TerminalSession
    let box: TerminalScreenBox

    var body: some View {
        GeometryReader { geo in
            let fit = layout(geo.size)
            TerminalScreen(session: session, box: box, fixed: session.target.kind == .session ? session.paneSize : nil)
                .frame(width: fit.size.width, height: fit.size.height)
                .scaleEffect(fit.scale, anchor: .topLeading)
                .frame(width: geo.size.width, height: geo.size.height, alignment: .topLeading)
        }
        .background(Color(uiColor: TerminalScreen.background))
        .accessibilityIdentifier("terminal-screen")
        .onAppear { session.onScreen = true }
        .onDisappear { session.onScreen = false }
    }

    private func layout(_ space: CGSize) -> (size: CGSize, scale: CGFloat) {
        guard session.target.kind == .session, let pane = session.paneSize, box.cell.width > 0 else { return (space, 1) }
        let natural = CGSize(width: CGFloat(pane.cols) * box.cell.width + 1, height: CGFloat(pane.rows) * box.cell.height + 1)
        let scale = min(1, space.width / natural.width, space.height / natural.height)
        return (natural, max(scale, 0.2))
    }
}

/// The open terminal's SwiftTerm view, kept while its sheet is put away: it goes on drawing what
/// the node sends, so the screen is all there when the sheet comes back.
@MainActor
enum TerminalViewCache {
    private static var kept: (session: UUID, view: KeyedTerminalView)?

    static func view(for session: UUID, make: () -> KeyedTerminalView) -> (view: KeyedTerminalView, new: Bool) {
        if let kept, kept.session == session { return (kept.view, false) }
        let view = make()
        kept = (session, view)
        return (view, true)
    }
}

/// SwiftTerm's view, taking keys only while the session lets it.
final class KeyedTerminalView: TerminalView {
    var acceptsKeys = false {
        didSet { if !acceptsKeys && isFirstResponder { _ = resignFirstResponder() } }
    }
    override var canBecomeFirstResponder: Bool { acceptsKeys }
}

struct TerminalScreen: UIViewRepresentable {
    static let background = UIColor(red: 0.055, green: 0.063, blue: 0.082, alpha: 1)
    static let foreground = UIColor(white: 0.9, alpha: 1)

    let session: TerminalSession
    let box: TerminalScreenBox
    /// a session's pane size: the terminal stays at it whatever the view's frame
    let fixed: TerminalSession.Size?

    func makeCoordinator() -> Coordinator { Coordinator(session: session, box: box) }

    func makeUIView(context: Context) -> KeyedTerminalView {
        let (tv, new) = TerminalViewCache.view(for: session.id) {
            let tv = KeyedTerminalView(frame: .zero, font: .monospacedSystemFont(ofSize: 13, weight: .regular))
            tv.nativeBackgroundColor = Self.background
            tv.nativeForegroundColor = Self.foreground
            tv.caretColor = UIColor(Tone.working)
            tv.inputAccessoryView = nil              // the sheet's own key bar, under the terminal
            tv.optionAsMetaKey = true
            return tv
        }
        if !new { tv.removeFromSuperview() }
        tv.terminalDelegate = context.coordinator
        tv.acceptsKeys = session.keysOn
        box.view = tv
        let optimal = tv.getOptimalFrameSize().size, terminal = tv.getTerminal()
        if terminal.cols > 0, terminal.rows > 0 {
            box.cell = CGSize(width: optimal.width / CGFloat(terminal.cols), height: optimal.height / CGFloat(terminal.rows))
        }
        session.output = { [weak tv] data in tv?.feed(byteArray: ArraySlice(data)) }
        return tv
    }

    func updateUIView(_ tv: KeyedTerminalView, context: Context) {
        if tv.acceptsKeys != session.keysOn { tv.acceptsKeys = session.keysOn }
        // a shell is for typing: the keyboard comes up once it's live (a session waits for Take the keys)
        if session.isLive, session.target.kind == .shell, !context.coordinator.focused, tv.window != nil {
            context.coordinator.focused = true
            DispatchQueue.main.async { _ = tv.becomeFirstResponder() }
        }
        if let fixed, tv.getTerminal().cols != fixed.cols || tv.getTerminal().rows != fixed.rows {
            tv.resize(cols: fixed.cols, rows: fixed.rows)
        }
    }

    final class Coordinator: NSObject, TerminalViewDelegate {
        let session: TerminalSession
        let box: TerminalScreenBox
        var focused = false

        init(session: TerminalSession, box: TerminalScreenBox) {
            self.session = session
            self.box = box
        }

        func send(source: TerminalView, data: ArraySlice<UInt8>) {
            MainActor.assumeIsolated {
                session.send(Data(data))
                if box.ctrl { box.ctrl = false }
            }
        }

        func sizeChanged(source: TerminalView, newCols: Int, newRows: Int) {
            MainActor.assumeIsolated { session.resized(cols: newCols, rows: newRows) }
        }

        func setTerminalTitle(source: TerminalView, title: String) {}
        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}
        func scrolled(source: TerminalView, position: Double) {}
        func requestOpenLink(source: TerminalView, link: String, params: [String: String]) {
            if let url = URL(string: link), ["http", "https"].contains(url.scheme) { UIApplication.shared.open(url) }
        }
        func bell(source: TerminalView) { UIImpactFeedbackGenerator(style: .light).impactOccurred() }
        func clipboardCopy(source: TerminalView, content: Data) {
            if let text = String(data: content, encoding: .utf8) { UIPasteboard.general.string = text }
        }
        func iTermContent(source: TerminalView, content: ArraySlice<UInt8>) {}
        func rangeChanged(source: TerminalView, startY: Int, endY: Int) {}
    }
}

/// What the on-screen keyboard lacks, for a terminal: Esc, Ctrl (held for the next key), Tab and the
/// arrows, each 44 pt, then the keyboard's own hide. Arrows send what the program asked for.
struct KeyBar: View {
    let box: TerminalScreenBox

    var body: some View {
        HStack(spacing: Space.xs) {
            key(.esc)
            Button { toggleCtrl() } label: { cap("Ctrl", on: box.ctrl) }
                .accessibilityLabel("Control")
                .accessibilityValue(box.ctrl ? "held for the next key" : "")
                .accessibilityIdentifier("key-ctrl")
            key(.tab)
            Spacer(minLength: Space.xs)
            key(.left)
            key(.down)
            key(.up)
            key(.right)
            Button { box.view?.resignFirstResponder() } label: { cap(symbol: "keyboard.chevron.compact.down") }
                .accessibilityLabel("Hide the keyboard")
        }
        .buttonStyle(.plain)
        .padding(.horizontal, Space.s).padding(.vertical, Space.xs)
        .background(.bar)
        .onReceive(NotificationCenter.default.publisher(for: .terminalViewControlModifierReset)) { _ in box.ctrl = false }
    }

    private func key(_ k: TermKey) -> some View {
        Button { press(k) } label: {
            if let symbol = k.symbol { cap(symbol: symbol) } else { cap(k.label) }
        }
        .accessibilityLabel(k.label)
        .accessibilityIdentifier("key-\(k.rawValue)")
    }

    private func cap(_ text: String? = nil, symbol: String? = nil, on: Bool = false) -> some View {
        Group {
            if let symbol { Image(systemName: symbol).font(.body.weight(.medium)) }
            else { Text(text ?? "").font(.subheadline.weight(.semibold)) }
        }
        .foregroundStyle(on ? Tone.ink : .primary)
        .frame(minWidth: 44, minHeight: 44)
        .background(RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
            .fill(on ? Tone.working : Color.primary.opacity(0.08)))
        .contentShape(Rectangle())
    }

    private func press(_ k: TermKey) {
        guard let tv = box.view else { return }
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        tv.send(k.bytes(applicationCursor: tv.getTerminal().applicationCursor))
    }

    private func toggleCtrl() {
        box.ctrl.toggle()
        box.view?.controlModifier = box.ctrl
        if box.ctrl, let tv = box.view, !tv.isFirstResponder { tv.becomeFirstResponder() }
    }
}

extension View {
    /// The terminal's sheet while it's shown, and its banner over the tabs while it's put away.
    func terminalPresentation(_ model: AppModel) -> some View {
        sheet(isPresented: Binding(get: { model.terminalShown && model.terminal != nil },
                                   set: { model.terminalShown = $0 })) {
            if let session = model.terminal { TerminalSheet(session: session) }
        }
    }
}

extension View {
    /// On iOS 26.1 and later, the open terminal sits over the tab bar while its sheet is away, as
    /// Music's player does (a banner over the tabs went under the floating toolbar buttons). Before
    /// that, the banner goes over the tabs.
    @ViewBuilder
    func terminalAccessory(_ model: AppModel) -> some View {
        if #available(iOS 26.1, *) {
            tabViewBottomAccessory(isEnabled: model.terminal != nil && !model.terminalShown) { TerminalAccessoryBar() }
        } else {
            safeAreaInset(edge: .top, spacing: 0) { TerminalBannerInset() }
        }
    }
}

/// The open terminal in the tab bar's accessory: its dot, what it is and how long (a tap shows it), and End.
struct TerminalAccessoryBar: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if let session = model.terminal {
            HStack(spacing: Space.s) {
                Button { model.terminalShown = true } label: {
                    HStack(spacing: Space.s) {
                        LiveDot(live: session.isLive)
                        VStack(alignment: .leading, spacing: 0) {
                            Text(session.target.title).font(.subheadline.weight(.semibold)).lineLimit(1)
                            TimelineView(.periodic(from: .now, by: 1)) { context in
                                Text(TerminalLiveBanner.line(session, now: context.date))
                                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).lineLimit(1)
                            }
                        }
                        Spacer(minLength: Space.s)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityHint("Shows the terminal")
                .accessibilityIdentifier("terminal-show")
                if session.isOpen {
                    Button("End", role: .destructive) { session.close() }
                        .accessibilityIdentifier("terminal-end")
                } else {
                    Button("Dismiss") { model.terminal = nil }
                }
            }
            .padding(.horizontal, Space.m)
        }
    }
}

/// Over the tabs while a terminal is open and its sheet is put away.
struct TerminalBannerInset: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if let session = model.terminal, !model.terminalShown {
            TerminalLiveBanner(session: session) { model.terminalShown = true }
                .padding(.horizontal, Space.m).padding(.vertical, Space.xs)
                .transition(.move(edge: .top).combined(with: .opacity))
        }
    }
}
