import AppKit
import SwiftUI

// Show in Finder (James, thread 649 [16301]): a post's file that's on this Mac too, in the watched folder core says
// (FolderOut.root), shows in Finder by ⇧F on the post and on the file's page; one missing here, or there with another
// size, offers nothing. A folder of the smoke's own stands in for the watched folder and for ~, a stand-in core
// answers, and Finder is never opened: LocalFiles.reveal only records. `KEYS_SMOKE_ONLY=finder` runs just these; with
// KEYS_SMOKE_SHOTS set, the file's page with its Show in Finder is kept as finder-page-day.png and -night.png.

/// root/path as LocalFiles finds it: ~ expanded, a path that would leave the folder refused, a file there only with
/// one of its sizes.
@MainActor func finderPathChecks(home: URL, file: URL, size: Int) {
    typealias L = LocalFiles
    let root = home.appending(path: "youtube").path
    check("Show in Finder: root/path, under a full root and under ~/…, with ~ your home",
          L.place(of: "eng/publish/captions.srt", under: root, home: home)?.path == file.path
            && L.place(of: "eng/publish/captions.srt", under: "~/youtube", home: home)?.path == file.path
            && L.place(of: "youtube/eng/publish/captions.srt", under: "~", home: home)?.path == file.path,
          "\(String(describing: L.place(of: "eng/publish/captions.srt", under: "~/youtube", home: home)))")
    let refused = ["../secret.txt", "eng/../../secret.txt", "/etc/hosts", "~/secret.txt", ""]
        .filter { L.place(of: $0, under: "~/youtube", home: home) != nil }
    check("Show in Finder: a path with .., a full path, ~ or none is refused, and so is a root that isn't a full path",
          refused.isEmpty && L.place(of: "a.srt", under: "youtube", home: home) == nil
            && L.place(of: "a.srt", under: "~james/youtube", home: home) == nil,
          "taken: \(refused)")
    let missing = home.appending(path: "youtube/eng/publish/gone.srt")
    check("Show in Finder: there with one of its sizes (or any, none known); not with another size, missing, or a folder",
          L.present(file, sizes: [size]) && L.present(file, sizes: [1, size]) && L.present(file, sizes: [])
            && !L.present(file, sizes: [size + 1]) && !L.present(missing, sizes: [size])
            && !L.present(home.appending(path: "youtube/eng"), sizes: []))
}

