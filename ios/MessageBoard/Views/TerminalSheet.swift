import GhosttyTerminal
import SwiftUI
import UIKit

// The terminal on the iPhone and iPad (MB-265): a sheet with Ghostty's terminal filling it (no live box: James,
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
    /// New Terminal from the menu: Open a terminal, with this one left open (James, 6653 [7829])
    @State private var picking = false

    var body: some View {
        NavigationStack {
            Group {
                if choosing || picking { opener } else { terminal }
            }
            .lookSky()
            .navigationTitle(choosing || picking ? "Open a terminal" : session.target.title)
            .terminalPath(choosing || picking || !session.isLive ? nil : session.path)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    if picking {
                        Button("Back") { withAnimation(.snappy(duration: 0.2)) { picking = false } }
                            .accessibilityIdentifier("terminal-back")
                    } else {
                        Button("Hide") { dismiss() }
                            .accessibilityHint("Keeps it open under a banner")
                            .accessibilityIdentifier("terminal-hide")
                    }
                }
                if !choosing && !picking {
                    ToolbarItem(placement: .primaryAction) {
                        Menu {
                            if session.isOpen {
                                if session.target.kind == .session && session.keysOn {
                                    Button { giveBack() } label: { Label("Give back the keys", systemImage: "eye") }
                                }
                                TerminalHandOverItems(session: session, agents: model.handOverAgents())
                            }
                            TerminalSwitchItems(session: session) { withAnimation(.snappy(duration: 0.2)) { picking = true } }
                            Section { RefMenuItems(named) }               // the agent and machine its title names (MB-660)
                            if session.isOpen {
                                Button(role: .destructive) { session.close() } label: { Label("End", systemImage: "xmark.circle") }
                            }
                        } label: {
                            Image(systemName: "ellipsis.circle").accessibilityLabel("More")
                        }
                        .accessibilityIdentifier("terminal-more")
                    }
                }
            }
        }
        .linksLeaveSheet()                               // a link in it puts it away first: what opens isn't behind it (MB-660)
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

    /// what its title names: the agent whose session it is, and its machine
    private var named: [RefTarget] {
        let machine = session.target.machine
        return (session.target.handle.map { [RefTarget.member($0)] } ?? [])
            + (machine.isEmpty ? [] : [RefTarget(model.look(machine: machine), Ref.machine(machine))])
    }

    private var terminal: some View {
        VStack(spacing: 0) {
            ZStack(alignment: .top) {
                TerminalCanvas(session: session, box: screen)
                phaseOverlay
            }
            .overlay(alignment: .topTrailing) { TerminalDriverLine(session: session) }   // an agent let in (channel 7347)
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

    private var phaseOverlay: some View {
        TerminalPhaseOverlay(session: session, reopen: { Task { await model.openTerminal(session.target) } }) {
            model.dismissTerminal(session)          // the others stay open
            dismiss()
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
        .inkButton()
        .accessibilityHint("Lets you type into the agent's session")
        .accessibilityIdentifier("terminal-take-keys")
    }

    private func giveBack() {
        session.takeKeys(false)
        screen.view?.resignFirstResponder()
    }
}

/// The terminal's view and what the key bar and layout need from it.
@Observable
final class TerminalScreenBox {
    @ObservationIgnored weak var view: KeyedTerminalView?
    /// one cell's size at the terminal's font, for drawing a session's pane at its own size
    var cell: CGSize = .zero
    /// Ctrl is held for the next key (Ghostty's sticky Ctrl, which the next key takes)
    var ctrl = false
}

/// The terminal's area. A shell fills it and follows its size, its text inset from the dark's edge.
/// A session's pane keeps the agent's size: it's drawn whole and fitted, with pinch to zoom, pan and a
/// double tap between fitted and 1:1, as Photos does (loupe, channel 2800 [4096]); turning the phone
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

/// A session's pane in a zooming scroll view: the terminal at the pane's own cells, inset in its dark card,
/// fitted at first. The scroll view has the touches (zoom and pan); the terminal still takes the keys.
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
        tv.passesTouches = true                          // the zoom has the touches: a pane, repainted, has no scrollback
        scroll.card.addSubview(tv)
        scroll.terminal = tv
        let tap = UITapGestureRecognizer(target: scroll, action: #selector(PaneScrollView.toggleZoom(_:)))
        tap.numberOfTapsRequired = 2
        scroll.addGestureRecognizer(tap)
        return scroll
    }

    func updateUIView(_ scroll: PaneScrollView, context: Context) {
        TerminalScreen.follow(context.coordinator, context.environment)
        guard let tv = scroll.terminal else { return }
        TerminalEngine.apply(look)
        tv.matchOpacity()
        scroll.dark(TerminalScreen.background(look), look)
        if tv.acceptsKeys != session.keysOn { tv.acceptsKeys = session.keysOn }
        // Ghostty counts the whole cells in its frame: half a cell more each way, so none goes short
        let cell = box.cell.width > 0 ? box.cell : tv.bytes.cell(at: TerminalEngine.fontSize)
        scroll.setPane(CGSize(width: (CGFloat(pane.cols) + 0.5) * cell.width, height: (CGFloat(pane.rows) + 0.5) * cell.height))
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

/// Each open terminal's Ghostty view, kept while its sheet is put away or another terminal shows: it goes on
/// drawing what the node sends, so the screen is all there when it comes back. With Ghostty the screen lives
/// in the surface, not in our bytes, so a device with several terminals keeps one view each, as the Mac does
/// (loupe, 6653 [7842]): switching in the sheet, or two tiles on the iPad, never start one blank.
@MainActor
enum TerminalViewCache {
    private static var kept: [UUID: KeyedTerminalView] = [:]

    /// The session's view, made the first time (`new`), then the same one wherever it's shown.
    static func view(for session: TerminalSession) -> (view: KeyedTerminalView, new: Bool) {
        if let view = kept[session.id] { return (view, false) }
        let view = KeyedTerminalView(session)
        kept[session.id] = view
        return (view, true)
    }

    /// Its terminal is done with (AppModel.dismissTerminal).
    static func forget(_ session: UUID) { kept[session] = nil }
}

/// Ghostty's view for one terminal and its bytes, taking keys only while the session lets it. The key bar
/// under the sheet is ours, not Ghostty's over the keyboard.
final class KeyedTerminalView: UITerminalView {
    let bytes: TerminalBytes
    var acceptsKeys = false {
        didSet { if !acceptsKeys && isFirstResponder { _ = resignFirstResponder() } }
    }
    /// touches go to what's around it (a session's zooming pane)
    var passesTouches = false

    init(_ session: TerminalSession) {
        bytes = TerminalBytes(session)
        super.init(frame: .zero)
        inputAccessoryItems = []
        controller = TerminalEngine.controller
        configuration = TerminalSurfaceOptions(backend: .inMemory(bytes.memory), fontSize: TerminalEngine.fontSize)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a storyboard") }

    override var canBecomeFirstResponder: Bool { acceptsKeys }

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        passesTouches ? nil : super.hitTest(point, with: event)
    }

    /// Copy on select with a mouse or trackpad, as the Mac does (James, channel 649 [10047]): what the pointer selected
    /// goes on the clipboard as its button comes up. A finger's selection keeps its handles and its Copy menu; a
    /// click, a drag over nothing but blanks and a selection made by keys leave the clipboard as it was.
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesEnded(touches, with: event)
        guard touches.contains(where: { $0.type == .indirectPointer }),
              let text = surface?.readSelection(), text.contains(where: { !$0.isWhitespace }) else { return }
        copySelectedTextToPasteboard()
    }

    /// Ghostty's layer (under this view's, once its surface is made) opaque only while the terminal is solid.
    func matchOpacity() {
        let opaque = !TerminalEngine.seeThrough
        for sub in layer.sublayers ?? [] where sub.isOpaque != opaque { sub.isOpaque = opaque }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        matchOpacity()
    }
}

struct TerminalScreen: UIViewRepresentable {
    /// today's dark terminal, for a theme with no [terminal] of its own (MB-380)
    static let standardBackground = UIColor(red: 0.055, green: 0.063, blue: 0.082, alpha: 1)

    /// A terminal's background, solid: its colours' (the theme's, or the one your settings name), or today's.
    static func background(_ look: TerminalLook) -> UIColor {
        look.palette.map { UIColor($0.background.color) } ?? standardBackground
    }

    /// the text's distance from the dark's edge (loupe, [4096]: it touched it, and the corner clipped it)
    static let inset: CGFloat = Space.s

    let session: TerminalSession
    let box: TerminalScreenBox
    let look: TerminalLook

    func makeCoordinator() -> Coordinator { Coordinator(session: session, box: box) }

    func makeUIView(context: Context) -> KeyedTerminalView {
        Self.attach(session: session, box: box, coordinator: context.coordinator, look: look)
    }

    /// The output's board links (pointman://…) open as the app opens a post's: its openURL, which puts the phone's sheet
    /// away first (linksLeaveSheet).
    static func follow(_ coordinator: Coordinator, _ environment: EnvironmentValues) {
        let openURL = environment.openURL
        coordinator.openLink = { openURL($0) }
    }

    /// The session's Ghostty view (made once, then taken back from wherever it was), wired to this host:
    /// its delegate, its keys, the cell size and the key bar's Ctrl.
    static func attach(session: TerminalSession, box: TerminalScreenBox, coordinator: Coordinator,
                       look: TerminalLook) -> KeyedTerminalView {
        TerminalEngine.apply(look)
        let (tv, new) = TerminalViewCache.view(for: session)
        if !new { tv.removeFromSuperview() }
        tv.delegate = coordinator
        coordinator.view = tv
        tv.acceptsKeys = session.keysOn
        tv.passesTouches = false
        box.view = tv
        if tv.bytes.cell.width > 0 { box.cell = tv.bytes.cell }
        tv.setStickyModifierChangeHandler { [weak box, weak tv] in
            box?.ctrl = tv.map { $0.stickyActivation(for: .ctrl) != .inactive } ?? false
        }
        return tv
    }

    func updateUIView(_ tv: KeyedTerminalView, context: Context) {
        Self.follow(context.coordinator, context.environment)
        TerminalEngine.apply(look)
        tv.matchOpacity()
        if tv.acceptsKeys != session.keysOn { tv.acceptsKeys = session.keysOn }
        // a shell is for typing: the keyboard comes up once it's live (a session waits for Take the keys, and
        // an agent's shell for a tap)
        if session.isLive, session.target.takesKeysOnOpen, !context.coordinator.focused, tv.window != nil {
            context.coordinator.focused = true
            DispatchQueue.main.async { _ = tv.becomeFirstResponder() }
        }
    }

    class Coordinator: NSObject, TerminalSurfaceGridResizeDelegate, TerminalSurfaceBellDelegate, TerminalSurfaceOpenURLDelegate {
        let session: TerminalSession
        let box: TerminalScreenBox
        var focused = false
        /// the kept Ghostty view this host shows
        weak var view: KeyedTerminalView?

        init(session: TerminalSession, box: TerminalScreenBox) {
            self.session = session
            self.box = box
        }

        /// its cell, for a session's pane (the size the node hears comes from Ghostty's IO channel: TerminalBytes)
        func terminalDidResize(_ size: TerminalGridMetrics) {
            guard let view else { return }
            view.bytes.measured(size, scale: view.traitCollection.displayScale, font: TerminalEngine.fontSize)
            if box.cell != view.bytes.cell { box.cell = view.bytes.cell }
            view.matchOpacity()
        }

        func terminalDidRingBell() { UIImpactFeedbackGenerator(style: .light).impactOccurred() }

        func terminalDidRequestOpenURL(_ url: String, kind: TerminalOpenURLKind) {
            guard let url = URL(string: url) else { return }
            if ["http", "https"].contains(url.scheme) {
                UIApplication.shared.open(url)
            } else if AppModel.schemes.contains(url.scheme ?? "") {
                openLink?(url)                      // a board link: in the app, as a post's links open (MB-660)
            }
        }

        /// opens a board link as the app does (TerminalScreen.follow)
        var openLink: ((URL) -> Void)?
    }
}

/// What the on-screen keyboard lacks, for a terminal: Esc, Ctrl (held for the next key), Tab and the
/// arrows, each 44 pt, then the keyboard's own hide. Arrows send what the program asked for.
struct KeyBar: View {
    let box: TerminalScreenBox
    @State private var width: CGFloat = 0

    /// Every key at 44 pt with its gaps given way, plus the bar's padding: narrower than this (a Duo's panel,
    /// ~260 pt) the keys scroll sideways and hide stays at the end, so the tile keeps its width (MB-1148)
    static let fits: CGFloat = 8 * 44 + 2 * Space.s

    var body: some View {
        Group {
            if width == 0 || width >= Self.fits {
                // the gaps give way before a key does (a 393 pt iPhone's sheet): 4 pt, or what's left over
                HStack(spacing: min(Space.xs, max(0, (width - Self.fits) / 8))) {
                    key(.esc)
                    ctrl
                    key(.tab)
                    Spacer(minLength: 0)
                    key(.left)
                    key(.down)
                    key(.up)
                    key(.right)
                    hide
                }
                .frame(maxWidth: .infinity)
            } else {
                HStack(spacing: Space.xs) {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: Space.xs) { key(.esc); ctrl; key(.tab); key(.left); key(.down); key(.up); key(.right) }
                    }
                    hide
                }
            }
        }
        .buttonStyle(.plain)
        .padding(.horizontal, Space.s).padding(.vertical, Space.xs)
        .frame(minWidth: 0, maxWidth: .infinity)          // the room it's given, however wide its keys want to be
        .clipped()
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .background(.bar)
    }

    private var ctrl: some View {
        Button { toggleCtrl() } label: { cap("Ctrl", on: box.ctrl) }
            .accessibilityLabel("Control")
            .accessibilityValue(box.ctrl ? "held for the next key" : "")
            .accessibilityIdentifier("key-ctrl")
    }

    private var hide: some View {
        Button { box.view?.resignFirstResponder() } label: { cap(symbol: "keyboard.chevron.compact.down") }
            .accessibilityLabel("Hide the keyboard")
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
        tv.sendKey(k.ghostty)
    }

    private func toggleCtrl() {
        guard let tv = box.view else { return }
        tv.toggleStickyModifier(.ctrl)
        if tv.stickyActivation(for: .ctrl) != .inactive, !tv.isFirstResponder { tv.becomeFirstResponder() }
    }
}

