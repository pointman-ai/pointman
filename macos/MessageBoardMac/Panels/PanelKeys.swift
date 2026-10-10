import AppKit
import SwiftUI

// The panels' keys: Ghostty's (and iTerm2's) as the defaults (James, 5179 [5613], [5617]), with the app's
// older ones that don't clash kept. ⌘D, ⇧⌘D, ⇧⌘T, ⌃⌘=, ⇧⌘↩, ⇧⌘S and ⌃1–9 are in the Panels menu. The
// arrows, ⌘[ ⌘], ⌥⌘= and ⌘W are taken here, and only when there's a panel to act on, so with one panel
// ⌥⌘↑ still selects a post and ⌘W still closes the window. A click anywhere in a panel focuses it.

@MainActor
enum PanelKeys {
    /// each panel's room in the window's content (top-left origin), from PanelsView
    static var frames: [UUID: CGRect] = [:]
    static var origin: CGPoint = .zero
    private static var installed = false
    private static var holding: Task<Void, Never>?
    private static var navigator: (() -> Navigator?)?

    static func install(_ nav: @escaping () -> Navigator?) {
        guard !installed else { return }
        installed = true
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            guard let panels = nav()?.panels, isMain(event.window), !panels.isSingle else { return event }
            return key(event, panels) ? nil : event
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
                holding?.cancel()
                if let panels = navigator?()?.panels, panels.showingKeys { panels.showingKeys = false }
            }
        }
        NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { event in
            guard let panels = nav()?.panels, !panels.isSingle, isMain(event.window),
                  let content = event.window?.contentView else { return event }
            var p = content.convert(event.locationInWindow, from: nil)
            if !content.isFlipped { p.y = content.bounds.height - p.y }
            let under = frames.first(where: { $0.value.contains(p) })?.key
            logClick(event, at: p, panel: under, panels: panels)
            if let under { panels.focus(under) }
            return event
        }
    }

    /// Which view a click with several panels lands on, in the log ("MARK CLICK"): James clicked a panel's
    /// buttons and nothing happened while another panel was open beside it (649 [6610], 1018 [6648]), which
    /// doesn't happen off screen. The view's class path and frame say what's on top there.
    private static func logClick(_ event: NSEvent, at p: CGPoint, panel: UUID?, panels: Panels) {
        guard let frame = event.window?.contentView?.superview else { return }
        let hit = frame.hitTest(frame.convert(event.locationInWindow, from: nil))
        var path: [String] = []
        var at = hit
        while let view = at, path.count < 5 {
            path.append(String(String(describing: type(of: view)).prefix(48)))
            at = view.superview
        }
        let box = hit.map { $0.convert($0.bounds, to: nil).integral }.map { "\(Int($0.minX)),\(Int(frame.bounds.height - $0.maxY)) \(Int($0.width))x\(Int($0.height))" } ?? "-"
        let kind = panel.flatMap { panels.tree.panel($0) }.map { $0.content.map { "\($0.kind)" } ?? "empty" } ?? "none"
        let room = panel.flatMap { frames[$0] }.map { " [\(Int($0.minX)),\(Int($0.minY)) \(Int($0.width))x\(Int($0.height))]" } ?? ""
        Perf.mark("CLICK \(Int(p.x)),\(Int(p.y)) panel \(kind)\(room)\(panel == panels.focused ? " (focused)" : "") → \(path.joined(separator: " < ")) at \(box)")
    }

    private static func isMain(_ window: NSWindow?) -> Bool {
        guard let window, window.attachedSheet == nil else { return false }
        return window.identifier?.rawValue.hasPrefix("main") == true
    }

    private static func key(_ event: NSEvent, _ panels: Panels) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .option, .control, .shift])
        if event.keyCode == 53, panels.moving.panel != nil {         // esc: the panel being dragged stays put
            withAnimation(.snappy(duration: 0.2)) { panels.moving.cancel() }
            return true
        }
        switch (flags, event.charactersIgnoringModifiers) {
        case (.command, "w"):
            withAnimation(.snappy(duration: 0.2)) { panels.close() }
            return true
        case (.command, "["), (.command, "]"):
            panels.focusNext(forward: event.charactersIgnoringModifiers == "]")
            return true
        case ([.option, .command], "="):                              // the app's own key for it, before Ghostty's ⌃⌘=
            withAnimation(.snappy(duration: 0.2)) { panels.even() }
            return true
        default: break
        }
        guard let d = direction(event.keyCode) else { return false }
        switch flags {
        case [.command, .option]: return panels.moveFocus(d)
        case [.control, .command], [.option, .shift, .command]:       // Ghostty's, and the app's own from before
            withAnimation(.snappy(duration: 0.15)) { panels.resize(d) }
            return true
        case [.control, .shift, .command]: return withAnimation(.snappy(duration: 0.2)) { panels.swap(d) }
        default: return false
        }
    }

    private static func direction(_ code: UInt16) -> PanelDirection? {
        switch code {
        case 123: .left
        case 124: .right
        case 125: .down
        case 126: .up
        default: nil
        }
    }
}

/// The Panels menu.
struct PanelCommands: Commands {
    let model: AppModel
    let nav: Navigator

    var body: some Commands {
        CommandMenu("Panels") {
            let panels = nav.panels
            Button("Split Right") { withAnimation(.snappy(duration: 0.2)) { panels.split(.h) } }
                .keyboardShortcut("d")
            Button("Split Down") { withAnimation(.snappy(duration: 0.2)) { panels.split(.v) } }
                .keyboardShortcut("d", modifiers: [.command, .shift])
            Button("Close Panel (⌘W)") { withAnimation(.snappy(duration: 0.2)) { panels.close() } }
                .disabled(panels.isSingle)
            Button("Reopen Closed Panel") { withAnimation(.snappy(duration: 0.2)) { panels.reopen() } }
                .keyboardShortcut("t", modifiers: [.command, .shift])
                .disabled(!panels.canReopen)
            Divider()
            Button(panels.zoomed == nil ? "Zoom Panel" : "Unzoom Panel") { withAnimation(.snappy(duration: 0.2)) { panels.toggleZoom() } }
                .keyboardShortcut(.return, modifiers: [.command, .shift])
                .disabled(panels.isSingle)
            Button("Even Out") { withAnimation(.snappy(duration: 0.2)) { panels.even() } }
                .keyboardShortcut("=", modifiers: [.control, .command])
                .disabled(panels.isSingle)
            Divider()
            Button("Open Inbox in a Panel") { withAnimation(.snappy(duration: 0.2)) { panels.split(.h, content: PanelContent(kind: .inbox)) } }
            Button("Open Claude Accounts in a Panel") {
                withAnimation(.snappy(duration: 0.2)) { panels.split(.h, content: PanelContent(kind: .accounts)) }
            }
            Divider()
            Button("Save Layout…") { NotificationCenter.default.post(name: .saveLayout, object: nil) }
                .keyboardShortcut("s", modifiers: [.command, .shift])
                .disabled(panels.isSingle)
            ForEach(Array(panels.layouts.enumerated()), id: \.element.id) { i, layout in
                Button(layout.name) { withAnimation(.snappy(duration: 0.2)) { panels.use(i) } }
                    .keyboardShortcut(KeyEquivalent(Character("\(i + 1)")), modifiers: .control)
            }
            Divider()
            Text("Move Focus: ⌥⌘ and an arrow")
            Text("Previous or Next Panel: ⌘[ or ⌘]")
            Text("Resize: ⌃⌘ and an arrow")
            Text("Swap: ⌃⇧⌘ and an arrow")
            Text("Move a Panel: drag its title bar")
        }
    }
}