@MainActor func finderChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("finder: an API", false); return }
    let fm = FileManager.default
    let scratch = fm.temporaryDirectory.appending(path: "keys-smoke-finder-\(getpid())")
    defer { try? fm.removeItem(at: scratch) }
    let home = scratch.appending(path: "home"), publish = home.appending(path: "youtube/eng/publish")
    let captions = publish.appending(path: "captions.srt"), edited = publish.appending(path: "edited.srt")
    let text = Data("1\n00:00:00,000 --> 00:00:02,400\nThe flow, with Spacesheep.\n".utf8)
    do {
        try fm.createDirectory(at: publish, withIntermediateDirectories: true)
        try text.write(to: captions)
        try (text + Data("more\n".utf8)).write(to: edited)                  // there, but changed since it was shared
    } catch {
        check("finder: its own watched folder", false, "\(error)")
        return
    }
    finderPathChecks(home: home, file: captions, size: text.count)

    let revealed = Locked<[URL]>([])
    let (reveal, homeBefore) = (LocalFiles.shared.reveal, LocalFiles.shared.home)
    LocalFiles.shared.reveal = { url in revealed.withLock { $0.append(url) } }
    LocalFiles.shared.home = home
    LocalFiles.shared.forget()                                               // what earlier checks' cores said
    defer { LocalFiles.shared.reveal = reveal; LocalFiles.shared.home = homeBefore; LocalFiles.shared.forget() }

    let sent = Locked<[String]>([]), bodies = Locked<[String]>([])
    let james = #"{"id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "human"}"#
    let thumbs = #"{"id": "mem_5", "handle": "thumbs", "name": "Thumbs", "kind": "agent"}"#
    let n = text.count
    /// a file as a post has it: its name, never its path
    func attached(_ id: Int, _ name: String) -> String {
        let rendition = #"{"role": "file", "name": "\#(name)", "mime": "application/x-subrip", "size": \#(n), "sha256": "keys-smoke-finder-\#(id)", "url": "/media/keys-smoke-finder-\#(id)/\#(name)"}"#
        return #"{"id": "file_\#(id)", "name": "\#(name)", "kind": "other", "version": "ver_\#(id)1", "number": 1, "role": "file", "mime": "application/x-subrip", "size": \#(n), "url": "/media/keys-smoke-finder-\#(id)/\#(name)", "renditions": [\#(rendition)]}"#
    }
    /// the whole file (GetFile, in /next's JSON): its path, and the size its machine read
    func whole(_ id: Int, _ path: String) -> String {
        let name = (path as NSString).lastPathComponent
        let rendition = #"{"role": "file", "name": "\#(name)", "mime": "application/x-subrip", "size": "\#(n)", "sha256": "keys-smoke-finder-\#(id)", "url": "/media/keys-smoke-finder-\#(id)/\#(name)"}"#
        let version = #"{"id": {"value": "ver_\#(id)1"}, "number": 1, "at": "2026-10-21T01:21:00Z", "by": {"value": "mem_5"}, "renditions": [\#(rendition)], "meta": {}, "source": {"path": "\#(path)", "size": \#(n)}}"#
        let file = #"{"id": {"value": "file_\#(id)"}, "name": "\#(name)", "other": {}, "project": "eng", "path": "\#(path)", "createdAt": "2026-10-21T01:21:00Z", "updatedAt": "2026-10-21T01:21:00Z", "versionCount": 1, "latest": \#(version), "versions": [\#(version)]}"#
        return #"{"file": \#(file), "linked": {"members": [{"id": {"value": "mem_5"}, "handle": "thumbs", "name": "Thumbs", "kind": "KIND_AGENT"}]}}"#
    }
    func post(_ id: Int, _ text: String, by: String, file: String? = nil) -> String {
        let at = ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_500_000 + Double(id % 100) * 60))
        return #"{"id": "post_\#(id)", "thread": "thr_150", "channel": "ch_3", "author": \#(by), "text": "\#(text)", "created_at": "\#(at)", "files": [\#(file ?? "")]}"#
    }
    let posts = [post(1500, "The captions for the Spacesheep video.", by: thumbs, file: attached(9501, "captions.srt")),
                 post(1501, "And last week's, which went.", by: thumbs, file: attached(9502, "gone.srt")),
                 post(1502, "The edited ones, before I changed them.", by: thumbs, file: attached(9503, "edited.srt")),
                 post(1503, "Thanks, can I see them in Finder?", by: james)]
    let head = #"{"id": "thr_150", "channel": "ch_3", "title": "Captions", "created_at": "2026-10-21T01:00:00Z", "replies": 3, "posts": [\#(posts.joined(separator: ", "))]}"#
    let wholes = [9501: whole(9501, "eng/publish/captions.srt"), 9502: whole(9502, "eng/publish/gone.srt"),
                  9503: whole(9503, "eng/publish/edited.srt")]
    BoardV1.answer(api, with: TaskSmokeStub(sent: sent, bodies: bodies) { method, path in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
        }
        let route = String(path.split(separator: "?").first ?? "")
        if method == "GET", route.hasSuffix("/folder") {                      // the Mac's watched folder, as its node sent it
            return (200, Data(#"{"folder": {"root": "~/youtube", "updatedAt": "2026-10-21T01:20:00Z"}}"#.utf8))
        }
        if method == "GET", route.hasSuffix("/syncs") { return (200, Data("{}".utf8)) }
        if method == "GET", route.hasSuffix("/notes") { return (200, Data("{}".utf8)) }
        if method == "GET", path.contains("/threads/thr_150"), !path.contains("/threads/thr_150/") { return (200, Data(head.utf8)) }
        if method == "GET", let id = wholes.keys.first(where: { path.hasSuffix("/files/file_\($0)") }), let body = wholes[id] {
            return (200, Data(body.utf8))
        }
        if method == "GET", path.contains("/follows") { return (200, Data("[]".utf8)) }
        if method == "POST", path.hasSuffix("/read") { return (204, Data()) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    if let h = try? JSONDecoder().decode(BoardV1.Thread.self, from: Data(head.utf8)) {
        model.threadCache[150] = V1Models.detail(h, posts: h.posts ?? [], pins: [])
    }
    model.adoptConfig(AppConfig(version: 960, values: [AppConfig.vimKey: .bool(false)]))
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    nav.detailPath = []
    nav.panels.show(thread: 150)
    nav.show(thread: 150)
    window.makeFirstResponder(nil)
    let wanted = captions.standardizedFileURL.path
    for _ in 0..<24 where LocalFiles.shared.here[9501] == nil { await settle(0.25) }
    await settle(0.8)                                                         // the other two looked at too
    let here = LocalFiles.shared.here
    check("a post's file in the watched folder is found there (its menus show Show in Finder); one missing, and one there "
          + "with another size, aren't",
          here[9501]?.path == wanted && here[9502] == nil && here[9503] == nil,
          "here \(here.mapValues(\.path))")

    // ⇧F on the selected post: its file in Finder; on a post whose file isn't here, or with none, it says so
    nav.postsFocus = true
    await settle(0.5)
    model.notice = nil
    await press("g", "g", window: window, gap: 0.2)                         // 1500, the captions'
    await press("shift+f", window: window)
    for _ in 0..<12 where revealed.withLock({ $0.isEmpty }) { await settle(0.25) }
    check("⇧F on a post whose file is on this Mac shows it in Finder", revealed.withLock { $0.map(\.path) } == [wanted],
          "revealed \(revealed.withLock { $0 }), notice \(model.notice ?? "none")")
    await press("j", "shift+f", window: window)                             // 1501: its file isn't here
    await settle(0.8)
    let gone = model.notice
    model.notice = nil
    await press("shift+g", "shift+f", window: window)                       // 1503: no file
    await settle(0.8)
    check("⇧F on a post whose file isn't on this Mac, or with no file, says so and opens nothing",
          revealed.withLock { $0.count } == 1 && gone == "That post's file isn't on this Mac" && model.notice == "That post has no file",
          "revealed \(revealed.withLock { $0 }), notices \(gone ?? "none"), \(model.notice ?? "none")")

    // the file's page: ⇧F there too; once the file's gone from the Mac, it says so and Show in Finder goes
    @MainActor func views(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(views) }
    @MainActor func openPage() async -> String {
        nav.detailPath = []
        model.notice = nil
        await settle(0.4)
        // as a click on the post's file leaves it: the window's SwiftUI content has the keys, not the posts' own key view,
        // so the page's focus (AssetPager's @FocusState) can take them
        let content = window.contentView.map(views)?.filter { String(describing: type(of: $0)).hasPrefix("NSHostingView") }
            .max { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
        window.makeFirstResponder(content)
        if let m = model.threadCache[150]?.posts.first(where: { $0.id == 1500 }), let a = m.attachments.first {
            nav.open(a.route(in: m))
        }
        for _ in 0..<20 where nav.detailPath.isEmpty { await settle(0.25) }
        await settle(1.5)
        return String(describing: window.firstResponder.map { type(of: $0) })
    }
    let focusedOn = await openPage()
    await press("shift+f", window: window)
    for _ in 0..<12 where revealed.withLock({ $0.count }) < 2 { await settle(0.25) }
    check("⇧F on the file's page shows it in Finder", revealed.withLock { $0.map(\.path) } == [wanted, wanted],
          "revealed \(revealed.withLock { $0 }), path \(nav.detailPath), first responder on opening \(focusedOn), now \(String(describing: window.firstResponder.map { type(of: $0) }))")
    try? fm.removeItem(at: captions)
    model.notice = nil
    await press("shift+f", window: window)
    await settle(0.8)
    check("once the file's gone from the Mac, ⇧F on its page says so, and Show in Finder goes",
          revealed.withLock { $0.count } == 2 && model.notice == "That file isn't on this Mac" && LocalFiles.shared.here[9501] == nil,
          "revealed \(revealed.withLock { $0 }), notice \(model.notice ?? "none"), here \(LocalFiles.shared.here.mapValues(\.path))")

    // the page with its Show in Finder, the file back, by day and by night
    if let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], (try? text.write(to: captions)) != nil {
        _ = await openPage()
        for _ in 0..<12 where LocalFiles.shared.here[9501] == nil { await settle(0.25) }
        let theme = UserDefaults.standard.string(forKey: Look.key), appearance = window.appearance
        for (look, named) in [("day", NSAppearance.Name.aqua), ("night", .darkAqua)] {
            UserDefaults.standard.set(look, forKey: Look.key)
            ActiveLook.shared.reload()
            window.appearance = NSAppearance(named: named)
            await settle(0.9)
            if let image = capture(window), let dest = CGImageDestinationCreateWithURL(
                URL(fileURLWithPath: shots).appendingPathComponent("finder-page-\(look).png") as CFURL, "public.png" as CFString, 1, nil) {
                CGImageDestinationAddImage(dest, image, nil)
                CGImageDestinationFinalize(dest)
            }
        }
        UserDefaults.standard.set(theme, forKey: Look.key)
        ActiveLook.shared.reload()
        window.appearance = appearance
        await settle(0.4)
    }
    let folders = sent.withLock { $0 }.filter { $0.split(separator: "?").first?.hasSuffix("/folder") == true }.count
    check("core's watched folder is asked for once, however many files are looked at", folders == 1, "\(folders) asks")
    nav.detailPath = []
    model.notice = nil
    await settle(0.4)
}
