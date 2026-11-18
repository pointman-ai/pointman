import AppKit
import GhosttyTerminal
import SwiftUI

// The window's keys, every one yours to change (keys.toml, Settings › Keys; James, thread 5827 [6735],
// [6771]). The menus show each action's first one-press key; in the main window this monitor does them all,
// before the menus, sequences too (⌃W then h waits a second for its h). The `several` actions' keys (the
// panel arrows, ⌘[ ⌘], ⌘W, …) act only while there's more than one panel, so with one panel ⌥⌘↑ still
// selects a post and ⌘W still closes the window. A terminal with the focus keeps every key without ⌘ but
// the ones you set yourself, as in Ghostty: ⌃W, ⌃C and ⌃H are its shell's and Neovim's, your ⌥H is yours
// (James, thread 1018 [7106]). A click anywhere in a panel focuses it.

@MainActor
enum PanelKeys {
    /// each panel's room in the window's content (top-left origin), from PanelsView
    static var frames: [UUID: CGRect] = [:] {
        didSet {
            guard frames != oldValue else { return }
            PanelTopsHeld.update(window)
            PanelPickup.update(window)
        }
    }

    private static var installed = false
    private static var holding: Task<Void, Never>?
    private static var navigator: (() -> Navigator?)?

    static func install(_ model: @escaping () -> AppModel?, nav: @escaping () -> Navigator?) {
        guard !installed else { return }
        installed = true
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            // a screen pane controlling its Mac takes every key, past the menus too (EXT-60): it gives them back itself
            if let surface = event.window?.firstResponder as? RemoteCaptureView, surface.capturing {
                surface.key(event, down: true)
                return nil
            }
            guard let model = model(), let nav = nav(), isMain(event.window) else { return event }
            return key(event, MacActions(model: model, nav: nav)) ? nil : event
        }
        // ⌘ held on its own for a moment: the panel keys show (with one panel, the ones that split it);
        // anything else hides them, as does leaving the app with ⌘ still down (⌘Tab)
        NSEvent.addLocalMonitorForEvents(matching: [.flagsChanged, .keyDown]) { event in
            guard let panels = nav()?.panels else { return event }
            let flags = event.modifierFlags.intersection([.command, .option, .control, .shift])
            holding?.cancel()
            if event.type == .flagsChanged, flags == .command, isMain(event.window) {
                holding = Task { @MainActor in
                    try? await Task.sleep(for: .milliseconds(700))
                    if !Task.isCancelled { panels.showingKeys = true }
                }
            } else if panels.showingKeys {
                panels.showingKeys = false
            }
            return event
        }
        navigator = nav
        NotificationCenter.default.addObserver(forName: NSApplication.didResignActiveNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated {
                Keys.shared.dropPending()
                holding?.cancel()
                if let panels = navigator?()?.panels, panels.showingKeys { panels.showingKeys = false }
            }
        }
        // In a panel split with a side thread, the half clicked takes the keys (James, thread 649 [18017])
        // A press handed back by PanelPickup was focused as it came: it goes straight to the views; so does one zoomed
        // (ZoomedClicks moved it, or it's AppKit's copy of one), which was focused where it was pressed
        NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { event in
            guard let nav = nav(), !PanelPickup.passes(event), !ZoomedClicks.isMoved(event) else { return event }
            focus(event, nav: nav, model: model())
            return PanelPickup.down(event, nav: nav)
        }
        PanelPickup.install(nav: nav)
        HeaderPassThrough.install()
    }

    private static func focus(_ event: NSEvent, nav: Navigator, model: AppModel?) {
        guard !nav.panels.isSingle || !nav.panels.sides.isEmpty, isMain(event.window),
              let hit = panel(at: event.locationInWindow, in: event.window) else { return }
        nav.keysLeaveParts()                 // a click in a panel takes the mark from the sidebar or the list (MB-736)
        let panels = nav.panels
        if panels.sides.side(in: hit) != nil, let f = frames[hit], let p = point(event.locationInWindow, in: event.window) {
            // the panel's body, under its strip when there's one, halved as SideSplitView halves it
            let strip: CGFloat = !panels.isSingle && (model?.config ?? AppConfig()).panesBar == .always ? 30 : 0
            let body = CGRect(x: f.minX, y: f.minY + strip, width: f.width, height: max(0, f.height - strip))
            panels.focus(hit, side: SideSplit.halves(body, share: SideSplit.share(SideSplit.axis(body.size))).side.contains(p))
        } else {
            panels.focus(hit)
        }
    }

    /// The panel at a point in the window (its own coordinates): the frames are the zoomed content's (AppZoom), in
    /// its own points.
    static func panel(at point: NSPoint, in window: NSWindow?) -> UUID? {
        guard let p = self.point(point, in: window) else { return nil }
        return frames.first(where: { $0.value.contains(p) })?.key
    }

    /// A point in the window (its own coordinates) in the panels' frames' space: the zoomed content's, top-left origin.
    static func point(_ point: NSPoint, in window: NSWindow?) -> CGPoint? {
        guard let content = AppZoom.content(in: window) ?? window?.contentView else { return nil }
        var p = content.convert(point, from: nil)
        if !content.isFlipped { p.y = content.bounds.height - p.y }
        return p
    }

    /// The window the panels are in (the key window is another while Settings has the keys).
    static var window: NSWindow? { NSApp.windows.first { $0.identifier?.rawValue.hasPrefix("main") == true } }

    static func isMain(_ window: NSWindow?) -> Bool {
        guard let window, window.attachedSheet == nil else { return false }
        return window.identifier?.rawValue.hasPrefix("main") == true
    }

    private static func key(_ event: NSEvent, _ act: MacActions) -> Bool {
        let panels = act.nav.panels
        if event.keyCode == 53, panels.moving.panel != nil {         // esc: the panel being dragged stays put
            withAnimation(.snappy(duration: 0.2)) { panels.moving.cancel() }
            return true
        }
        let keys = Keys.shared
        let waiting = keys.waiting(in: "window")
        let flags = event.modifierFlags
        if !waiting, instructions(event, act.nav) { return true }
        if !waiting, flags.isDisjoint(with: [.command, .option, .control]), pickNumber(event, panels.focused) { return true }
        // what you type goes on unasked, unless it's a sequence's next press or an F key
        if flags.isDisjoint(with: [.command, .option, .control]), !waiting, !isFunctionKey(event.keyCode) { return false }
        guard let stroke = KeyStroke(event: event) else { return false }
        let terminal = event.window?.firstResponder is AppTerminalView
        switch keys.feed(stroke, scope: "window", several: panels.several, terminal: terminal) {
        case .pass:
            guard terminal, !stroke.modifiers.contains(.cmd) else { return false }
            // the terminal's, past the menus too (⌃` and ⌃C have items)
            event.window?.firstResponder?.keyDown(with: event)
            return true
        case .hold: return true
        case .act(let id):
            guard act.can(id) else {                                      // a sequence's last press is spent either way
                Perf.mark("KEYS \(id): not now")
                return waiting
            }
            let done = act.run(id)
            Perf.mark("KEYS \(id): \(done ? "done" : "nothing to do")")
            return done || waiting
        }
    }

    /// A digit for the focused panel's numbered picker (What goes here?, Open a terminal; KeyPickerNumbers): its row,
    /// while the keys are in that panel, in its field or nowhere in particular, never in a field elsewhere (the
    /// sidebar's search, another panel's reply box).
    private static func pickNumber(_ event: NSEvent, _ focused: UUID) -> Bool {
        guard let n = Int(event.charactersIgnoringModifiers ?? ""), (1...9).contains(n),
              let picker = KeyPickerNumbers.pickers[focused] else { return false }
        if let typing = event.window?.firstResponder as? NSText {
            let r = typing.convert(typing.bounds, to: nil)
            guard panel(at: NSPoint(x: r.midX, y: r.midY), in: event.window) == focused else { return false }
        }
        return picker.pick(n)
    }

    /// The focused panel's instructions (FLOW-4; keys.toml's instructions.*): Esc puts them away and ⌘↩ is Done, while
    /// that panel has the keys (not the sidebar or the list). Typing there, in a reply box or a terminal, Esc stays
    /// theirs; ⌘↩ never types, so it's Done there too, but never from a field in another panel.
    private static func instructions(_ event: NSEvent, _ nav: Navigator) -> Bool {
        let panels = nav.panels, hidden = PaneInstructionsHidden.shared
        guard nav.keysIn == nil, let panel = panels.focusedPanel, let shown = hidden.shown(panel),
              let stroke = KeyStroke(event: event) else { return false }
        let responder = event.window?.firstResponder
        if Navigator.typing {
            guard stroke.modifiers.contains(.cmd), let view = responder as? NSView else { return false }
            let r = view.convert(view.bounds, to: nil)
            guard self.panel(at: NSPoint(x: r.midX, y: r.midY), in: event.window) == panel.id else { return false }
        }
        switch Keys.shared.feed(stroke, scope: "instructions") {
        case .act("instructions.done"):
            withAnimation(.snappy(duration: 0.2)) { panels.set(panel.id, content: panel.content?.withoutInstructions) }
        case .act("instructions.hide"):
            withAnimation(.snappy(duration: 0.2)) { hidden.hide(panel.id, shown) }
        case .hold: return true
        case .act, .pass: return false
        }
        return true
    }

    private static func isFunctionKey(_ code: UInt16) -> Bool {
        [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111].contains(code)
    }
}