extension View {
    /// The terminal's sheet while it's shown, and its banner over the tabs while it's put away. Not over the iPad's
    /// columns: there a tile shows it (SplitView), with no sheet over it even for a moment (James, 5179 [10123]).
    /// `on`: from this view (false while a list's sheet is over it: that one shows it).
    func terminalPresentation(_ model: AppModel, on: Bool = true) -> some View {
        sheet(isPresented: Binding(get: { on && model.terminalShown && model.terminal != nil && !model.columns },
                                   set: { if !model.columns { model.terminalShown = $0 } })) {
            if let session = model.terminal { TerminalSheet(session: session).id(session.id) }   // a new one starts afresh
        }
    }
}

extension View {
    /// On iOS 26.1 and later, the open terminal sits over the tab bar while its sheet is away, as
    /// Music's player does (a banner over the tabs went under the floating toolbar buttons). Before
    /// that, the banner goes over the tabs. A call you're in takes the place while it's on (VOICE-16; loupe,
    /// 21420 [21512]): only one fits.
    @ViewBuilder
    /// `podded`: the call has its pod down the side (VOICE-62), so not here too
    func terminalAccessory(_ model: AppModel, podded: Bool = false) -> some View {
        if #available(iOS 26.1, *) {
            let call = CallBar.showing(model) && !podded
            tabViewBottomAccessory(isEnabled: call || (model.terminal != nil && !model.terminalShown)) {
                if call { CallBar(place: .accessory) } else { TerminalAccessoryBar() }
            }
        } else {
            safeAreaInset(edge: .top, spacing: 0) {
                VStack(spacing: 0) {
                    if CallBar.showing(model), !podded { CallBar(place: .accessory).padding(.vertical, Space.s).background(.bar) }
                    TerminalBannerInset()
                }
            }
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
                            Text(TerminalSwitchItems.title(session, among: model.terminals))
                                .font(.subheadline.weight(.semibold)).lineLimit(1)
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
                    Button("Dismiss") { model.dismissTerminal(session) }.buttonStyle(.bordered)
                }
            }
            .padding(.horizontal, Space.m)
        }
    }
}

