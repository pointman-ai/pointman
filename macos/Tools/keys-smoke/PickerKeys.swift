import AppKit
import SwiftUI

// A panel's picker swapped for another keeps the keys (James, thread 1018 [16781]: Open a terminal, reached from What
// goes here? with 4, "the arrow keys, enter, or numbers do not work - nothing happens", [16782]: "they work if I click in
// another panel then move back"). The terminal opener as an owner sees it, with three machines that take terminals. An
// open goes as far as the machines' keys, which this core has none of: nothing opens, and the notice names the machine
// that was picked. `KEYS_SMOKE_ONLY=pickers` runs just these.

@MainActor func pickerSwapChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("pickers: an API", false); return }
    let sent = Locked<[String]>([])
    BoardV1.answer(api, with: StubTransport { method, path, _ in
        sent.withLock { $0.append("\(method) \(path)") }
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", path.components(separatedBy: "?")[0].hasSuffix("/workspaces/ws_1/machines") { return (200, Data("{}".utf8)) }   // no machine's key (ListMachines)
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))                     // an owner's: owners open terminals
    let nodesBefore = model.nodes, terminalsBefore = model.terminals.count
    let machines = ["mac-m4", "nixos", "studio"]
    model.nodes = machines.map { NodeInfo(node: $0, machine: $0, via: "stream", kinds: ["terminal.open"], online: true) }
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    if let only = nav.panels.tree.leaves.first { nav.panels.focus(only.id) }
    window.makeFirstResponder(nil)
    await settle(0.6)

    let chooser = "Find what goes here", opener = "Find a machine, or type a folder (~/…)"
    nav.panels.split(.h)
    let id = nav.panels.focused
    await settle(1.0)
    func kind() -> String { nav.panels.tree.leaves.first { $0.id == id }?.content?.kind.rawValue ?? "nothing" }
    /// the field with the caret, by its placeholder
    func caret() -> String {
        guard let editor = window.firstResponder as? NSTextView, editor.isFieldEditor else {
            return window.firstResponder.map { "\(type(of: $0))" } ?? "nil"
        }
        return (editor.delegate as? NSTextField)?.placeholderString ?? "a field"
    }
    /// the machine an open asked for, from the notice it ended with
    func opened(_ keys: String...) async -> String {
        model.notice = nil
        for key in keys { await press(key, window: window, gap: 0.25) }
        for _ in 0..<20 where !(model.notice ?? "").contains("vault key") { await settle(0.15) }
        let notice = model.notice ?? ""
        return machines.first { notice.hasPrefix("\($0)'s vault key") } ?? "nothing (\(notice.isEmpty ? "no notice" : notice))"
    }
    let chooserCaret = caret()

    // What goes here? with its caret, 4: Terminal's picker in its place, which takes ↓, Return and its numbers
    await press("4", window: window)
    await settle(1.0)
    let swapped = kind(), swappedCaret = caret()
    let byArrows = await opened("down", "down", "enter")
    window.makeFirstResponder(nil)
    await settle(0.4)
    let byNumber = await opened("2")
    check("What goes here? → 4: Terminal's picker has the keys at once, its caret in its field, and ↓ ↓ Return opens the third machine",
          chooserCaret == chooser && swapped == PanelKind.terminal.rawValue && swappedCaret == opener && byArrows == "studio",
          "caret first in \(chooserCaret); 4 → \(swapped), caret in \(swappedCaret); ↓ ↓ Return → \(byArrows)")
    check("…and its numbers, with no caret: 2 opens the second machine", byNumber == "nixos", "2 → \(byNumber)")

    // and back: Esc from its field, What goes here? again, with the caret and its numbers
    func field(_ placeholder: String) -> NSTextField? {
        func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
        return window.contentView.map(all)?.compactMap { $0 as? NSTextField }.first { $0.placeholderString == placeholder }
    }
    if let f = field(opener) { window.makeFirstResponder(f) }
    await settle(0.4)
    await press("escape", window: window)
    await settle(1.0)
    let back = kind(), backCaret = caret()
    window.makeFirstResponder(nil)
    await settle(0.4)
    await press("4", window: window)
    await settle(1.0)
    let again = kind()
    check("Esc back to What goes here?: its caret in its field, and 4 picks Terminal again with no caret",
          back == "nothing" && backCaret == chooser && again == PanelKind.terminal.rawValue,
          "Esc → \(back), caret in \(backCaret); 4 → \(again)")
    let opens = sent.withLock { $0 }.filter { $0.hasPrefix("POST") && $0.contains("/terminals") }
    check("…and nothing opened: each open stopped at the machines' keys", opens.isEmpty && model.terminals.count == terminalsBefore,
          "terminal opens \(opens), terminals \(model.terminals.count - terminalsBefore) more")

    nav.panels.close(id)
    model.nodes = nodesBefore
    model.notice = nil
    window.makeFirstResponder(nil)
    await settle(0.4)
}
