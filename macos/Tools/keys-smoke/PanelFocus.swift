import AppKit
import SwiftUI

// One mark for where the keys are (MB-736; James, thread 649 [27858]: moving the focus left and right, "it isn't clear to
// me when they're actually selected, especially the thread view panel"). Three panels (a thread, a list, an extension
// pane) with ⌥H and ⌥L walked across all of them and on to the list and the sidebar and back: at every step exactly
// one thing is marked, the one with the keys. `KEYS_SMOKE_ONLY=panelfocus` runs just these. They use no screen points.

@MainActor func panelFocusChecks(model: AppModel, nav: Navigator, window: NSWindow) async {
    let config: [String: Any] = ["version": 130, "updatedBy": TypedJSON.id("mem", 9),
                                 "values": ["app.keys.panels.focus_left": ["opt+h"], "app.keys.panels.focus_right": ["opt+l"]]]
    if let event = TypedJSON.event("1999", "config.updated", ["config": config], linked: ["members": [TypedJSON.james]]) {
        model.apply([event])
    }
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    for p in nav.panels.tree.leaves.dropFirst() { nav.panels.close(p.id) }
    nav.show(thread: 100)
    nav.panels.split(.h, content: PanelContent(kind: .inbox))
    nav.panels.split(.h, content: PanelContent(kind: .pane, pane: .ext("trace", open: "live", target: .object([:]))))
    window.makeFirstResponder(nil)
    await settle(0.8)
    let ids = nav.panels.tree.leaves.map(\.id)
    check("panel focus: three panels", ids.count == 3, "\(ids.count)")
    guard ids.count == 3 else { return }

    /// What is marked now, as drawn: each panel's edge, and the sidebar's or the list's own edge.
    func marks() -> (panels: [Int], part: WindowPart?) {
        let parts = KeysEdge.drawn.filter { $0.value }.map(\.key)
        check("panel focus: no more than one of the sidebar and the list is marked", parts.count <= 1, "\(parts)")
        return (ids.indices.filter { PanelEdge.drawn[ids[$0]]?.marked == true }, parts.first)
    }
    func one(_ what: String, panel: Int?, part: WindowPart?) {
        let m = marks()
        let count = m.panels.count + (m.part == nil ? 0 : 1)
        let right = panel.map { m.panels == [$0] && m.part == nil } ?? (m.panels.isEmpty && m.part == part)
        check("panel focus: \(what): one mark, on the one with the keys", count == 1 && right,
              "panels marked \(m.panels), keys in \(String(describing: m.part)), wanted \(panel.map { "panel \($0)" } ?? "\(String(describing: part))")")
    }

    /// The window as the window server draws it, for the review (KEYS_SMOKE_SHOTS=<folder>, as panelfocus-*.png).
    func shot(_ name: String) {
        guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let image = capture(window) else { return }
        try? NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])?
            .write(to: URL(fileURLWithPath: dir).appending(path: "panelfocus-\(name).png"))
    }

    nav.panels.focus(ids[2])
    nav.enterPanel()
    await settle(0.8)
    await settle(0.5)
    one("the pane (right) at the start", panel: 2, part: nil)

    // left across the panels, then out of the leftmost to the list or the sidebar
    var path: [(Int?, WindowPart?)] = []
    for step in 0..<5 {
        await press("opt+h", window: window, gap: 0.4)
        let m = marks()
        path.append((m.panels.first, m.part))
        one("⌥H step \(step + 1)", panel: m.part == nil ? m.panels.first : nil, part: m.part)
        if m.part == .list { shot("list") }
        if m.part == .sidebar { shot("sidebar"); break }
    }
    check("panel focus: ⌥H visits the list panel and the thread panel in order, then leaves them for the sidebar",
          path.map { $0.0 }.prefix(2).elementsEqual([1, 0]) && path.last?.1 == .sidebar, "\(path)")
    await press("opt+h", window: window, gap: 0.4)
    one("⌥H at the sidebar stays on it", panel: nil, part: .sidebar)

    // and back to the right
    var back: [(Int?, WindowPart?)] = []
    for step in 0..<5 {
        await press("opt+l", window: window, gap: 0.4)
        let m = marks()
        back.append((m.panels.first, m.part))
        one("⌥L step \(step + 1)", panel: m.part == nil ? m.panels.first : nil, part: m.part)
        if m.part == nil, m.panels.first == 0 { shot("panel-thread") }
        if m.part == nil, m.panels.first == 2 { break }
    }
    check("panel focus: ⌥L comes back through the thread, the list and the pane", back.last?.0 == 2 && back.last?.1 == nil, "\(back)")

    // a click in a panel takes the mark from a sidebar that had it
    nav.keys(in: .sidebar, true)
    await settle(0.3)
    one("the sidebar with the keys", panel: nil, part: .sidebar)
    nav.keysLeaveParts()
    await settle(0.2)
    one("a click back in a panel", panel: ids.firstIndex(of: nav.panels.focused), part: nil)

    // a window of one panel (the commonest): the thread has the keys, then the list, the sidebar, and back
    for id in ids.dropFirst() { nav.panels.close(id) }
    await settle(0.6)
    check("panel focus: a closed panel leaves no mark behind", PanelEdge.drawn.keys.allSatisfy { $0 == ids[0] }, "\(PanelEdge.drawn.keys.count)")
    nav.panels.focus(ids[0])
    nav.enterPanel()
    await settle(0.6)
    one("a lone panel with the keys", panel: 0, part: nil)
    shot("lone-panel")
    await press("opt+h", window: window, gap: 0.5)
    one("a lone panel: ⌥H goes to the list", panel: nil, part: .list)
    await press("opt+h", window: window, gap: 0.5)
    one("a lone panel: ⌥H again goes to the sidebar", panel: nil, part: .sidebar)
    await press("opt+l", window: window, gap: 0.5)
    await press("opt+l", window: window, gap: 0.5)
    one("a lone panel: ⌥L twice comes back to it", panel: 0, part: nil)
}