/// Over the tabs while a terminal is open and its sheet is put away. Over the iPad's columns only while no tile holds
/// it (its tile closed): a tile shows it, and Show puts it in one (SplitView).
struct TerminalBannerInset: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles

    var body: some View {
        if let session = model.terminal, !model.terminalShown,
           !(model.columns && tiles.tree.leaves.contains(where: { $0.content?.session == session.id.uuidString })) {
            TerminalLiveBanner(session: session) { model.terminalShown = true }
                .padding(.horizontal, Space.m).padding(.vertical, Space.xs)
                .transition(.move(edge: .top).combined(with: .opacity))
        }
    }
}

extension View {
    /// The way a live terminal's frames go (this Mac, home or via core; channel 6653), under its title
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

/// The sheet's other terminals, one tap to show each, and New Terminal, which leaves this one open: a device
/// keeps several (James, 6653 [7829]); the sheet shows one at a time, and the iPad's tiles their own.
struct TerminalSwitchItems: View {
    @Environment(AppModel.self) private var model
    let session: TerminalSession
    let newTerminal: () -> Void

    var body: some View {
        let others = model.terminals.filter { $0 !== session && $0.isOpen }
        Section("Terminals") {
            ForEach(others) { s in
                Button { model.terminal = s } label: { Label(s.target.title, systemImage: "apple.terminal") }
            }
            if model.canOpenTerminals {
                Button(action: newTerminal) { Label("New Terminal", systemImage: "plus") }
                    .accessibilityIdentifier("terminal-new")
            }
        }
    }

