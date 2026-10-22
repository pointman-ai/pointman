import SwiftUI
#if os(iOS)
import GameController
import UIKit
#else
import AppKit
#endif

// A screen pane's Control switch and what takes the input while it's on (EXT-60; Panes/PaneControl.swift).
// The switch sits in the pane's header (the Mac's panel strip, the iPad's tile strip), or over the picture's
// top left where there's none (a lone panel, the iPhone). On, a surface over the picture takes the pointer
// and the keys: on the Mac every click, drag, scroll and key, the person's own Control key (⌃⌘R) and Esc twice
// giving them back; on the iPad a tap is a click, a long press a right click, one finger drags and two scroll,
// and a hardware keyboard types; on the iPhone the same touches, and a field below for text. Shared with the Mac.

extension EnvironmentValues {
    /// the pane's header shows its Control switch, so the picture doesn't
    @Entry var paneControlInHeader = false
}

/// The Control switch: on asks the Mac for an hour (the node says when it holds it), off gives it back at once.
struct PaneControlSwitch: View {
    @Environment(AppModel.self) private var model
    let pane: PaneSession
    /// over the picture (white on dark), not in a header
    var overPicture = false
    /// a narrow header: its symbol only
    var compact = false

    var body: some View {
        if let control = pane.control {
            let shown = control.on || control.asking
            Button {
                Task { await model.setControl(pane, on: !shown) }
            } label: {
                HStack(spacing: Space.xs) {
                    if control.asking { ProgressView().controlSize(.mini) } else { Image(systemName: "cursorarrow.click.2") }
                    if !compact { Text(control.on && overPicture ? "Controlling" : "Control") }   // a header's stays short
                }
                .font(overPicture ? Font.callout.weight(.semibold) : Font.callout)
                .foregroundStyle(overPicture ? AnyShapeStyle(Color.white) : control.on ? AnyShapeStyle(Tone.ink)
                                 : AnyShapeStyle(HierarchicalShapeStyle.secondary))
                .padding(.horizontal, overPicture || control.on ? Space.s : 0)
                .frame(height: overPicture ? 30 : 22)
                .background {
                    if control.on { Capsule().fill(Tone.working) }
                    else if overPicture { Capsule().fill(.black.opacity(0.55)) }
                }
                .contentShape(Capsule())
                .fixedSize()                                    // never "Cont…" beside a long header
            }
            .buttonStyle(.plain)
            .clickable()
            .disabled(!pane.phase.takesInput && !shown)
            .help(Keys.shared.hint(shown ? "Give the keys back" : "Control this Mac: the pointer and keys go to it", "screen.control"))
            .accessibilityLabel(control.on ? "Controlling \(pane.machine ?? "the Mac")" : "Control")
            .accessibilityValue(control.on ? "on" : "off")
            .accessibilityHint(shown ? "Gives the keys back" : "Sends your pointer and keys to the Mac")
            .accessibilityIdentifier("pane-control")
        }
    }
}

/// Over the picture while a pane can be controlled: the switch where the header doesn't have it, the surface that
/// takes the input while it's on, a ring round the picture then, and why when it can't.
struct PaneControlLayer: View {
    @Environment(AppModel.self) private var model
    @Environment(\.paneControlInHeader) private var inHeader
    let pane: PaneSession
    let control: PaneControl
    /// the frame's size, which is aspect-fit in the view
    let picture: CGSize?
    /// how to give the keys back shows for a moment after control starts, then leaves the picture clear
    @State private var hinting = false
    static var hintFor: Duration = .seconds(5)