/// A panel picked up by its top (MB-645; James, 1018 [21907]: "there are many panels that I cannot drag for some reason -
/// can we standardise and fix please. I can't drag pinned or live trace panels"). A plain left press in a panel's top
/// 30 points (its strip's place, whether the strip's shown, shows on hover or is hidden) that moves 4 points picks the
/// panel up, whatever's drawn there: the press is read here, before any view has it. The strip's and the band's own
/// SwiftUI drags never saw a press that a list (an AppKit table), a terminal, a selectable text or a view that takes the
/// keys kept, nor one on a strip the body's scroll views reached up over in the window's header (1018 [21925]). A press
/// that doesn't move goes to the view under it as it's let go, down and up, so clicks and double-clicks there work as
/// they did. Straight to the views, never held: what acts on a press (the strip's buttons and menu, an AppKit control:
/// a picker, a menu, a button, a field you type in), a press with ⌥ (the content's own drag: a terminal's top rows, a
/// list's first row out; loupe, [21927]), any but a plain left press, and every press while nothing can move (one
/// panel, or one zoomed).
@MainActor
enum PanelPickup {
    /// how far down a panel's top a press picks it up: the strip's height
    static let band: CGFloat = 30
    /// what the band's tooltip says
    static let tip = "Drag to move this panel · ⌥-drag for what's under it"
    /// where each panel's strip has its buttons and menu, from the panel's top left (PanelsView): a press there is
    /// theirs while the strip shows. Kept as last said, not taken away as a strip goes: the panels' views are made
    /// again now and then, the new strips there before the old ones go, and the old ones going emptied it
    static var controls: [UUID: CGRect] = [:]
    /// the panels' bar (`app.panes.bar`; PanelsView sets it, .hidden with one panel)
    static var bar: AppConfig.Bar = .hidden {
        didSet { if bar != oldValue { update(PanelKeys.window) } }
    }
    /// the panels the pointer's near the top of, their hover bars showing (PanelsView)
    static var near: Set<UUID> = []

