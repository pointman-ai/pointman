import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// A click on a card's words does what a click on its edge does (James, thread 649 [15813]: "I want to click on a card -
// like a thread in the channel view, but i click on the text of the card, and for some reason that blocks the click").
// Each kind of card is clicked through the app's own event queue, as the mouse clicks: once on its words (an inked pixel
// in the middle of its title) and once on its padding (the spot in it furthest from any ink), and what each click did is
// told apart: the row picked, its thread or card opened. `KEYS_SMOKE_ONLY=clicks` runs just these; with
// KEYS_SMOKE_SHOTS set, each place is kept as clicks-<place>.png with its spots marked (red the words, blue the padding).

/// The mouse-downs AppKit's table views were given (SwiftUI's List is one): whether a click reached the list itself, or
/// a view in its row kept it.
@MainActor enum TableDowns {
    static var count = 0
    private static var watched: Set<String> = []

    /// Counts the mouse-downs of `cls`, and of each class above it to NSTableView that has its own.
    static func watch(_ cls: AnyClass) {
        var c: AnyClass? = cls
        while let k = c {
            own(k)
            if k == NSTableView.self { break }
            c = class_getSuperclass(k)
        }
    }

    private static func own(_ cls: AnyClass) {
        let sel = #selector(NSView.mouseDown(with:))
        guard let method = class_getInstanceMethod(cls, sel) else { return }
        if let up = class_getSuperclass(cls), let above = class_getInstanceMethod(up, sel),
           method_getImplementation(above) == method_getImplementation(method) { return }       // its superclass's: counted there
        let name = NSStringFromClass(cls)
        guard !watched.contains(name) else { return }
        watched.insert(name)
        typealias Down = @convention(c) (NSView, Selector, NSEvent) -> Void
        let original = unsafeBitCast(method_getImplementation(method), to: Down.self)
        let down: @convention(block) (NSView, NSEvent) -> Void = { view, event in
            MainActor.assumeIsolated { count += 1 }
            original(view, sel, event)
        }
        method_setImplementation(method, imp_implementationWithBlock(down))
    }
}

/// keys-smoke's window is never really key (the app is never activated), so AppKit treats each click on it as the one
/// that would bring it forward, and gives it only to a view that takes that first click: a list's row doesn't, and its
/// click went nowhere (jumpto, 649 [14385]). Each view under a click takes it here, as in a window in front, so the
/// click goes the way it does for a person: through the window's own dispatch, its gestures and the list's tracking.
@MainActor enum FirstMouse {
    private static var taken: Set<String> = []

    /// The view's class and each above it, to NSView, take the first click.
    static func take(_ view: NSView) {
        var c: AnyClass? = type(of: view)
        while let k = c {
            own(k)
            if k == NSView.self { break }
            c = class_getSuperclass(k)
        }
    }

    private static func own(_ cls: AnyClass) {
        let sel = #selector(NSView.acceptsFirstMouse(for:))
        guard let method = class_getInstanceMethod(cls, sel), taken.insert(NSStringFromClass(cls)).inserted else { return }
        let yes: @convention(block) (NSView, NSEvent?) -> Bool = { _, _ in true }
        method_setImplementation(method, imp_implementationWithBlock(yes))
    }
}

/// A window's pixels as the window server drew them, read at its points (from the bottom, as AppKit counts them).
struct WindowPixels {
    let image: CGImage
    private let bytes: [UInt8]
    private let width: Int
    private let height: Int
    private let scale: Double
    private let points: Double