    var body: some View {
        GeometryReader { geo in
            ZStack {
                if control.on, let picture {
                    RemoteSurface(pane: pane, picture: picture, on: control.on) {
                        Task { await model.setControl(pane, on: false) }
                    }
                    Rectangle()
                        .strokeBorder(Tone.working, lineWidth: 2)
                        .frame(width: RemotePicture.rect(in: geo.size, picture: picture).width,
                               height: RemotePicture.rect(in: geo.size, picture: picture).height)
                        .allowsHitTesting(false)
                }
                if !inHeader {
                    PaneControlSwitch(pane: pane, overPicture: true)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                        .padding(Space.s)
                }
                if let words = control.problem ?? (control.on && hinting ? hint : nil) {
                    Text(words)
                        .font(.callout).foregroundStyle(.white.opacity(0.9))
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, Space.m).padding(.vertical, Space.xs)
                        .background(.black.opacity(0.65), in: Capsule())
                        .padding(Space.m)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
                        .allowsHitTesting(false)
                        .accessibilityIdentifier(control.problem != nil ? "pane-control-problem" : "pane-control-hint")
                        .transition(.opacity)
                }
            }
        }
        .animation(.smooth(duration: 0.2), value: control.problem)
        .animation(.smooth(duration: 0.3), value: hinting)
        .task(id: control.on) {
            hinting = control.on
            guard control.on else { return }
            try? await Task.sleep(for: Self.hintFor)
            if !Task.isCancelled { hinting = false }
        }
    }

    /// how to give it back, while it's on
    private var hint: String? {
        #if os(macOS)
        let key = Keys.shared.symbols("screen.control")
        return "Controlling \(pane.machine ?? "the Mac") · \(key.isEmpty ? "" : "\(key) or ")Esc twice gives the keys back"
        #else
        return nil
        #endif
    }
}

extension AppModel {
    /// the open pane a panel shows, when it's an extension's: the one in its slot, else one open for the same view
    func shownPane(_ panel: Panel?) -> PaneSession? {
        guard let panel, let r = panel.content?.pane?.request() else { return nil }
        if let s = paneHub?.session(panel.id), s.request == r { return s }
        return paneHub?.panes.values.first { $0.request == r }
    }
}

/// A key that gives the keys back.
enum RemoteGiveBack {
    /// the person's Control key (keys.toml `screen.control`, ⌃⌘R by default)
    static func isControlKey(_ stroke: KeyStroke?) -> Bool {
        guard let stroke else { return false }
        return Keys.shared.keys("screen.control").contains { $0.single == stroke }
    }
}

/// What's held down on the Mac (keys, a button), so giving the keys back lets them all go first: ⌃⌘R's own
/// ⌃ and ⌘ were sent down before its R.
struct RemoteHeld {
    private(set) var keys: [Int] = []
    private(set) var button: (RemoteEvent.Button, CGPoint)?

    mutating func key(_ code: Int, down: Bool) {
        keys.removeAll { $0 == code }
        if down { keys.append(code) }
    }

    mutating func press(_ b: RemoteEvent.Button, at p: CGPoint) { button = (b, p) }
    mutating func release() { button = nil }

    /// ups for everything still down, newest first
    mutating func letGo() -> [RemoteEvent] {
        var out: [RemoteEvent] = []
        if let b = button { out.append(.pointer(x: b.1.x, y: b.1.y, phase: .up, button: b.0, clicks: 1)) }
        out += keys.reversed().map { .key(code: $0, chars: "", mods: [], down: false) }
        keys = []
        button = nil
        return out
    }
}

#if os(macOS)
/// The Mac's surface: an AppKit view over the picture that takes every mouse event and, as first responder,
/// every key (PanelKeys hands it the window's keys first, so no menu or panel key takes one).
struct RemoteSurface: NSViewRepresentable {
    let pane: PaneSession
    let picture: CGSize
    let on: Bool
    let giveBack: () -> Void

    func makeNSView(context: Context) -> RemoteCaptureView { RemoteCaptureView() }

    func updateNSView(_ view: RemoteCaptureView, context: Context) {
        view.pane = pane
        view.picture = picture
        view.giveBack = giveBack
        view.capture(on)
    }

    static func dismantleNSView(_ view: RemoteCaptureView, coordinator: ()) { view.capture(false) }
}

final class RemoteCaptureView: NSView {
    weak var pane: PaneSession?
    var picture: CGSize = .zero
    var giveBack: () -> Void = {}
    private(set) var capturing = false
    private var escape = EscapeTwice()
    private var held = RemoteHeld()
    /// a ⌘V turned into text: its V's up stays here
    private var pasted = false
    /// this Mac's text to paste there (a test's stand-in)
    var pasteboard: () -> String? = { NSPasteboard.general.string(forType: .string) }
    private var tracking: NSTrackingArea?

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { capturing }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { capturing ? super.hitTest(point) : nil }