    private struct Press {
        let down: NSEvent
        let panel: UUID
        /// where it was pressed, in PanelKeys.frames' space
        let from: CGPoint
        var moving = false
    }
    private static var press: Press?
    /// a press and its release handed back to the views, each let through once
    private static var passing: [NSEvent] = []
    private static var installed = false
    private static var navigator: (() -> Navigator?)?

    static func install(nav: @escaping () -> Navigator?) {
        guard !installed else { return }
        installed = true
        navigator = nav
        NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDragged, .leftMouseUp]) { event in
            guard !passes(event), !ZoomedClicks.isMoved(event), let held = press, let nav = nav() else { return event }
            return moved(event, held, nav.panels)
        }
    }

    /// One of the press and release handed back: it goes to the views as it is. They stay handed back till the next
    /// press, so a monitor that asks after this one's seen them (`holds`) hears the same: AppKit doesn't keep the
    /// monitors in one order (RowClicks' ran before PanelKeys' on one press and after it on the next).
    static func passes(_ event: NSEvent) -> Bool {
        passing.contains { same($0, event) }
    }

    private static func same(_ a: NSEvent, _ b: NSEvent) -> Bool {
        a.type == b.type && a.timestamp == b.timestamp && a.windowNumber == b.windowNumber && a.locationInWindow == b.locationInWindow
    }

    /// Whether this press is one PanelPickup holds, for the app's other monitors that take presses (a list row's click,
    /// ThreadListView's): one added after PanelKeys' ran before it (keys-smoke's paneldrag, Pinned's first row), so they
    /// leave it these. Not one handed back: that one's theirs.
    static func holds(_ event: NSEvent) -> Bool {
        guard let nav = navigator?(), !passing.contains(where: { same($0, event) }) else { return false }
        return holdable(event, nav: nav) != nil
    }

    /// A press: held (nil) when it's a plain left one in a panel's top band, over nothing that acts on a press.
    static func down(_ event: NSEvent, nav: Navigator) -> NSEvent? {
        press = nil
        passing.removeAll()                          // the last one handed back is the views' now
        guard let (id, from) = holdable(event, nav: nav) else { return event }
        press = Press(down: event, panel: id, from: from)
        return nil
    }

    /// The panel a press would pick up, and where it was pressed in PanelKeys.frames' space.
    private static func holdable(_ event: NSEvent, nav: Navigator) -> (UUID, CGPoint)? {
        guard event.type == .leftMouseDown, let window = event.window, PanelKeys.isMain(window),
              let id = pickable(event, panels: nav.panels),
              !takesPress(ZoomedClicks.target(at: event.locationInWindow, in: window)),
              let from = PanelKeys.point(event.locationInWindow, in: window) else { return nil }
        return (id, from)
    }

    /// The panel whose band a press is in, when it can move: a plain left press, several panels, none zoomed, and not
    /// on its strip's buttons.
    static func pickable(_ event: NSEvent, panels: Panels) -> UUID? {
        guard event.type == .leftMouseDown, event.modifierFlags.intersection([.command, .control, .option, .shift]).isEmpty,
              panels.count > 1, panels.zoomed == nil, let p = PanelKeys.point(event.locationInWindow, in: event.window),
              let (id, f) = PanelKeys.frames.first(where: { $0.value.contains(p) }), p.y - f.minY < band else { return nil }
        if stripShows(id, panels), let c = controls[id], c.contains(CGPoint(x: p.x - f.minX, y: p.y - f.minY)) { return nil }
        return id
    }

    /// Whether a panel's strip is on screen: always, or on hover while the pointer's near (an empty panel's always).
    private static func stripShows(_ id: UUID, _ panels: Panels) -> Bool {
        switch bar {
        case .always: true
        case .hover: near.contains(id) || panels.tree.panel(id)?.content == nil || panels.moving.panel == id
        case .hidden: false
        }
    }

    /// Whether the view hit acts on a press itself: an AppKit control (a picker, a segmented control, a pop-up or pull-down
    /// menu, a button, a slider) or text you type in. A list is a control to AppKit, and text you can only select is
    /// read; both are the band's.
    static func takesPress(_ hit: NSView?) -> Bool {
        for view in [hit, hit?.superview].compactMap({ $0 }) {
            if let text = view as? NSTextView { return text.isEditable }
            if let field = view as? NSTextField { return field.isEditable }
            if view is NSTableView { return false }
            if view is NSControl { return true }
        }
        return false
    }

    /// A point in PanelKeys.frames' space in the panels' own (PanelsView's, where Panels.moving has them).
    private static func inPanels(_ p: CGPoint, _ id: UUID, _ panels: Panels) -> CGPoint {
        guard let window = PanelKeys.frames[id], let own = panels.moving.frames[id] else { return p }
        return CGPoint(x: p.x - window.minX + own.minX, y: p.y - window.minY + own.minY)
    }

    /// The held press's drag (it picks the panel up once it's 4 points from where it began) and its release (the
    /// panel let go, or the press and release handed to the views).
    private static func moved(_ event: NSEvent, _ held: Press, _ panels: Panels) -> NSEvent? {
        let p = PanelKeys.point(event.locationInWindow, in: held.down.window) ?? held.from
        if event.type == .leftMouseDragged {
            guard held.moving || hypot(p.x - held.from.x, p.y - held.from.y) >= 4 else { return nil }
            press?.moving = true
            guard panels.zoomed == nil else { return nil }
            panels.moving.drag(held.panel, from: inPanels(held.from, held.panel, panels), to: inPanels(p, held.panel, panels))
            return nil
        }
        press = nil
        if held.moving {
            // one Esc stopped still ends
            if panels.moving.panel == held.panel || panels.moving.stopped { panels.letGo(held.panel) }
        } else {
            passing = [held.down, event]
            NSApp.postEvent(event, atStart: true)
            NSApp.postEvent(held.down, atStart: true)
        }
        return nil
    }

    // MARK: the band's tooltip

    /// A view over a panel's band with the tooltip, taking no click.
    private final class Tip: NSView {
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
    }
    private static var tips: [Tip] = []

    /// The tooltips over each panel's band with the bar hidden, from the panels' frames (PanelKeys), and the strips'
    /// buttons of panels that are gone let go of: in the window's zoom
    /// box over the content's host, not in it, so SwiftUI's own tooltips stay its own (ZoomedClicks looks through them).
    static func update(_ window: NSWindow?) {
        guard let window, let content = AppZoom.content(in: window), let box = content.superview as? ZoomBox else { return }
        controls = controls.filter { PanelKeys.frames[$0.key] != nil || PanelKeys.frames.count == 1 }   // a closed panel's go
        // with the bar hidden, nothing there shows a panel can be moved: the band says so
        let rects: [NSRect] = bar == .hidden && PanelKeys.frames.count > 1 ? PanelKeys.frames.values.map { f in
            var r = CGRect(x: f.minX, y: f.minY, width: f.width, height: min(band, f.height))
            if !content.isFlipped { r.origin.y = content.bounds.height - r.maxY }
            return box.convert(content.convert(r, to: nil), from: nil)
        } : []
        while tips.count > rects.count { tips.removeLast().removeFromSuperview() }
        for (i, r) in rects.enumerated() {
            if i == tips.count {
                let tip = Tip(frame: r)
                tip.toolTip = Self.tip
                tips.append(tip)
            }
            if tips[i].superview !== box { box.addSubview(tips[i], positioned: .above, relativeTo: content) }
            if tips[i].frame != r { tips[i].frame = r }
        }
    }
}