    @MainActor init?(_ window: NSWindow) {
        guard let root = window.contentView?.superview, let image = capture(window),
              let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        let w = image.width, h = image.height
        var bytes = [UInt8](repeating: 0, count: w * h * 4)
        let drawn = bytes.withUnsafeMutableBytes { raw -> Bool in
            guard let ctx = CGContext(data: raw.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: space,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        guard drawn else { return nil }
        self.image = image
        self.bytes = bytes
        width = w
        height = h
        scale = Double(w) / root.bounds.width
        points = root.bounds.height
    }

    /// The colour at a point in the window, 0 to 1 each.
    func rgb(_ x: Double, _ y: Double) -> SIMD3<Double>? {
        let px = Int(x * scale), py = Int((points - y) * scale)
        guard px >= 0, py >= 0, px < width, py < height else { return nil }
        let i = (py * width + px) * 4
        return SIMD3(Double(bytes[i]), Double(bytes[i + 1]), Double(bytes[i + 2])) / 255
    }

    /// The window with dots on it (window points): what a person can check the spots against.
    func marked(_ dots: [(NSPoint, CGColor)]) -> CGImage? {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let ctx = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4, space: space,
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        for (p, color) in dots {
            ctx.setStrokeColor(color)
            ctx.setLineWidth(2 * scale)
            let r = 5 * scale
            ctx.strokeEllipse(in: CGRect(x: p.x * scale - r, y: p.y * scale - r, width: 2 * r, height: 2 * r))
        }
        return ctx.makeImage()
    }
}

/// Where to click in a card: on its words and on its padding (window points), and how far that padding is from any ink.
struct CardSpots {
    let text: NSPoint
    let padding: NSPoint
    let room: Double
}

/// A card's spots, `r` its frame in the window: on its words, an inked pixel in the middle of its `line`th line of them
/// (counted from the top, past `skip` points from its leading edge, where an avatar or an icon is); on its padding, the
/// spot in it furthest from any ink, at least `edge` points in from its sides (a card's rounded corners aren't it, nor
/// a row's separator).
func spots(_ r: NSRect, _ px: WindowPixels, skip: Double = 0, line: Int = 0, edge: CGSize = CGSize(width: 10, height: 6)) -> CardSpots? {
    let box = r.insetBy(dx: 2, dy: 2)
    let w = Int(box.width), h = Int(box.height)
    guard w > 8, h > 8 else { return nil }
    func at(_ x: Int, _ y: Int) -> SIMD3<Double>? { px.rgb(box.minX + Double(x) + 0.5, box.maxY - Double(y) - 0.5) }   // y from the top
    func point(_ x: Int, _ y: Int) -> NSPoint { NSPoint(x: box.minX + Double(x) + 0.5, y: box.maxY - Double(y) - 0.5) }
    // its background: the commonest colour on its edges
    var tally: [SIMD3<Int>: (n: Int, sum: SIMD3<Double>)] = [:]
    func count(_ c: SIMD3<Double>?) {
        guard let c else { return }
        let key = SIMD3(Int(c.x * 16), Int(c.y * 16), Int(c.z * 16))
        let was = tally[key] ?? (0, .zero)
        tally[key] = (was.n + 1, was.sum + c)
    }
    for x in 0..<w { count(at(x, 0)); count(at(x, h - 1)) }
    for y in 0..<h { count(at(0, y)); count(at(w - 1, y)) }
    guard let common = tally.values.max(by: { $0.n < $1.n }) else { return nil }
    let ground = common.sum / Double(common.n)
    var ink = [Bool](repeating: false, count: w * h)
    for y in 0..<h {
        for x in 0..<w {
            guard let c = at(x, y) else { continue }
            let d = c - ground
            ink[y * w + x] = max(Swift.abs(d.x), Swift.abs(d.y), Swift.abs(d.z)) > 0.2
        }
    }
    // the lines of words: runs of pixel rows with ink past `skip`
    let from = min(w - 1, Int(skip))
    var lines: [(top: Int, bottom: Int)] = []
    var top: Int?
    for y in 0..<h {
        let inked = (from..<w).contains { ink[y * w + $0] }
        if inked, top == nil { top = y }
        if !inked, let t = top {
            if y - t >= 3 { lines.append((t, y - 1)) }                 // a line of words, not a stray pixel or a rule
            top = nil
        }
    }
    if let t = top, h - t >= 3 { lines.append((t, h - 1)) }
    guard !lines.isEmpty else { return nil }
    let band = lines[min(line, lines.count - 1)]
    var inked: [(x: Int, y: Int)] = []
    for y in band.top...band.bottom { for x in from..<w where ink[y * w + x] { inked.append((x, y)) } }
    guard !inked.isEmpty else { return nil }
    let xs = inked.map(\.x).sorted()
    let mx = xs[xs.count / 2], my = (band.top + band.bottom) / 2
    let word = inked.min { a, b in
        (a.x - mx) * (a.x - mx) + (a.y - my) * (a.y - my) < (b.x - mx) * (b.x - mx) + (b.y - my) * (b.y - my)
    }!
    // the padding: each pixel's distance to the nearest ink (two passes, 3 straight and 4 diagonal), its furthest
    let far = 1 << 20
    var dist = ink.map { $0 ? 0 : far }
    for y in 0..<h {
        for x in 0..<w {
            var d = dist[y * w + x]
            if x > 0 { d = min(d, dist[y * w + x - 1] + 3) }
            if y > 0 { d = min(d, dist[(y - 1) * w + x] + 3) }
            if x > 0, y > 0 { d = min(d, dist[(y - 1) * w + x - 1] + 4) }
            if x < w - 1, y > 0 { d = min(d, dist[(y - 1) * w + x + 1] + 4) }
            dist[y * w + x] = d
        }
    }
    for y in stride(from: h - 1, through: 0, by: -1) {
        for x in stride(from: w - 1, through: 0, by: -1) {
            var d = dist[y * w + x]
            if x < w - 1 { d = min(d, dist[y * w + x + 1] + 3) }
            if y < h - 1 { d = min(d, dist[(y + 1) * w + x] + 3) }
            if x < w - 1, y < h - 1 { d = min(d, dist[(y + 1) * w + x + 1] + 4) }
            if x > 0, y < h - 1 { d = min(d, dist[(y + 1) * w + x - 1] + 4) }
            dist[y * w + x] = d
        }
    }
    let ex = max(0, Int(edge.width) - 2), ey = max(0, Int(edge.height) - 2)
    guard w > 2 * ex + 2, h > 2 * ey + 2 else { return nil }
    var best = ey * w + ex
    for y in ey..<(h - ey) {
        for x in ex..<(w - ex) where dist[y * w + x] > dist[best] { best = y * w + x }
    }
    return CardSpots(text: point(word.x, word.y), padding: point(best % w, best / w), room: Double(dist[best]) / 3)
}

/// Where views are in a window of their own (window points), as SwiftUI lays them out: SwiftUI gives no accessibility tree
/// to find them by in the app itself, with no assistive app asking.
final class Frames {
    var all: [String: CGRect] = [:]
}

extension View {
    /// Its frame in its hosting view (top-left points), kept in `frames` under `name`.
    func framed(_ name: String, _ frames: Frames) -> some View {
        onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { frames.all[name] = $0 }
    }
}

/// A frame kept by `framed`, in the window's points (its content is that hosting view, from the window's corner).
@MainActor func windowFrame(_ name: String, _ frames: Frames, _ window: NSWindow) -> NSRect? {
    guard let r = frames.all[name], let host = window.contentView else { return nil }
    return NSRect(x: r.minX, y: host.bounds.height - r.maxY, width: r.width, height: r.height)
}

/// A window of its own off screen, showing `view` with the app's model and look.
@MainActor func cardWindow<V: View>(_ view: V, model: AppModel) async -> SmokeWindow {
    let rect = NSRect(x: -9000, y: 300, width: 700, height: 560)
    let window = SmokeWindow(contentRect: rect, styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: view.environment(model).lookScheme().frame(width: rect.width, height: rect.height))
    window.setFrame(rect, display: true)
    window.orderFrontRegardless()
    window.makeKey()
    window.looksInFront = true
    await settle(1.5)
    return window
}

/// Clicks cards in their own window: each on its words and on its padding; `opened` says whether a click opened it.
@MainActor func clickCards(_ cards: [(place: String, name: String, skip: Double, line: Int)], frames: Frames, window: NSWindow,
                           reset: () -> Void, opened: (String) -> (Bool, String)) async -> [CardClick] {
    guard let px = WindowPixels(window) else { check("clicks: cards captured", false); return [] }
    var out: [CardClick] = [], dots: [(NSPoint, CGColor)] = []
    for card in cards {
        guard let frame = windowFrame(card.name, frames, window), let s = spots(frame, px, skip: card.skip, line: card.line) else {
            check("clicks: \(card.name) is drawn, with words", false, "frames \(frames.all)")
            continue
        }
        for (spot, p) in [("words", s.text), ("padding", s.padding)] {
            reset()
            await settle(0.6)                                      // past a double click
            let (reached, hit) = await clickAt(window, p)
            let (ok, detail) = opened(card.name)
            dots.append((p, spot == "words" ? CGColor(red: 1, green: 0, blue: 0, alpha: 1) : CGColor(red: 0, green: 0.4, blue: 1, alpha: 1)))
            out.append(CardClick(place: card.place, spot: spot, did: ok, reachedList: reached, hit: hit,
                                 detail: "\(card.name) at \(Int(p.x)),\(Int(p.y)): \(detail)"))
        }
    }
    keepMarked(px, dots, cards.first?.place ?? "cards")
    return out
}

/// One click and what it did, for the table.
struct CardClick {
    let place: String
    let spot: String
    let did: Bool
    let reachedList: Bool
    let hit: String
    let detail: String
}

@MainActor var cardClickNumber = 9000

/// A click at `p` (window points) as the mouse makes one, through the app's own queue: down, and up 60 ms later. Whether
/// a table view was given the mouse-down, and the view the window hit there.
@MainActor func clickAt(_ window: NSWindow, _ p: NSPoint) async -> (reachedList: Bool, hit: String) {
    let view = window.contentView?.superview?.hitTest(p)
    if let view { FirstMouse.take(view) }
    let hit = view.map { String(String(describing: type(of: $0)).prefix(48)) } ?? "-"
    let downs = TableDowns.count
    cardClickNumber += 1
    for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
        if let e = NSEvent.mouseEvent(with: type, location: p, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                      windowNumber: window.windowNumber, context: nil, eventNumber: cardClickNumber, clickCount: 1,
                                      pressure: type == .leftMouseUp ? 0 : 1) { NSApp.postEvent(e, atStart: false) }
        await settle(0.06)
    }
    await settle(0.7)
    return (TableDowns.count > downs, hit)
}

/// The table views in a view, the new ones since `before`.
@MainActor func tables(in view: NSView, besides before: [NSTableView] = []) -> [NSTableView] {
    func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
    return all(view).compactMap { $0 as? NSTableView }.filter { t in !before.contains { $0 === t } }
}

/// A row's frame in its window: the part of it in sight (a sidebar's rows run on under the window's edge).
@MainActor func rowFrame(_ table: NSTableView, _ row: Int) -> NSRect {
    table.convert(table.rect(ofRow: row).intersection(table.visibleRect), to: nil)
}

/// The answers a stand-in core gives these checks.
struct ClickStub: ClientTransport {
    let answer: @Sendable (_ method: String, _ path: String) -> (Int, Data)

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let (status, data) = answer(request.method.rawValue, baseURL.path + (request.path ?? ""))
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

/// Clicks a list's rows: on the words of the first and third, on the padding of the second and fourth, each a row that
/// isn't picked yet. `reset` runs before each click, `did` says whether the click opened row `i`.
@MainActor func clickRows(_ place: String, _ table: NSTableView, rows: [Int], window: NSWindow, skip: Double, line: Int,
                          again: Bool = false, reset: () -> Void, did: (Int) -> (Bool, String)) async -> [CardClick] {
    TableDowns.watch(type(of: table))
    reset()
    await settle(0.6)
    guard let px = WindowPixels(window) else { check("clicks: \(place) captured", false); return [] }
    var out: [CardClick] = [], dots: [(NSPoint, CGColor)] = []
    for (n, row) in rows.enumerated() {
        guard let s = spots(rowFrame(table, row), px, skip: skip, line: line) else {
            check("clicks: \(place) row \(row) has words to click", false, "frame \(rowFrame(table, row))")
            continue
        }
        let onText = n % 2 == 0, p = onText ? s.text : s.padding
        dots.append((p, onText ? CGColor(red: 1, green: 0, blue: 0, alpha: 1) : CGColor(red: 0, green: 0.4, blue: 1, alpha: 1)))
        reset()
        await settle(0.3)
        let (reached, hit) = await clickAt(window, p)
        let (ok, detail) = did(row)
        out.append(CardClick(place: place, spot: onText ? "words" : "padding", did: ok, reachedList: reached, hit: hit,
                             detail: "row \(row) at \(Int(p.x)),\(Int(p.y))\(onText ? "" : " (\(Int(s.room)) pt clear)"): \(detail)"))
    }
    // the row picked last, clicked again on its words and on its padding (its thread put away first): it opens again
    if again, let row = rows.last, let s = spots(rowFrame(table, row), px, skip: skip, line: line) {
        for (spot, p) in [("words", s.text), ("padding", s.padding)] {
            reset()
            await settle(0.6)                                      // past a double click
            let (reached, hit) = await clickAt(window, p)
            let (ok, detail) = did(row)
            out.append(CardClick(place: "\(place), picked, clicked again", spot: spot, did: ok, reachedList: reached, hit: hit,
                                 detail: "row \(row) at \(Int(p.x)),\(Int(p.y)): \(detail)"))
        }
    }
    keepMarked(px, dots, place)
    return out
}

/// The place with its spots marked, into KEYS_SMOKE_SHOTS/clicks-<place>.png.
func keepMarked(_ px: WindowPixels, _ dots: [(NSPoint, CGColor)], _ place: String) {
    guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let image = px.marked(dots),
          let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: dir).appendingPathComponent("clicks-\(place.replacingOccurrences(of: " ", with: "-")).png") as CFURL,
                                                     "public.png" as CFString, 1, nil) else { return }
    CGImageDestinationAddImage(dest, image, nil)
    CGImageDestinationFinalize(dest)
}

