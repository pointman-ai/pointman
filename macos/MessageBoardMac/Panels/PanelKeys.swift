import AppKit
import SwiftUI

// The panels' keys: Ghostty's (and iTerm2's) as the defaults (James, 5179 [5613], [5617]), with the app's
// older ones that don't clash kept, and every one yours to change (keys.toml, Settings › Keys). The menus
// take each action's first key. This monitor takes the rest: the `several` actions' keys (the arrows,
// ⌘[ ⌘], ⌘W, …), only while there's more than one panel to act on, so with one panel ⌥⌘↑ still selects a
// post and ⌘W still closes the window; and any action's keys after its first, which a menu can't take.
// A click anywhere in a panel focuses it.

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

    private static func key(_ event: NSEvent, _ act: MacActions) -> Bool {
        let panels = act.nav.panels
        if event.keyCode == 53, panels.moving.panel != nil {         // esc: the panel being dragged stays put
            withAnimation(.snappy(duration: 0.2)) { panels.moving.cancel() }
            return true
        }
        guard !event.modifierFlags.isDisjoint(with: [.command, .option, .control]),     // typing: not a key of the window's
              let trigger = KeyTrigger(event: event),
              let action = Keys.shared.action(for: trigger, several: !panels.isSingle) else { return false }
        // a one-panel action's first key is its menu item's: the menu does it (or not, while it's off)
        if !action.several, Keys.shared.keys(action.id).first == trigger, Keys.shared.shortcut(action.id) != nil { return false }
        guard act.can(action.id) else { return false }
        return act.run(action.id)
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
        let previous = keys.label("panels.focus_previous"), next = keys.label("panels.focus_next")
        let around = [previous, next].filter { !$0.isEmpty }.joined(separator: " or ")
        return [run("panels.focus_left", "Move Focus"), around.isEmpty ? nil : "Previous or Next Panel: \(around)",
                run("panels.resize_left", "Resize"), run("panels.swap_left", "Swap")].compactMap { $0 }
    }
}