/// Several panels go up into the window's header (PanelsView; James, thread 5827 [6509]), under the toolbar's part
/// over the right column. That part keeps an empty flexible space, so the list's buttons stay over the list
/// (DetailToolbarSection), and the space took every click over the panels' tops: their titles, their strips, the
/// band a panel is picked up by (shipwright, thread 9175 [9328]). Over a panel it lets the click through to the
/// panel, as the header's empty room does; anywhere else, and every button, as before.
@MainActor
enum HeaderPassThrough {
    private static var installed = false

    static func install() {
        guard !installed, let viewer = NSClassFromString("NSToolbarItemViewer") else { return }
        installed = true
        let sel = #selector(NSView.hitTest(_:))
        guard let method = class_getInstanceMethod(viewer, sel) else { return }
        typealias HitTest = @convention(c) (NSView, Selector, NSPoint) -> NSView?
        let original = unsafeBitCast(class_getMethodImplementation(viewer, sel), to: HitTest.self)
        let passing: @convention(block) (NSView, NSPoint) -> NSView? = { view, point in
            guard let hit = original(view, sel, point) else { return nil }
            guard Thread.isMainThread, let window = view.window, let around = view.superview,
                  view.subviews.contains(where: { "\(type(of: $0))".contains("FlexibleSpace") }) else { return hit }
            let at = around.convert(point, to: nil)                    // hitTest's point is in the superview's
            let overPanel = MainActor.assumeIsolated { PanelKeys.isMain(window) && PanelKeys.panel(at: at, in: window) != nil }
            return overPanel ? nil : hit
        }
        // the viewer's own hitTest (added if it only inherits NSView's), never NSView's for every view
        class_replaceMethod(viewer, sel, imp_implementationWithBlock(passing), method_getTypeEncoding(method))
    }
}