/// Every kind of card, clicked on its words and on its padding; a check for each, and the table of what each click did.
@MainActor func cardClickChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    let now = Date().timeIntervalSince1970
    TableDowns.watch(NSTableView.self)
    TableDowns.watch(NSOutlineView.self)
    print("clicks: active \(NSApp.isActive), key window \(window.isKeyWindow), ours \(NSApp.keyWindow === window)")
    // as a window in front: a list in one that isn't key picks nothing on a click (with FirstMouse, as a person's click)
    let looked = window.looksInFront
    window.looksInFront = true
    defer { window.looksInFront = looked }
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    for p in nav.panels.tree.leaves where p.id != nav.panels.focused { nav.panels.close(p.id) }
    nav.search = ""
    window.makeFirstResponder(nil)

    var rows: [CardClick] = []
    rows += await threadListClicks(model: model, nav: nav, window: window)
    rows += await inboxClicks(model: model, nav: nav, window: window, now: now)
    rows += await needsYouClicks(model: model, nav: nav, window: window, now: now)
    rows += await sidebarClicks(model: model, nav: nav, window: window)
    rows += await searchClicks(model: model, nav: nav, window: window)
    rows += await projectCardClicks(model: model)
    rows += await todayCardClicks(model: model)

    print("CLICKS | place | on | opened it | the list got the mouse-down | view hit | detail")
    for r in rows {
        print("CLICKS | \(r.place) | \(r.spot) | \(r.did ? "yes" : "NO") | \(r.reachedList ? "yes" : "no") | \(r.hit) | \(r.detail)")
    }
    for place in rows.map(\.place).reduce(into: [String](), { if !$0.contains($1) { $0.append($1) } }) {
        let mine = rows.filter { $0.place == place }
        let words = mine.filter { $0.spot == "words" }, padding = mine.filter { $0.spot == "padding" }
        let summary = mine.map { "\($0.spot) \($0.did ? "opened" : "did nothing")" }.joined(separator: ", ")
        let what = place.hasSuffix(", picked, clicked again")
            ? "\(place.dropLast(", picked, clicked again".count)) clicked again while it's picked opens it again, on its words as on its padding"
            : "a click on the words of \(place) opens it, as a click on its padding does"
        check(what, !words.isEmpty && !padding.isEmpty && mine.allSatisfy(\.did), summary)
    }
    nav.search = ""
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    await settle(0.6)
}

