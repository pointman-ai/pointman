import AppKit
import SwiftUI

// The panels' keys (Tiles; asset 1392's list). ⌘D, ⇧⌘D, ⇧⌘T, ⌥⌘=, ⇧⌘↩, ⇧⌘S and ⌃1–9 are in the
// Panels menu. The arrows and ⌘W are taken here, and only when there's a panel to act on, so with one
// panel ⌥⌘↑ still selects a post and ⌘W still closes the window. A click anywhere in a panel focuses it.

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
            if let hit = frames.first(where: { $0.value.contains(p) })?.key { panels.focus(hit) }
            return event
        }
    }

    private static func isMain(_ window: NSWindow?) -> Bool {
        guard let window, window.attachedSheet == nil else { return false }
        return window.identifier?.rawValue.hasPrefix("main") == true
    }

    private static func key(_ event: NSEvent, _ panels: Panels) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .option, .control, .shift])
        if flags == .command, event.charactersIgnoringModifiers == "w" {
            withAnimation(.snappy(duration: 0.2)) { panels.close() }
            return true
        }
        guard let d = direction(event.keyCode) else { return false }
        switch flags {
        case [.command, .option]: return panels.moveFocus(d)
        case [.control, .command]: return withAnimation(.snappy(duration: 0.2)) { panels.swap(d) }
        case [.option, .shift, .command]:
            panels.resize(d)
            return true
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
                .keyboardShortcut("=", modifiers: [.command, .option])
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
            Text("Move Focus: ⌘⌥ and an arrow")
            Text("Swap: ⌃⌘ and an arrow")
            Text("Resize: ⌥⇧⌘ and an arrow")
        }
    }
}
