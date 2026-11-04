import AppKit

// Copy on select in a terminal panel (MB-861; James, thread 649 [10047]: "if we highlight something in terminal that
// something should automatically be added to the clipboard"), as iTerm and Ghostty do it: what the mouse selects goes
// on the clipboard as the button comes up. A drag across a line copies the line, only once the mouse is up; a
// double-click copies the word. A click, a drag over blank cells and a selection made by keys (⌘A, as the Edit menu
// sends it) leave the clipboard as it was. The mouse goes to the terminal's own view (the smoke is never activated,
// as for a post's text in selectionChecks), and the copies to the smoke's own pasteboard, never yours.
// `KEYS_SMOKE_ONLY=termcopy` runs just these.

@MainActor func termCopyChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    copyToOwnPasteboard()
    let shell = TerminalSession(.shell(on: "mac-m4", in: nil))
    model.terminals.append(shell)
    nav.panels.placeTerminal(shell.id.uuidString)
    let view = MacTerminalViewCache.view(for: shell)
    view.bytes.memory.receive(Data("hello copy\r\nsecond line\r\n".utf8))
    await settle(1.5)
    let cell = view.bytes.cell(at: view.fontSize ?? TerminalEngine.fontSize)
    /// a point in the terminal, `col` and `row` in cells from its top left
    func point(_ col: CGFloat, _ row: CGFloat) -> NSPoint {
        view.convert(NSPoint(x: col * cell.width, y: view.bounds.height - row * cell.height), to: nil)
    }
    func event(_ type: NSEvent.EventType, _ at: NSPoint, _ clicks: Int) -> NSEvent {
        guard let e = NSEvent.mouseEvent(with: type, location: at, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                         windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: clicks,
                                         pressure: type == .leftMouseUp ? 0 : 1) else { stop("termcopy: no mouse event") }
        return e
    }
    /// A press at `from`, drags to `to` (none: a click) and the release, as AppKit hands them to the view; what the
    /// pasteboard held just before the release, and after it.
    func mouse(_ from: NSPoint, _ to: NSPoint? = nil, clicks: Int = 1) async -> (during: String?, after: String?) {
        view.mouseDown(with: event(.leftMouseDown, from, clicks))
        if let to {
            for i in 1...8 {
                let p = NSPoint(x: from.x + (to.x - from.x) * CGFloat(i) / 8, y: from.y + (to.y - from.y) * CGFloat(i) / 8)
                view.mouseDragged(with: event(.leftMouseDragged, p, clicks))
            }
        }
        let during = copied.string(forType: .string)
        view.mouseUp(with: event(.leftMouseUp, to ?? from, clicks))
        await settle(0.1)
        return (during, copied.string(forType: .string))
    }
    func keep() {
        copied.clearContents()
        copied.setString("kept", forType: .string)
    }

    keep()
    let line = await mouse(point(0.2, 0.5), point(9.9, 0.5))
    check("a drag across a terminal panel's text: the clipboard as it was while dragging, the text on it as the mouse comes up",
          view.window === window && view.ghostty != nil && line.during == "kept" && line.after == "hello copy",
          // its font is nil only while Ghostty has no surface: "surface false" with a font is a surface nobody heard of
          "in the window \(view.window === window), surface \(view.ghostty != nil), font \(view.fontSize.map { "\($0)" } ?? "none"), "
              + "cell \(cell), "
              + "during \(String(describing: line.during)), after \(String(describing: line.after))")
    await settle(0.8)                                                       // past Ghostty's double-click interval
    keep()
    _ = await mouse(point(7.5, 0.5))
    let word = await mouse(point(7.5, 0.5), clicks: 2).after
    check("a double-click on a word in a terminal copies the word", word == "copy", "copied \(String(describing: word))")
    await settle(0.8)
    keep()
    let click = await mouse(point(3.5, 1.5)).after
    await settle(0.8)
    let blank = await mouse(point(2.2, 4.5), point(12.5, 5.5)).after
    await settle(0.8)
    NSApp.sendAction(#selector(NSResponder.selectAll(_:)), to: view, from: nil)
    await settle(0.2)
    let byKeys = view.ghostty?.hasSelection() == true
    check("a click, a drag over blank cells and ⌘A in a terminal leave the clipboard as it was",
          click == "kept" && blank == "kept" && byKeys && copied.string(forType: .string) == "kept",
          "after the click \(String(describing: click)), the blank drag \(String(describing: blank)), "
              + "⌘A (selected \(byKeys)) \(String(describing: copied.string(forType: .string)))")

    if let id = nav.panels.tree.leaves.first(where: { $0.content?.session == shell.id.uuidString })?.id { nav.panels.close(id) }
    model.dismissTerminal(shell)
    window.makeFirstResponder(nil)
    await settle(0.5)
}