/// A channel's threads (ThreadRow): a click picks the row, which opens its thread.
@MainActor func threadListClicks(model: AppModel, nav: Navigator, window: SmokeWindow) async -> [CardClick] {
    nav.sidebar = .today
    await settle(0.8)
    let before = tables(in: window.contentView!)
    nav.sidebar = .channel(3)
    await settle(1.5)
    let ids = model.channelCache[3]?.map(\.id) ?? []                       // its rows, in order (no topic above them)
    guard let list = tables(in: window.contentView!, besides: before).first, list.numberOfRows >= 4, ids.count >= 4 else {
        check("clicks: the channel's threads are a list", false); return []
    }
    return await clickRows("a channel's thread", list, rows: [0, 1, 2, 3], window: window, skip: 40, line: 0,
                           reset: { nav.thread = nil }) { row in
        (nav.thread == ids[row], "thread \(nav.thread.map(String.init) ?? "none")")
    }
}

/// The inbox's rows (InboxRow), in its panel: a click picks the row, which jumps to its post.
@MainActor func inboxClicks(model: AppModel, nav: Navigator, window: SmokeWindow, now: Double) async -> [CardClick] {
    let agent = member(5, "configurate", "Configurate")
    let items = (0..<4).map { i in
        InboxItem(why: "mention", message: decode(Message.self, ["id": 7100 + i, "channel_id": 3, "thread_id": 100 + i, "author": agent,
                                                                  "body": "@james the angles for thread \(i) are up", "kind": "message",
                                                                  "meta": [String: Any](), "created_at": now - Double(60 * i), "deleted": false,
                                                                  "reply_count": 0, "attachments": [Any](), "attachment_count": 0,
                                                                  "reactions": [Any](), "mentions": ["james"]]),
                  unread: false, threadId: 100 + i, threadTitle: "Thread \(i)")
    }
    model.inboxCache = InboxPage(items: items, cursor: 0, unread: 0)
    nav.show(thread: 100)
    await settle(0.4)
    let before = tables(in: window.contentView!)
    nav.openList(.inbox)
    await settle(1.6)
    defer { for p in nav.panels.tree.leaves where p.content?.shownList == .inbox { nav.panels.close(p.id) } }
    let above = model.shownApprovals().isEmpty ? 0 : 1                      // the approvals' cards, a row of their own
    guard let list = tables(in: window.contentView!, besides: before).first, list.numberOfRows >= above + 4 else {
        check("clicks: the inbox is a list", false); return []
    }
    return await clickRows("an inbox row", list, rows: (0..<4).map { above + $0 }, window: window, skip: 40, line: 1, again: true,
                           reset: { nav.thread = nil }) { row in
        (nav.thread == 100 + row - above, "thread \(nav.thread.map(String.init) ?? "none")")
    }
}