    /// "Shell on mac-m4", and "+2" while two more are open
    static func title(_ session: TerminalSession, among all: [TerminalSession]) -> String {
        let more = all.filter { $0 !== session && $0.isOpen }.count
        return more == 0 ? session.target.title : "\(session.target.title)  +\(more)"
    }
}

/// Over a terminal while it isn't live: connecting and opening, why it closed with Open again and Done, or the
/// machine away. The phone's sheet and the iPad's terminal tiles both: a tile showed only the empty terminal, so a
/// shell core refused (an app not paired as a device, James, 1018 [10359]) sat there with its cursor and nothing else.
struct TerminalPhaseOverlay: View {
    @Environment(AppModel.self) private var model
    let session: TerminalSession
    var reopen: () -> Void
    var done: () -> Void

    var body: some View {
        switch session.phase {
        case .connecting, .opening:
            VStack(spacing: Space.s) {
                MarkLoader(scheme: .dark)
                if session.phase == .connecting || session.target.machine.isEmpty {
                    Text(session.phase == .connecting ? "Connecting to the board…" : "Opening…")
                        .font(.subheadline).foregroundStyle(.white.opacity(0.8))
                } else {
                    HStack(spacing: Space.xs) {             // the machine, with its state, opens it (MB-660)
                        Text("Opening on").font(.subheadline).foregroundStyle(.white.opacity(0.8))
                        RefChip(model.look(machine: session.target.machine), url: Ref.machine(session.target.machine), small: true)
                    }
                }
            }
        case .closed(let why):
            VStack(spacing: Space.m) {
                Image(systemName: "terminal").font(.largeTitle).foregroundStyle(.white.opacity(0.6))
                TerminalClosedReason(why: why).font(.subheadline)
                HStack(spacing: Space.m) {
                    Button("Open again", action: reopen)
                        .buttonStyle(.borderedProminent).tint(.white).foregroundStyle(.black)   // on the terminal's dark, in any theme
                        .accessibilityIdentifier("terminal-reopen")
                    Button("Done", action: done)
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
}