/// Panels up in the window's header have their tops in its title bar, which is the window's to drag: a drag on a
/// panel's bar moved the whole window, not the panel (James, thread 1018 [9820]). AppKit makes a window's drag region
/// from its title bar, less the views in it that say they don't move the window; SwiftUI's own content there says it
/// does. So each panel's part of the title bar is held by a view of ours that says it doesn't, and takes no click
/// (the panel under it does). The rest of the title bar (over the sidebar and the list) still moves the window.
@MainActor
enum PanelTopsHeld {
    private final class Held: NSView {
        override var mouseDownCanMoveWindow: Bool { false }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        /// AppKit counts only the views that ask to be counted (a plain view doesn't)
        @objc func _shouldDetermineOpaqueRegionForMoves() -> Bool { true }
    }

    /// AppKit's drag region made again, as it does when a view in it is hidden or shown
    private static func redo(_ view: NSView) {
        let sel = NSSelectorFromString("_updateDragRegionForHiddenStateChange")
        if view.responds(to: sel) { view.perform(sel) }
    }

    private static var held: [Held] = []
    private static var installed = false

    /// The other half: a press the window server leaves to the app is AppKit's to start a window drag with when
    /// the view under it says it moves the window, and SwiftUI's content says so. Over a held part it doesn't.
    private static func install() {
        guard !installed, let cls = NSClassFromString("NSThemeFrame") else { return }
        installed = true
        let sel = NSSelectorFromString("shouldStartWindowDragForEvent:")
        guard let method = class_getInstanceMethod(cls, sel) else { return }
        typealias Should = @convention(c) (NSView, Selector, NSEvent) -> Bool
        let original = unsafeBitCast(class_getMethodImplementation(cls, sel), to: Should.self)
        let holding: @convention(block) (NSView, NSEvent) -> Bool = { frame, event in
            guard original(frame, sel, event) else { return false }
            guard Thread.isMainThread, let window = event.window else { return true }
            return !MainActor.assumeIsolated { holds(event.locationInWindow, in: window) }
        }
        class_replaceMethod(cls, sel, imp_implementationWithBlock(holding), method_getTypeEncoding(method))
    }