/// Needs you's rows (NeedsYouRow), in its panel: a click picks the row, which jumps to its post.
@MainActor func needsYouClicks(model: AppModel, nav: Navigator, window: SmokeWindow, now: Double) async -> [CardClick] {
    let agent = member(5, "configurate", "Configurate")
    let items = (0..<4).map { i in
        NeedsYouItem(kind: "question", message: decode(Message.self, ["id": 7200 + i, "channel_id": 3, "thread_id": 100 + i, "author": agent,
                                                                       "body": "@james which angle for thread \(i)?", "kind": "message",
                                                                       "meta": [String: Any](), "created_at": now - Double(60 * i), "deleted": false,
                                                                       "reply_count": 0, "attachments": [Any](), "attachment_count": 0,
                                                                       "reactions": [Any](), "mentions": ["james"]]),
                     thread: ThreadRef(id: 100 + i, title: "Thread \(i)"), channel: ChannelBrief(id: 3, name: "c3", kind: "channel"))
    }
    model.keepNeedsYou(items)
    model.keepNeedsRecords([])
    nav.show(thread: 100)
    await settle(0.4)
    let before = tables(in: window.contentView!)
    nav.openList(.needsYou)
    await settle(1.6)
    defer { for p in nav.panels.tree.leaves where p.content?.shownList == .needsYou { nav.panels.close(p.id) } }
    // a device waiting, then the approvals, above the posts; newest first, so the first post is thread 100's
    let above = (model.waitingDevices.isEmpty ? 0 : 1) + model.shownApprovals().count
    guard let list = tables(in: window.contentView!, besides: before).first, list.numberOfRows >= above + 4 else {
        check("clicks: Needs you is a list", false); return []
    }
    return await clickRows("a Needs you row", list, rows: (0..<4).map { above + $0 }, window: window, skip: 40, line: 1, again: true,
                           reset: { nav.thread = nil }) { row in
        (nav.thread == 100 + row - above, "thread \(nav.thread.map(String.init) ?? "none")")
    }
}

