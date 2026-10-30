import AppKit
import SwiftUI

// MB-728: the interactions, one after another, each sampled `runs` times. See Latency.swift for what is measured.

@MainActor struct Rig {
    let model: AppModel
    let nav: Navigator
    let window: NSWindow
    let turns: Turns
    let big: Int
    let small: Int
    let otherChannel: Int
    let channel: Int
    let settle: (Double) async -> Void
}

@MainActor func driveLatency(_ rig: Rig, runs: Int) async -> Latencies {
    let out = Latencies()
    let t = rig.turns
    let nav = rig.nav, model = rig.model, window = rig.window
    func note(_ s: String) { print("STEP \(s)") }
    /// Runs `action`, waits `quiet` seconds, and gives the main thread's CPU time over that and the wall time to the busy run's end.
    func measure(_ quiet: Double = 0.1, _ action: () -> Void) async -> Sample? {
        t.forget()
        let t0 = now(), c0 = mainCPU()
        action()
        await rig.settle(quiet)
        let c1 = mainCPU()
        guard let wall = t.held(since: t0) else { return nil }
        return Sample(cpu: (c1 - c0) * 1000, wall: wall)
    }
    window.makeKey()

    // thread rows and posts: the tracking areas of the views that watch the pointer
    nav.sidebar = .channel(rig.channel)
    nav.show(thread: rig.big)
    await rig.settle(1.5)
    window.acceptsMouseMovedEvents = true
    /// The pointer arrives at each point in turn: a tracking area's owner hears it enter, then move (SwiftUI finds the row or
    /// post under it itself). `areas` are the views to tell, one per point (a row's own; the pane's for every post).
    func hover(_ name: String, _ pick: (NSRect) -> Bool, points: (NSRect) -> [NSPoint], count: Int) async {
        var found = hoverAreas(in: window).filter { pick($0.frame) }
        for _ in 0..<150 where found.isEmpty { await rig.settle(0.04); found = hoverAreas(in: window).filter { pick($0.frame) } }    // laid out yet?
        let targets = found.flatMap { a in points(a.frame).map { (a, $0) } }
        note("\(name): \(found.count) areas, \(targets.count) places to hover")
        guard !targets.isEmpty else { return }
        var inside: NSTrackingArea?
        for i in 0..<count {
            let (a, p) = targets[i % targets.count]
            await rig.settle(0.15)
            let before = i == 0 ? pixels(a.view) : 0
            let s = await measure {
                if inside !== a.area { if let old = inside { pointer(old, at: p, .exited, window: window) }; pointer(a.area, at: p, .entered, window: window); inside = a.area }
                pointer(a.area, at: p, .moved, window: window)
            }
            out.add(name, s)
            if i == 0 { note("\(name): \(type(of: a.area.owner as Any)) / \(String(describing: a.area.owner.map { type(of: $0) })): the view's image changed with the pointer: \(pixels(a.view) != before)") }
        }
        if let old = inside { pointer(old, at: .zero, .exited, window: window) }
        await rig.settle(0.2)
    }
    if let row = hoverAreas(in: window).first(where: { $0.frame.minX < 460 && $0.frame.height > 30 && $0.frame.height < 140 }) {
        let was = pixels(row.view)
        nav.show(thread: 200 + 1)       // the list's selection moves: a row's details show for the selected one
        await rig.settle(0.5)
        note("control: the list's cells changed with a selection: \(hoverAreas(in: window).contains { $0.frame.minX < 460 && pixels($0.view) != was })")
        nav.show(thread: rig.big)
        await rig.settle(0.5)
    }
    await hover("hover-row", { $0.minX < 460 && $0.width > 200 && $0.height > 30 && $0.height < 140 },
                points: { [NSPoint(x: $0.midX, y: $0.midY)] }, count: runs)
    await hover("hover-post", { $0.minX >= 460 && $0.width > 300 && $0.height >= 700 },
                points: { r in stride(from: r.minY + 120, to: r.maxY - 160, by: 85).map { NSPoint(x: r.midX, y: $0) } }, count: runs)

    // a thread opened: its cached posts drawn, and (cache dropped) its posts from core
    @MainActor func opened(_ id: Int) async -> Sample? {
        var drawn: Sample?
        let t0 = now(), c0 = mainCPU()
        Perf.onEnd = { name, _, _ in if name.hasPrefix("thread"), drawn == nil { drawn = Sample(cpu: (mainCPU() - c0) * 1000, wall: (now() - t0) * 1000) } }
        nav.show(thread: id)
        while drawn == nil && now() - t0 < 5 { await rig.settle(0.02) }
        await rig.settle(0.5)
        return drawn
    }
    _ = await opened(rig.big); _ = await opened(rig.small)
    for _ in 0..<runs {
        _ = await opened(rig.small)
        out.add("click-cached", await opened(rig.big))
    }
    for _ in 0..<max(3, runs / 3) {
        _ = await opened(rig.small)
        model.threadCache[rig.big] = nil
        out.add("open-from-core", await opened(rig.big))
    }

    // channels and panels
    for i in 0..<runs {
        let to = i % 2 == 0 ? rig.otherChannel : rig.channel
        await rig.settle(0.3)
        out.add("switch-channel", await measure(0.3) { nav.sidebar = .channel(to) })
    }
    nav.sidebar = .channel(rig.channel)
    nav.show(thread: rig.big)
    await rig.settle(1.0)
    nav.panels.open(.thread(rig.small), from: nav.panels.focused)
    await rig.settle(1.0)
    let ids = nav.panels.tree.leaves.map(\.id)
    note("panels: \(ids.count)")
    if ids.count >= 2 {
        for i in 0..<runs {
            await rig.settle(0.3)
            out.add("switch-panel", await measure(0.3) { nav.panels.focus(ids[i % 2]) })
        }
    }

    // twenty keys in the reply box
    nav.show(thread: rig.big)
    await rig.settle(0.8)
    nav.replyFocus = true
    await rig.settle(0.5)
    note("reply box focus: \(window.firstResponder.map { String(describing: type(of: $0)) } ?? "none")")
    for ch in "latency budget test 20k".prefix(20) {
        await rig.settle(0.06)
        out.add("type-key", await measure(0.08) { for e in typed(ch, window: window) { NSApp.postEvent(e, atStart: false) } })
    }

    note("reply box holds: \((window.firstResponder as? NSTextView)?.string ?? "nothing")")

    // thread 1018 scrolled from its top to its bottom, 160 points a step, a step a frame
    nav.panels.focus(nav.panels.tree.leaves.map(\.id)[0])
    await rig.settle(0.5)
    if let scroll = allSubviews(window.contentView!).compactMap({ $0 as? NSScrollView })
        .filter({ $0.frame.width > 300 && ($0.documentView?.frame.height ?? 0) > 3000 }).max(by: { ($0.documentView?.frame.height ?? 0) < ($1.documentView?.frame.height ?? 0) }) {
        let clip = scroll.contentView
        let doc = scroll.documentView?.frame.height ?? 0
        note("scroll: document \(Int(doc)) pt")
        var y = clip.bounds.origin.y
        let top = scroll.isFlipped ? 0 : doc - clip.bounds.height
        clip.scroll(to: NSPoint(x: 0, y: top)); scroll.reflectScrolledClipView(clip)
        await rig.settle(0.5)
        y = top
        var guardCount = 0
        while guardCount < 400 {
            guardCount += 1
            let next = scroll.isFlipped ? y + 160 : y - 160
            let limit = scroll.isFlipped ? (scroll.documentView?.frame.height ?? 0) - clip.bounds.height : 0
            if scroll.isFlipped ? next > limit + 160 : next < limit - 160 { break }
            await rig.settle(0.02)
            out.add("scroll-frame", await measure(0.05) { clip.scroll(to: NSPoint(x: 0, y: next)); scroll.reflectScrolledClipView(clip) })
            y = next
        }
    } else { note("scroll: no long scroll view found") }
    return out
}

/// A hash of what `view` draws (cacheDisplay of the view itself), to see that a hover or a selection changed it.
@MainActor func pixels(_ view: NSView) -> Int {
    guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return 0 }
    view.cacheDisplay(in: view.bounds, to: rep)
    guard let data = rep.bitmapData else { return 0 }
    return Data(bytes: data, count: rep.bytesPerRow * rep.pixelsHigh).hashValue
}