    func capture(_ on: Bool) {
        guard on != capturing else { return }
        if !on { letGo() }
        capturing = on
        if on {
            window?.makeFirstResponder(self)
        } else if window?.firstResponder === self {
            window?.makeFirstResponder(nil)
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if capturing { window?.makeFirstResponder(self) }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect], owner: self)
        addTrackingArea(area)
        tracking = area
    }

    // MARK: the pointer

    private func spot(_ event: NSEvent, clamped: Bool = false) -> CGPoint? {
        RemotePicture.point(convert(event.locationInWindow, from: nil), in: bounds.size, picture: picture, clamped: clamped)
    }

    private func send(_ event: RemoteEvent) { pane?.sendRemote(event) }

    override func mouseMoved(with event: NSEvent) {
        guard capturing, let p = spot(event) else { return }
        send(.pointer(x: p.x, y: p.y, phase: .move))
    }

    override func mouseDragged(with event: NSEvent) { dragged(event) }
    override func rightMouseDragged(with event: NSEvent) { dragged(event) }

    private func dragged(_ event: NSEvent) {
        guard capturing, held.button != nil, let p = spot(event, clamped: true) else { return }
        held.press(held.button?.0 ?? .left, at: p)
        send(.pointer(x: p.x, y: p.y, phase: .move))
    }

    override func mouseDown(with event: NSEvent) { pressed(event, .left) }
    override func rightMouseDown(with event: NSEvent) { pressed(event, .right) }
    override func mouseUp(with event: NSEvent) { released(event) }
    override func rightMouseUp(with event: NSEvent) { released(event) }

    private func pressed(_ event: NSEvent, _ button: RemoteEvent.Button) {
        guard capturing else { return }
        window?.makeFirstResponder(self)                    // a click on the picture brings the keys back to it
        guard let p = spot(event) else { return }           // in the black beside it: nothing
        held.press(button, at: p)
        send(.pointer(x: p.x, y: p.y, phase: .down, button: button, clicks: event.clickCount, mods: Self.mods(event.modifierFlags)))
    }

    private func released(_ event: NSEvent) {
        guard capturing, let down = held.button else { return }
        let p = spot(event, clamped: true) ?? down.1
        held.release()
        send(.pointer(x: p.x, y: p.y, phase: .up, button: down.0, clicks: event.clickCount, mods: Self.mods(event.modifierFlags)))
    }

    override func scrollWheel(with event: NSEvent) {
        guard capturing, let p = spot(event) else { return }
        let lines: CGFloat = event.hasPreciseScrollingDeltas ? 1 : 10        // a wheel's lines, as about 10 pixels each
        send(.scroll(dx: RemotePicture.pixels(event.scrollingDeltaX * lines, in: bounds.size, picture: picture),
                     dy: RemotePicture.pixels(event.scrollingDeltaY * lines, in: bounds.size, picture: picture), x: p.x, y: p.y))
    }

    // MARK: the keys

    static func mods(_ flags: NSEvent.ModifierFlags) -> [String] {
        RemoteMods.names(cmd: flags.contains(.command), opt: flags.contains(.option), ctrl: flags.contains(.control),
                         shift: flags.contains(.shift))
    }

    override func keyDown(with event: NSEvent) { key(event, down: true) }
    override func keyUp(with event: NSEvent) { key(event, down: false) }

    /// a window that isn't the main one (PanelKeys hands the main one's keys to keyDown first)
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard capturing, window?.firstResponder === self, event.type == .keyDown else { return super.performKeyEquivalent(with: event) }
        key(event, down: true)
        return true
    }

    /// One key, down or up. The Control key and Esc twice give the keys back; ⌘V pastes this Mac's text there.
    func key(_ event: NSEvent, down: Bool) {
        guard capturing else { return }
        let code = Int(event.keyCode)
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if down, RemoteGiveBack.isControlKey(KeyStroke(event: event)) {
            handBack()
            return
        }
        if down, code == RemoteKeyCodes.escape {
            if escape.press(at: event.timestamp) {
                handBack()
                return
            }
        } else if down {
            escape.other()
        }
        if code == Self.v, flags.intersection([.command, .option, .control]) == .command {
            if down, let text = pasteboard(), !text.isEmpty {
                pasted = true
                send(.text(text))
                return
            }
            if !down, pasted {
                pasted = false
                return
            }
        }
        held.key(code, down: down)
        send(.key(code: code, chars: event.characters ?? "", mods: Self.mods(flags), down: down))
    }

    /// a modifier on its own, down or up, so a ⇧-click or a ⌘-drag holds it on the Mac too
    override func flagsChanged(with event: NSEvent) {
        guard capturing, let flag = Self.modifierKeys[Int(event.keyCode)] else { return }
        let code = Int(event.keyCode), down = event.modifierFlags.contains(flag)
        held.key(code, down: down)
        send(.key(code: code, chars: "", mods: Self.mods(event.modifierFlags), down: down))
    }

    /// everything still down goes up on the Mac, before control ends
    private func letGo() {
        for e in held.letGo() { send(e) }
        pane?.remotePacer?.flush()
    }

    /// The keys given back by a key: what's held lets go, and nothing more is taken from now (that key's own up
    /// stays here), before the switch even hears it.
    private func handBack() {
        letGo()
        capturing = false
        if window?.firstResponder === self { window?.makeFirstResponder(nil) }
        giveBack()
    }

    static let v = 0x09
    static let modifierKeys: [Int: NSEvent.ModifierFlags] = [0x38: .shift, 0x3C: .shift, 0x3B: .control, 0x3E: .control,
                                                             0x3A: .option, 0x3D: .option, 0x37: .command, 0x36: .command,
                                                             0x39: .capsLock]
}
#else
/// The iPad's and iPhone's surface: touches as clicks, drags and scrolls, a trackpad's pointer as moves, and a
/// hardware keyboard's keys.
struct RemoteSurface: UIViewRepresentable {
    let pane: PaneSession
    let picture: CGSize
    let on: Bool
    let giveBack: () -> Void