/// The sidebar: a channel's row (it opens the channel) and Needs you's (it opens its panel).
@MainActor func sidebarClicks(model: AppModel, nav: Navigator, window: SmokeWindow) async -> [CardClick] {
    nav.sidebar = .today
    await settle(0.8)
    guard let sidebar = tables(in: window.contentView!).min(by: { $0.convert($0.bounds, to: nil).minX < $1.convert($1.bounds, to: nil).minX }) else {
        check("clicks: the sidebar is a list", false); return []
    }
    // its rows (the layout is yours: groups and folds move them), from where the list puts each one picked
    @MainActor func row(of item: SidebarItem) async -> Int? {
        nav.sidebar = item
        await settle(0.5)
        return sidebar.selectedRow >= 0 ? sidebar.selectedRow : nil
    }
    var channel: [Int: Int] = [:], rows: [Int] = []
    for id in [3, 4, 5] {
        if let r = await row(of: .channel(id)) { channel[r] = id; rows.append(r) }
    }
    let today = await row(of: .today)
    print("clicks: the sidebar's \(sidebar.numberOfRows) rows; c3, c4, c5 at \(rows), Today at \(today ?? -1)")
    guard rows.count == 3, let today else { check("clicks: the sidebar's channels found", false, "rows \(rows)"); return [] }
    let channels = await clickRows("a channel in the sidebar", sidebar, rows: [rows[1], rows[2], rows[0], rows[2]], window: window,
                                   skip: 26, line: 0, reset: { nav.sidebar = .today }) { row in
        (nav.sidebar == channel[row].map(SidebarItem.channel), "sidebar \(String(describing: nav.sidebar))")
    }
    // Needs you is under Today unless you've moved it (app.sidebar.items): the check says what opened
    @MainActor func needsOpen() -> Bool { nav.panels.tree.leaves.contains { $0.content?.shownList == .needsYou } }
    let panel = await clickRows("Needs you in the sidebar", sidebar, rows: [today + 1, today + 1], window: window, skip: 26, line: 0, reset: {
        for p in nav.panels.tree.leaves where p.content?.shownList == .needsYou { nav.panels.close(p.id) }
        nav.sidebar = .today
    }) { _ in (needsOpen(), needsOpen() ? "its panel open" : "no panel") }
    for p in nav.panels.tree.leaves where p.content?.shownList == .needsYou { nav.panels.close(p.id) }
    return channels + panel
}

