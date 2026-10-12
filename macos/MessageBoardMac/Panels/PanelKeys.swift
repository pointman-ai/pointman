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
    static var frames: [UUID: CGRect] = [:]
    static var origin: CGPoint = .zero
    private static var installed = false
    private static var holding: Task<Void, Never>?
    private static var navigator: (() -> Navigator?)?

    static func install(_ model: @escaping () -> AppModel?, nav: @escaping () -> Navigator?) {
        guard !installed else { return }
        installed = true
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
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
        NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { event in
            // the frames are the zoomed content's (AppZoom), in its own points
            guard let panels = nav()?.panels, !panels.isSingle, isMain(event.window),
                  let content = AppZoom.content(in: event.window) ?? event.window?.contentView else { return event }
            var p = content.convert(event.locationInWindow, from: nil)
            if !content.isFlipped { p.y = content.bounds.height - p.y }
            if let hit = frames.first(where: { $0.value.contains(p) })?.key { panels.focus(hit) }
            return event
        }
    }

    /// The window the panels are in (the key window is another while Settings has the keys).
    static var window: NSWindow? { NSApp.windows.first { $0.identifier?.rawValue.hasPrefix("main") == true } }

    private static func isMain(_ window: NSWindow?) -> Bool {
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
        // what you type goes on unasked, unless it's a sequence's next press or an F key
        if flags.isDisjoint(with: [.command, .option, .control]), !waiting, !isFunctionKey(event.keyCode) { return false }
        guard let stroke = KeyStroke(event: event) else { return false }
        let terminal = event.window?.firstResponder is AppTerminalView
        switch keys.feed(stroke, scope: "window", several: !panels.isSingle, terminal: terminal) {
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

    private static func isFunctionKey(_ code: UInt16) -> Bool {
        [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111].contains(code)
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
            item("Split Right", "panels.split_right", act)
            item("Split Down", "panels.split_down", act)
            // its keys are the monitor's alone: with one panel ⌘W is the window's Close
            Button(keys.label("panels.close").isEmpty ? "Close Panel" : "Close Panel (\(keys.label("panels.close")))") {
                act.run("panels.close")
            }
            .disabled(!act.can("panels.close"))
            item("Reopen Closed Panel", "panels.reopen", act)
            Divider()
            item(panels.zoomed == nil ? "Zoom Panel" : "Unzoom Panel", "panels.zoom", act)
            item("Even Out", "panels.even", act)
            Divider()
            Button("Open Inbox in a Panel") { withAnimation(.snappy(duration: 0.2)) { panels.split(.h, content: PanelContent(kind: .inbox)) } }
            Button("Open Claude Accounts in a Panel") {
                withAnimation(.snappy(duration: 0.2)) { panels.split(.h, content: PanelContent(kind: .accounts)) }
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