    func makeUIView(context: Context) -> RemoteTouchView { RemoteTouchView() }

    func updateUIView(_ view: RemoteTouchView, context: Context) {
        view.pane = pane
        view.picture = picture
        view.giveBack = giveBack
        view.capture(on)
    }

    static func dismantleUIView(_ view: RemoteTouchView, coordinator: ()) { view.capture(false) }
}

final class RemoteTouchView: UIView {
    weak var pane: PaneSession?
    var picture: CGSize = .zero
    var giveBack: () -> Void = {}
    private(set) var capturing = false
    private var taps = TapCount()
    private var escape = EscapeTwice()
    private var held = RemoteHeld()
    /// how far the two fingers had gone, at the last scroll sent
    private var scrollSoFar = CGPoint.zero

    override init(frame: CGRect) {
        super.init(frame: frame)
        isMultipleTouchEnabled = true
        let tap = UITapGestureRecognizer(target: self, action: #selector(tapped(_:)))
        let right = UITapGestureRecognizer(target: self, action: #selector(rightTapped(_:)))
        right.buttonMaskRequired = .secondary                 // a trackpad's or mouse's right button
        let long = UILongPressGestureRecognizer(target: self, action: #selector(pressedLong(_:)))
        long.minimumPressDuration = 0.5
        tap.require(toFail: long)
        let drag = UIPanGestureRecognizer(target: self, action: #selector(dragged(_:)))
        drag.maximumNumberOfTouches = 1
        let scroll = UIPanGestureRecognizer(target: self, action: #selector(scrolled(_:)))
        scroll.minimumNumberOfTouches = 2
        scroll.allowedScrollTypesMask = .all                  // a trackpad's two fingers, a mouse's wheel
        let hover = UIHoverGestureRecognizer(target: self, action: #selector(hovered(_:)))
        for g in [tap, right, long, drag, scroll, hover] as [UIGestureRecognizer] { addGestureRecognizer(g) }
        accessibilityIdentifier = "pane-control-surface"
    }

    required init?(coder: NSCoder) { nil }

    func capture(_ on: Bool) {
        guard on != capturing else { return }
        if !on { letGo() }
        capturing = on
        if on { DispatchQueue.main.async { [weak self] in _ = self?.becomeFirstResponder() } } else { _ = resignFirstResponder() }
    }

    override var canBecomeFirstResponder: Bool { capturing }
    override func didMoveToWindow() {
        super.didMoveToWindow()
        if capturing, window != nil { _ = becomeFirstResponder() }
    }

    // MARK: touches

    private func spot(_ p: CGPoint, clamped: Bool = false) -> CGPoint? {
        RemotePicture.point(p, in: bounds.size, picture: picture, clamped: clamped)
    }

    private func send(_ event: RemoteEvent) { pane?.sendRemote(event) }

    /// a click: there, down and up, counted as the Mac counts double clicks
    func click(at location: CGPoint, button: RemoteEvent.Button = .left, time: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        guard capturing, let p = spot(location) else { return }
        let n = button == .left ? taps.tap(at: location, time: time) : 1
        send(.pointer(x: p.x, y: p.y, phase: .move))
        send(.pointer(x: p.x, y: p.y, phase: .down, button: button, clicks: n))
        send(.pointer(x: p.x, y: p.y, phase: .up, button: button, clicks: n))
    }

    @objc private func tapped(_ g: UITapGestureRecognizer) { click(at: g.location(in: self)) }
    @objc private func rightTapped(_ g: UITapGestureRecognizer) { click(at: g.location(in: self), button: .right) }

    @objc private func pressedLong(_ g: UILongPressGestureRecognizer) {
        if g.state == .began { click(at: g.location(in: self), button: .right) }
    }

    /// one finger (or a trackpad's click held): down where it starts, moves, up where it ends
    @objc private func dragged(_ g: UIPanGestureRecognizer) {
        guard capturing else { return }
        let at = g.location(in: self)
        switch g.state {
        case .began:
            let start = CGPoint(x: at.x - g.translation(in: self).x, y: at.y - g.translation(in: self).y)
            guard let p = spot(start) else { return }
            held.press(.left, at: p)
            send(.pointer(x: p.x, y: p.y, phase: .move))
            send(.pointer(x: p.x, y: p.y, phase: .down, button: .left, clicks: 1))
            if let q = spot(at, clamped: true) { send(.pointer(x: q.x, y: q.y, phase: .move)) }
        case .changed:
            guard held.button != nil, let p = spot(at, clamped: true) else { return }
            held.press(.left, at: p)
            send(.pointer(x: p.x, y: p.y, phase: .move))
        default:
            guard let down = held.button else { return }
            let p = spot(at, clamped: true) ?? down.1
            held.release()
            send(.pointer(x: p.x, y: p.y, phase: .up, button: .left, clicks: 1))
        }
    }

    /// two fingers: a scroll by what they moved since last, where they are (fingers going down scroll up)
    @objc private func scrolled(_ g: UIPanGestureRecognizer) {
        guard capturing else { return }
        if g.state == .began { scrollSoFar = .zero }
        let t = g.translation(in: self)
        let d = CGPoint(x: t.x - scrollSoFar.x, y: t.y - scrollSoFar.y)
        scrollSoFar = t
        guard g.state == .began || g.state == .changed, d != .zero, let p = spot(g.location(in: self), clamped: true) else { return }
        send(.scroll(dx: RemotePicture.pixels(d.x, in: bounds.size, picture: picture),
                     dy: RemotePicture.pixels(d.y, in: bounds.size, picture: picture), x: p.x, y: p.y))
    }

    @objc private func hovered(_ g: UIHoverGestureRecognizer) {
        guard capturing, g.state == .began || g.state == .changed, let p = spot(g.location(in: self)) else { return }
        send(.pointer(x: p.x, y: p.y, phase: .move))
    }

    // MARK: a hardware keyboard

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        let rest = presses.filter { !take($0, down: true) }
        if !rest.isEmpty { super.pressesBegan(rest, with: event) }
    }

    override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        let rest = presses.filter { !take($0, down: false) }
        if !rest.isEmpty { super.pressesEnded(rest, with: event) }
    }

    override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        let rest = presses.filter { !take($0, down: false) }
        if !rest.isEmpty { super.pressesCancelled(rest, with: event) }
    }

    /// true when it went to the Mac (or gave the keys back)
    private func take(_ press: UIPress, down: Bool) -> Bool {
        guard capturing, let key = press.key else { return false }
        return self.key(hid: key.keyCode.rawValue, chars: key.characters, plain: key.charactersIgnoringModifiers,
                        flags: key.modifierFlags, down: down, time: press.timestamp)
    }

    /// One key, as macOS's code: the Control key (⌃⌘R) and Esc twice give the keys back.
    @discardableResult
    func key(hid: Int, chars: String, plain: String, flags: UIKeyModifierFlags, down: Bool, time: TimeInterval) -> Bool {
        guard capturing, let code = RemoteKeyCodes.mac(hid: hid) else { return false }
        if down, RemoteGiveBack.isControlKey(Self.stroke(plain: plain, flags: flags)) {
            handBack()
            return true
        }
        if down, code == RemoteKeyCodes.escape {
            if escape.press(at: time) {
                handBack()
                return true
            }
        } else if down {
            escape.other()
        }
        held.key(code, down: down)
        send(.key(code: code, chars: chars, mods: Self.mods(flags), down: down))
        return true
    }

    static func mods(_ flags: UIKeyModifierFlags) -> [String] {
        RemoteMods.names(cmd: flags.contains(.command), opt: flags.contains(.alternate), ctrl: flags.contains(.control),
                         shift: flags.contains(.shift))
    }

    static func stroke(plain: String, flags: UIKeyModifierFlags) -> KeyStroke? {
        var m: KeyStroke.Modifiers = []
        if flags.contains(.control) { m.insert(.ctrl) }
        if flags.contains(.alternate) { m.insert(.opt) }
        if flags.contains(.shift) { m.insert(.shift) }
        if flags.contains(.command) { m.insert(.cmd) }
        return KeyStroke(m, plain.lowercased())
    }

    private func letGo() {
        for e in held.letGo() { send(e) }
        pane?.remotePacer?.flush()
    }

    /// given back by a key: what's held lets go, and nothing more is taken (that key's own up stays here)
    private func handBack() {
        letGo()
        capturing = false
        _ = resignFirstResponder()
        giveBack()
    }
}

/// The iPhone's (and a keyboardless iPad's) field while it's on: what's typed goes as `text` with Send, and ⏎ and ⌫
/// go as keys.
struct RemoteTextBar: View {
    let pane: PaneSession
    @State private var text = ""
    @FocusState private var typing: Bool

    /// a phone, or an iPad with no keyboard attached
    @MainActor static var wanted: Bool { UIDevice.current.userInterfaceIdiom == .phone || GCKeyboard.coalesced == nil }

    var body: some View {
        HStack(spacing: Space.s) {
            TextField("Type on \(pane.machine ?? "the Mac")", text: $text)
                .textFieldStyle(.roundedBorder)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .submitLabel(.send)
                .focused($typing)
                .onSubmit(sendText)
                .accessibilityIdentifier("pane-control-text")
            Button("Send", action: sendText)
                .disabled(text.isEmpty)
                .accessibilityIdentifier("pane-control-send")
            key("return", code: 0x24, chars: "\r", label: "Return")
            key("delete.left", code: 0x33, chars: "\u{7f}", label: "Delete")
        }
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .background(.bar)
    }

    private func sendText() {
        guard !text.isEmpty else { return }
        pane.sendRemote(.text(text))
        text = ""
    }

    private func key(_ symbol: String, code: Int, chars: String, label: String) -> some View {
        Button {
            pane.sendRemote(.key(code: code, chars: chars, mods: [], down: true))
            pane.sendRemote(.key(code: code, chars: chars, mods: [], down: false))
        } label: {
            Image(systemName: symbol).frame(width: 36, height: 32)
        }
        .buttonStyle(.bordered)
        .accessibilityLabel(label)
    }
}
#endif