/// The stand-in core for search and a project's board.
@MainActor func answerClicks(_ api: API) {
    let james = #"{"id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "human"}"#
    @Sendable func post(_ id: Int, _ thread: Int) -> String {
        #"{"id": "post_\#(id)", "thread": "thr_\#(thread)", "channel": "ch_3", "author": \#(james), "text": "The relay for thread \#(thread - 100) is up.", "created_at": "2026-10-19T14:0\#(thread % 10):00Z"}"#
    }
    @Sendable func thread(_ id: Int) -> String {
        #"{"id": "thr_\#(id)", "channel": "ch_3", "title": "Thread \#(id - 100)", "created_at": "2026-10-19T13:00:00Z", "replies": 1}"#
    }
    let card = #"{"id": "item_12", "ref": "PFE-12", "level": "task", "kind": "feature", "title": "Ship the Singapore relay", "state": "In progress", "category": "active", "owner": "configurate", "project": "PFE", "rank": "a", "ready": true, "revision": 4, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:20:00Z", "post_count": 2}"#
    // SearchPosts as the typed call answers it (TYPES-11): the posts and their threads, the task PFE-12 in Linked
    let found = TypedJSON.data([
        "posts": (100..<104).map { TypedJSON.post($0 * 10, thread: $0, by: 9, "The relay for thread \($0 - 100) is up.",
                                                  at: "2026-10-19T14:0\($0 % 10):00Z") },
        "threads": (100..<104).map { ["id": TypedJSON.id("thr", $0), "channel": TypedJSON.id("ch", 3), "title": "Thread \($0 - 100)",
                                      "createdAt": "2026-10-19T13:00:00Z", "replies": 1] },
        "items": [["task": TypedJSON.id("task", 12)]],
        "linked": ["members": [TypedJSON.james],
                   "threads": (100..<104).map { TypedJSON.threadSummary($0, title: "Thread \($0 - 100)") },
                   "tasks": [["id": TypedJSON.id("task", 12), "ref": "PFE-12", "title": "Ship the Singapore relay",
                              "state": ["name": "In progress", "category": "CATEGORY_ACTIVE"]]]]])
    let project = #"{"id": "item_1", "ref": "PFE", "level": "project", "kind": "project", "title": "Pointman for Editors", "state": "Active", "category": "active", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z"}"#
    BoardV1.answer(api, with: ClickStub { method, path in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
        }
        if method == "POST", path.hasSuffix("/posts:search") { return (200, found) }
        if method == "GET", path.contains("/items/item_12/posts") { return (200, Data(#"{"items": []}"#.utf8)) }
        if method == "GET", path.contains("/evidence") { return (200, Data("[]".utf8)) }
        if method == "GET", path.contains("/items/PFE-12") || path.contains("/items/item_12") { return (200, Data(card.utf8)) }
        if method == "GET", path.contains("/items"), path.contains("level=project") { return (200, Data(#"{"items": [\#(project)]}"#.utf8)) }
        if method == "GET", path.contains("/items") { return (200, Data(#"{"items": [\#(card)]}"#.utf8)) }
        if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
        if method == "GET", path.contains("/sprints") || path.contains("/milestones") { return (200, Data("[]".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
}

/// Search's task and threads (SearchTaskRow and SearchHitRow, buttons in a list): a click opens the task's card, or the thread.
@MainActor func searchClicks(model: AppModel, nav: Navigator, window: SmokeWindow) async -> [CardClick] {
    guard let api = model.api else { check("clicks: an API", false); return [] }
    answerClicks(api)
    _ = try? await model.workspaceID(BoardV1(api))
    nav.sidebar = .today
    await settle(0.6)
    let before = tables(in: window.contentView!)
    nav.search = "relay"
    for _ in 0..<20 where tables(in: window.contentView!, besides: before).first.map({ $0.numberOfRows < 4 }) ?? true { await settle(0.25) }
    defer { nav.search = "" }
    guard let list = tables(in: window.contentView!, besides: before).first, list.numberOfRows >= 4 else {
        check("clicks: search's results are a list", false, "rows \(tables(in: window.contentView!, besides: before).first?.numberOfRows ?? -1)")
        return []
    }
    // "4 threads" above them, then the four, best first (their order is search's): a click opens one of them
    let above = list.numberOfRows - 4
    let threads = await clickRows("a search result", list, rows: (0..<4).map { above + $0 }, window: window, skip: 40, line: 0,
                                  reset: { nav.thread = nil }) { _ in
        ((100..<104).contains(nav.thread ?? 0), "thread \(nav.thread.map(String.init) ?? "none")")
    }
    // "1 task" above it, at the top (thread 9495): a click on its words, then its padding, opens its card over the thread.
    // After the thread clicks the off-screen list can still have its row unmeasured (24 pt, no words drawn; sampled 22 Oct,
    // the app idle): wait up to 2 s for its height first, as other checks wait for what they need
    var height = rowFrame(list, 1).height, waited = 0.0
    while height < 30, waited < 2 {
        await settle(0.1)
        waited += 0.1
        height = rowFrame(list, 1).height
    }
    check("clicks: search's task row is measured before it's clicked", height >= 30,
          "row 1 \(Int(height)) pt tall after \(String(format: "%.1f", waited)) s (an unmeasured row is 24)")
    guard height >= 30 else { return threads }
    let tasks = await clickRows("a search task", list, rows: [1, 1], window: window, skip: 0, line: 0, reset: { nav.detailPath = [] }) { _ in
        (nav.detailPath == [.item("PFE-12")], "path \(nav.detailPath)")
    }
    nav.detailPath = []
    return threads + tasks
}

/// A project's card (ProjectCard): drawn as its board's column draws one (ProjectBoard.swift), a button that drags and
/// takes drops, with its menu; a click opens it.
@MainActor func projectCardClicks(model: AppModel) async -> [CardClick] {
    guard let api = model.api else { return [] }
    answerClicks(api)
    guard let item = try? await BoardV1(api).allItems(.init(project: "PFE"), in: "ws_1").first else {
        check("clicks: a project's card from core", false); return []
    }
    let frames = Frames(), opened = Locked(0)
    let column = ScrollView {
        VStack(alignment: .leading, spacing: Space.s) {
            Button { opened.withLock { $0 += 1 } } label: { ProjectCard(item: item, state: nil, person: { _ in nil }, selected: false) }
                .buttonStyle(.plain)
                .draggable(item.id) { ProjectCard(item: item).frame(width: 240).environment(model) }
                .dropDestination(for: String.self) { _, _ in false }
                .contextMenu { Button("Copy \(item.ref ?? "")") {} }
                .framed("its card", frames)
        }
        .frame(width: 280)
        .padding(Space.l)
    }
    let window = await cardWindow(column, model: model)
    defer { window.orderOut(nil) }
    return await clickCards([("a project's card", "its card", 0, 1)], frames: frames, window: window,
                            reset: { opened.withLock { $0 = 0 } }) { _ in
        let n = opened.withLock { $0 }
        return (n == 1, "opened \(n) times")
    }
}

/// Today's Waiting on you cards and Done today's lines (PaneCardList and PaneLines, buttons): a click opens its link.
@MainActor func todayCardClicks(model: AppModel) async -> [CardClick] {
    func card(_ i: Int) -> PaneBlock.Item {
        PaneBlock.Item(id: "post_\(7300 + i)", title: "Thread \(i)", subtitle: "@james which angle for thread \(i)?", badge: "Question",
                       icon: "questionmark.bubble.fill", tone: .needsYou, link: "messageboard://thread/\(100 + i)?post=\(7300 + i)",
                       avatar: "configurate", context: "#c3")
    }
    let line = PaneBlock.Item(id: "post_7400", title: "Shipped the relay for thread 3", link: "messageboard://thread/103?post=7400",
                              avatar: "configurate")
    let frames = Frames(), opened = Locked<[String]>([])
    let page = ScrollView {
        VStack(alignment: .leading, spacing: Space.l) {
            PaneCardList(id: "needs_you", items: [card(0)], tap: false, limit: nil).framed("card 0", frames)
            PaneCardList(id: "needs_you", items: [card(1)], tap: false, limit: nil).framed("card 1", frames)
            PaneLines(id: "done", items: [line], tap: false, limit: nil).framed("a line", frames)
        }
        .padding(Space.l)
    }
    .environment(\.openURL, OpenURLAction { url in
        opened.withLock { $0.append(url.absoluteString) }
        return .handled
    })
    let window = await cardWindow(page, model: model)
    defer { window.orderOut(nil) }
    let links = ["card 0": "thread/100", "card 1": "thread/101", "a line": "thread/103"]
    return await clickCards([("a Today card", "card 0", 40, 1), ("a Today card", "card 1", 40, 1), ("a Done today line", "a line", 30, 0)],
                            frames: frames, window: window, reset: { opened.withLock { $0 = [] } }) { name in
        let urls = opened.withLock { $0 }
        return (urls.count == 1 && urls[0].contains(links[name] ?? "-"), "opened \(urls)")
    }
}