    /// Whether a point in the window (its own coordinates) is over a held part of its title bar.
    static func holds(_ point: NSPoint, in window: NSWindow) -> Bool {
        held.contains { $0.window === window && $0.convert($0.bounds, to: nil).contains(point) }
    }

    /// Over each panel's part of the window's title bar, from the panels' frames (PanelKeys). In the title bar's own
    /// view: AppKit asks the views there, as it does its buttons, not the content under it.
    static func update(_ window: NSWindow?) {
        install()
        guard let window, let bar = window.standardWindowButton(.closeButton)?.superview,
              let content = AppZoom.content(in: window) ?? window.contentView else { return }
        var rects: [NSRect] = []
        for f in PanelKeys.frames.values {
            var r = f                                                                   // the content's top-left points
            if !content.isFlipped { r.origin.y = content.bounds.height - f.maxY }
            let over = bar.convert(content.convert(r, to: nil), from: nil).intersection(bar.bounds)
            if !over.isNull, over.width > 0, over.height > 0 { rects.append(over) }
        }
        var changed = false
        while held.count > rects.count {
            held.removeLast().removeFromSuperview()
            changed = true
        }
        for (i, r) in rects.enumerated() {
            if i == held.count { held.append(Held(frame: r)) }
            if held[i].superview !== bar {
                bar.addSubview(held[i], positioned: .below, relativeTo: nil)               // under the toolbar's buttons
                changed = true
            }
            if held[i].frame != r {
                held[i].frame = r
                changed = true
            }
        }
        if changed { redo(bar) }
    }
}

