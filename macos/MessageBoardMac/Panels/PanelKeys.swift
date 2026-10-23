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
        didSet { if frames != oldValue { PanelTopsHeld.update(window) } }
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
        // not while a page is open over the panels (a file, a profile): its clicks are its own. Focusing the panel it covers
        // there put that panel's thread in the Navigator, which closed the page (James, 1018 [15386]: Play on an audio file)
        // In a panel split with a side thread, the half clicked takes the keys (James, thread 649 [18017])
        NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { event in
            guard let nav = nav(), nav.detailPath.isEmpty, !nav.panels.isSingle || !nav.panels.sides.isEmpty,
                  isMain(event.window) else { return event }
            if let hit = panel(at: event.locationInWindow, in: event.window) {
                let panels = nav.panels
                if panels.sides.side(in: hit) != nil, let f = frames[hit], let p = point(event.locationInWindow, in: event.window) {
                    // the panel's body, under its strip when there's one, halved as SideSplitView halves it
                    let strip: CGFloat = !panels.isSingle && (model()?.config ?? AppConfig()).panesBar == .always ? 30 : 0
                    let body = CGRect(x: f.minX, y: f.minY + strip, width: f.width, height: max(0, f.height - strip))
                    panels.focus(hit, side: SideSplit.halves(body, share: SideSplit.share(SideSplit.axis(body.size))).side.contains(p))
                } else {
                    panels.focus(hit)
                }
            }
            return event
        }
        HeaderPassThrough.install()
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
