import SwiftTerm
import SwiftUI
import UIKit

// The terminal on the iPhone and iPad (MB-265): a sheet with SwiftTerm filling it (no live box: James,
// 4841 [5719]) and, while you have the keys, a key bar for what the on-screen keyboard lacks (Esc, Ctrl,
// Tab, the arrows; Blink's and Termius's pattern). A session opens read-only: you watch the agent's
// pane at its own size, scaled to fit, until "Take the keys". Hide puts the sheet away and leaves it
// open under the banner over the tabs. When its shell exits or its agent's session ends, the sheet
// closes or becomes Open a terminal, as `app.panes.terminal.on_exit` says (shipwright, 5179 [5755]).
// The terminal's logic is Support/Terminals.swift (shared).

struct TerminalSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let session: TerminalSession
    @State private var screen = TerminalScreenBox()
    /// its shell ended with `on_exit` = retry: the sheet is Open a terminal
    @State private var choosing = false

    var body: some View {
        NavigationStack {
            Group {
                if choosing { opener } else { terminal }
            }
            .lookSky()
            .navigationTitle(choosing ? "Open a terminal" : session.target.title)
            .terminalPath(choosing || !session.isLive ? nil : session.path)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Hide") { dismiss() }
                        .accessibilityHint("Keeps it open under a banner")
                        .accessibilityIdentifier("terminal-hide")
                }
                if session.isOpen && !choosing {
                    ToolbarItem(placement: .primaryAction) {
                        Menu {
                            if session.target.kind == .session && session.keysOn {
                                Button { giveBack() } label: { Label("Give back the keys", systemImage: "eye") }
                            }
                            TerminalHandOverItems(session: session, agents: model.handOverAgents())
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
        .onChange(of: session.ended, initial: true) { _, ended in
            guard ended else { return }
            switch (model.config ?? AppConfig()).terminalOnExit {
            case .close: model.dismissTerminal(session)              // the sheet goes with it
            case .retry: withAnimation(.snappy(duration: 0.2)) { choosing = true }
            }
        }
        .onDisappear { if choosing { model.dismissTerminal(session) } }   // put away, or another opened
    }

    private var terminal: some View {
        VStack(spacing: 0) {
            ZStack(alignment: .top) {
                TerminalCanvas(session: session, box: screen)
                phaseOverlay
            }
            .overlay(alignment: .topTrailing) { TerminalDriverLine(session: session) }   // an agent let in (thread 7347)
            .clipShape(RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
            .padding(.horizontal, Space.s)
            bottomBar
        }
    }

    /// Each machine's Open terminal; what opens takes this sheet's place (one terminal at a time here).
    private var opener: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.m) {
                TerminalMachines { _ in }
            }
            .padding(Space.xl)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .task { await model.refreshStatus() }               // which machines take terminals now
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
                TerminalClosedReason(why: why).font(.subheadline)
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
        case .away:
            VStack { Spacer(); TerminalAwayLine(machine: session.target.machine) }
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
                Label("Watching", systemImage: "eye")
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

/// The terminal's area. A shell fills it and follows its size, its text inset from the dark's edge.
/// A session's pane keeps the agent's size: it's drawn whole and fitted, with pinch to zoom, pan and a
/// double tap between fitted and 1:1, as Photos does (loupe, thread 2800 [4096]); turning the phone
/// gives it more room. The dark ends at the pane's edge.
struct TerminalCanvas: View {
    let session: TerminalSession
    let box: TerminalScreenBox
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        // your settings' colours and opacity, followed live (config.updated, the theme)
        let look = TerminalLook.of(model.config, scheme)
        Group {
            if session.target.kind == .session, let pane = session.paneSize {
                ZoomingPane(session: session, box: box, pane: pane, look: look)
            } else {
                TerminalScreen(session: session, box: box, look: look)
                    .padding(TerminalScreen.inset)
                    .terminalBackground(Color(uiColor: TerminalScreen.background(look)), look, in: Rectangle(),
                                        inset: TerminalScreen.inset)
            }
        }
        .accessibilityIdentifier("terminal-screen")
        .onAppear { session.onScreen = true }
        .onDisappear { session.onScreen = false }
    }
}

/// A session's pane in a zooming scroll view: the SwiftTerm view at the pane's own cells, inset in its
/// dark card, fitted at first.
struct ZoomingPane: UIViewRepresentable {
    let session: TerminalSession
    let box: TerminalScreenBox
    let pane: TerminalSession.Size
    let look: TerminalLook

    func makeCoordinator() -> Coordinator { Coordinator(session: session, box: box) }

    func makeUIView(context: Context) -> PaneScrollView {
        let scroll = PaneScrollView()
        scroll.delegate = context.coordinator
        scroll.showsHorizontalScrollIndicator = false
        scroll.showsVerticalScrollIndicator = false
        scroll.bouncesZoom = true
        scroll.contentInsetAdjustmentBehavior = .never
        let tv = TerminalScreen.attach(session: session, box: box, coordinator: context.coordinator, look: look)
        tv.isScrollEnabled = false                       // a pane's screen, repainted: no scrollback to move through
        scroll.card.addSubview(tv)
        scroll.terminal = tv
        let tap = UITapGestureRecognizer(target: scroll, action: #selector(PaneScrollView.toggleZoom(_:)))
        tap.numberOfTapsRequired = 2
        scroll.addGestureRecognizer(tap)
        return scroll
    }

    func updateUIView(_ scroll: PaneScrollView, context: Context) {
        guard let tv = scroll.terminal else { return }
        TerminalScreen.paint(tv, look)
        scroll.dark(TerminalScreen.background(look), look)
        if tv.acceptsKeys != session.keysOn { tv.acceptsKeys = session.keysOn }
        let cell = box.cell.width > 0 ? box.cell : CGSize(width: 8, height: 16)
        let natural = CGSize(width: CGFloat(pane.cols) * cell.width + 1, height: CGFloat(pane.rows) * cell.height + 1)
        scroll.setPane(natural)
        if tv.getTerminal().cols != pane.cols || tv.getTerminal().rows != pane.rows { tv.resize(cols: pane.cols, rows: pane.rows) }
    }

    final class Coordinator: TerminalScreen.Coordinator, UIScrollViewDelegate {
        func viewForZooming(in scrollView: UIScrollView) -> UIView? { (scrollView as? PaneScrollView)?.card }
        func scrollViewDidZoom(_ scrollView: UIScrollView) { (scrollView as? PaneScrollView)?.center() }
    }
}

/// The scroll view a pane zooms in: its card (the dark, rounded, inset) holds the terminal.
final class PaneScrollView: UIScrollView {
    let card = UIView()
    weak var terminal: KeyedTerminalView?
    /// the card's dark around the terminal while it's see-through (the terminal fills its own)
    private let margin = CAShapeLayer()
    private var natural: CGSize = .zero
    private var fitted = true

    override init(frame: CGRect) {
        super.init(frame: frame)
        card.backgroundColor = TerminalScreen.standardBackground       // the theme's, once it's shown (ZoomingPane)
        card.layer.cornerRadius = Radius.card
        card.layer.cornerCurve = .continuous
        card.clipsToBounds = true
        margin.fillRule = .evenOdd
        margin.isHidden = true
        card.layer.insertSublayer(margin, at: 0)
        addSubview(card)
    }

    required init?(coder: NSCoder) { fatalError("not from a storyboard") }

    /// The card's dark: solid, or see-through around the terminal.
    func dark(_ color: UIColor, _ look: TerminalLook) {
        margin.isHidden = !look.seeThrough
        margin.fillColor = color.withAlphaComponent(look.opacity).cgColor
        card.backgroundColor = look.seeThrough ? .clear : color
    }

    /// The pane at its own size (in points at the terminal's font): the card is that plus the inset.
    func setPane(_ size: CGSize) {
        guard size != natural else { return }
        natural = size
        let inset = TerminalScreen.inset
        zoomScale = 1
        card.frame = CGRect(x: 0, y: 0, width: size.width + 2 * inset, height: size.height + 2 * inset)
        terminal?.frame = CGRect(x: inset, y: inset, width: size.width, height: size.height)
        let around = UIBezierPath(rect: CGRect(origin: .zero, size: card.frame.size))
        around.append(UIBezierPath(rect: CGRect(x: inset, y: inset, width: size.width, height: size.height)))
        margin.frame = CGRect(origin: .zero, size: card.frame.size)
        margin.path = around.cgPath
        contentSize = card.frame.size
        fitted = true
        setNeedsLayout()
    }

    /// fitted: the whole pane in view; 1:1 is the terminal's own font; up to twice that
    private var fit: CGFloat {
        guard card.bounds.width > 0, bounds.width > 0 else { return 1 }
        return min(1, bounds.width / card.bounds.width, bounds.height / card.bounds.height)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        minimumZoomScale = fit
        maximumZoomScale = 2
        if fitted, abs(zoomScale - fit) > 0.001 { zoomScale = fit }   // first, and on turning the phone
        center()
    }

    /// across, the card sits in the middle while it's narrower than the view; down, at the top
    func center() {
        let x = max(0, (bounds.width - card.frame.width) / 2)
        if abs(contentInset.left - x) > 0.5 { contentInset = UIEdgeInsets(top: 0, left: x, bottom: 0, right: x) }
        fitted = abs(zoomScale - fit) < 0.01
    }

    @objc func toggleZoom(_ tap: UITapGestureRecognizer) {
        if zoomScale > fit + 0.01 {
            setZoomScale(fit, animated: true)
        } else {
            let at = tap.location(in: card)
            let size = CGSize(width: bounds.width, height: bounds.height)
            zoom(to: CGRect(x: at.x - size.width / 2, y: at.y - size.height / 2, width: size.width, height: size.height), animated: true)
        }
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
    /// the look it was painted in, and whether a theme's 16 colours are installed
    var painted: TerminalLook?
    var themePalette = false
}

struct TerminalScreen: UIViewRepresentable {
    /// today's dark terminal, for a theme with no [terminal] of its own (MB-380)
    static let standardBackground = UIColor(red: 0.055, green: 0.063, blue: 0.082, alpha: 1)
    static let standardForeground = UIColor(white: 0.9, alpha: 1)
    /// SwiftTerm's own selection
    static let standardSelection = UIColor(red: 204 / 255, green: 221 / 255, blue: 237 / 255, alpha: 1)

    /// A terminal's background, solid: its colours' (the theme's, or the one your settings name), or today's.
    static func background(_ look: TerminalLook) -> UIColor {
        look.palette.map { UIColor($0.background.color) } ?? standardBackground
    }

    /// How opaque SwiftTerm's own background is for the terminal to come out at `opacity`: on iOS it fills
    /// what it redraws, then each line again over that, so two coats of this make `opacity`.
    static func coat(_ opacity: Double) -> Double { 1 - (1 - opacity).squareRoot() }

    /// The terminal's colours on SwiftTerm's view, as it's made and when they change (the theme, the colour
    /// scheme, your settings). Its 16 only once a theme has given some (Terminal.app's put back after), so a
    /// view no theme coloured draws as it always has. See-through, the view is clear under SwiftTerm's fills.
    static func paint(_ tv: KeyedTerminalView, _ look: TerminalLook) {
        guard tv.painted != look else { return }
        tv.painted = look
        let t = look.palette
        tv.nativeBackgroundColor = background(look).withAlphaComponent(coat(look.opacity))
        // never opaque, even solid: UIKit keeps the backing it made opaque, and a terminal made see-through
        // later came out over black
        tv.isOpaque = false
        tv.layer.backgroundColor = nil            // SwiftTerm set its layer's (black), not the view's
        tv.nativeForegroundColor = t.map { UIColor($0.foreground.color) } ?? standardForeground
        tv.caretColor = t.map { UIColor($0.cursor.color) } ?? UIColor(Tone.working)
        tv.selectedTextBackgroundColor = t.map { UIColor($0.selection.color) } ?? standardSelection
        if let palette = t?.palette {
            tv.installColors(palette.map(\.terminalColor))
            tv.themePalette = true
        } else if tv.themePalette {
            tv.installColors(TerminalPalette.terminalApp.map(\.terminalColor))
            tv.themePalette = false
        }
    }
    /// the text's distance from the dark's edge (loupe, [4096]: it touched it, and the corner clipped it)
    static let inset: CGFloat = Space.s

    let session: TerminalSession
    let box: TerminalScreenBox
    let look: TerminalLook

    func makeCoordinator() -> Coordinator { Coordinator(session: session, box: box) }

    func makeUIView(context: Context) -> KeyedTerminalView {
        let tv = Self.attach(session: session, box: box, coordinator: context.coordinator, look: look)
        tv.isScrollEnabled = true
        return tv
    }

    /// The session's SwiftTerm view (made once, then taken back from wherever it was), wired to this
    /// host: its delegate, its keys, the cell size and the node's bytes.
    static func attach(session: TerminalSession, box: TerminalScreenBox, coordinator: Coordinator,
                       look: TerminalLook) -> KeyedTerminalView {
        let (tv, new) = TerminalViewCache.view(for: session.id) {
            let tv = KeyedTerminalView(frame: .zero, font: .monospacedSystemFont(ofSize: 13, weight: .regular))
            Self.paint(tv, look)
            tv.inputAccessoryView = nil              // the sheet's own key bar, under the terminal
            tv.optionAsMetaKey = true
            return tv
        }
        if !new { tv.removeFromSuperview() }
        tv.terminalDelegate = coordinator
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
        Self.paint(tv, look)
        if tv.acceptsKeys != session.keysOn { tv.acceptsKeys = session.keysOn }
        // a shell is for typing: the keyboard comes up once it's live (a session waits for Take the keys)
        if session.isLive, session.target.kind == .shell, !context.coordinator.focused, tv.window != nil {
            context.coordinator.focused = true
            DispatchQueue.main.async { _ = tv.becomeFirstResponder() }
        }
    }

    class Coordinator: NSObject, TerminalViewDelegate {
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
            if let session = model.terminal { TerminalSheet(session: session).id(session.id) }   // a new one starts afresh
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
                    Button("End") { session.close() }.buttonStyle(.bordered)
                        .accessibilityHint("Closes the terminal")
                        .accessibilityIdentifier("terminal-end")
                } else {
                    Button("Dismiss") { model.terminal = nil }.buttonStyle(.bordered)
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

extension ThemeColor {
    /// As SwiftTerm takes a colour: 16 bits a channel.
    var terminalColor: SwiftTerm.Color {
        guard case .rgba(let r, let g, let b, _) = spec else {
            let c = UIColor(color).cgColor.components ?? [0, 0, 0]
            func v(_ i: Int) -> UInt16 { UInt16(max(0, min(1, c[min(i, c.count - 1)])) * 65535) }
            return SwiftTerm.Color(red: v(0), green: v(1), blue: v(2))
        }
        return SwiftTerm.Color(red: UInt16(r) * 257, green: UInt16(g) * 257, blue: UInt16(b) * 257)
    }
}

extension View {
    /// The way a live terminal's frames go (this Mac, home or via core; thread 6653), under its title
    /// where iOS draws a subtitle.
    @ViewBuilder
    func terminalPath(_ path: TermPath?) -> some View {
        if #available(iOS 26.0, *), let path {
            navigationSubtitle(path.label)
        } else {
            self
        }
    }
}