/// The Panels menu: its keys yours (Keys.swift), done by MacActions.
struct PanelCommands: Commands {
    let model: AppModel
    let nav: Navigator

    var body: some Commands {
        let act = MacActions(model: model, nav: nav)
        let keys = Keys.shared
        CommandMenu("Panels") {
            let panels = nav.panels
            item("New Panel", "panels.new", act)
            item("Split Right", "panels.split_right", act)
            item("Split Down", "panels.split_down", act)
            // its keys are the monitor's alone: with one panel ⌘W is the window's Close
            Button(keys.label("panels.close").isEmpty ? "Close Panel" : "Close Panel (\(keys.label("panels.close")))") {
                act.run("panels.close")
            }
            .disabled(!act.can("panels.close"))
            item("Reopen Closed Panel", "panels.reopen", act)
            item("Move Side Thread to a Panel", "panels.side_out", act)
            Divider()
            item(panels.zoomed == nil ? "Zoom Panel" : "Unzoom Panel", "panels.zoom", act)
            item("Even Out", "panels.even", act)
            Divider()
            Button("Open Inbox in a Panel") { withAnimation(.snappy(duration: 0.2)) { panels.open(PanelContent(kind: .inbox)) } }
            Button("Open Extensions in a Panel") { withAnimation(.snappy(duration: 0.2)) { panels.openExtensions(nil) } }
            Button("Open Claude Accounts in a Panel") {
                withAnimation(.snappy(duration: 0.2)) { panels.open(PanelContent(kind: .accounts)) }
            }
            Divider()
            item("Save Layout…", "panels.save_layout", act)
            ForEach(Array(panels.layouts.prefix(9).enumerated()), id: \.element.id) { i, layout in
                item(layout.name, "panels.layout_\(i + 1)", act)
            }
            Divider()
            ForEach(Self.help(keys), id: \.self) { Text($0) }
            Text("Move a Panel: drag its title bar")
        }
    }

    private func item(_ title: String, _ id: String, _ act: MacActions) -> some View {
        Button(title) { act.run(id) }.keys(id).disabled(!act.can(id))
    }

    /// The menu's lines for the keys it has no items for, as they are now: "Move Focus: ⌥⌘ and an arrow".
    static func help(_ keys: Keys) -> [String] {
        func run(_ first: String, _ what: String) -> String? {
            guard let run = Keys.runs[first] else { return nil }
            if let label = keys.label(run) { return "\(what): \(label)" }
            let each = run.members.compactMap { m in keys.keys(m.id).first.map(\.symbol) }
            return each.isEmpty ? nil : "\(what): \(each.joined(separator: "  "))"
        }
        func one(_ id: String, _ what: String) -> String? {
            let label = keys.label(id)
            return label.isEmpty ? nil : "\(what): \(label)"
        }
        return [run("panels.focus_left", "Move Focus"), one("panels.focus_previous", "Previous Panel"),
                one("panels.focus_next", "Next Panel"), run("panels.resize_left", "Resize"), run("panels.swap_left", "Swap")]
            .compactMap { $0 }
    }
}
