import AppKit
import Foundation

// Show in Finder (James, thread 649 [16301]: "a 'Show in finder' button for macos when we have local files being
// shared"). A board file's path is relative to the watched folder of the machine that shared it, and core keeps that
// folder: FolderOut.root, from the file list the Mac's node last sent (the folder browse's, MacView). The file here
// is root/path. It's offered only when it's there with one of its versions' sizes (no hashing): on a post's file
// (its right-click, the post's menus, ⇧F on the selected post), on the file's page (its menu, a button by its path,
// ⇧F there). Core has one watched folder, the machine's that sent its list last: another machine's root isn't
// found here, so nothing's offered.

/// Where board files are on this Mac, for Show in Finder.
@MainActor @Observable
final class LocalFiles {
    static let shared = LocalFiles()

    /// Finder, with the file selected; keys-smoke records here instead, so its checks never open Finder
    @ObservationIgnored var reveal: (URL) -> Void = { NSWorkspace.shared.activateFileViewerSelecting([$0]) }
    /// what ~ is in core's root (keys-smoke's checks use a folder of their own)
    @ObservationIgnored var home: URL = ThisMacNode.home

    /// each file found on this Mac, by its id, and where: the menus show Show in Finder for these
    private(set) var here: [Int: URL] = [:]

    /// core's watched folder, once per board (asked again a minute after it had none or failed)
    @ObservationIgnored private var root: (board: URL, root: String?, at: Date)?
    @ObservationIgnored private var asking: Task<String?, Never>?
    /// each file's path and its versions' sizes, from core, once per file (a post's file has neither: only its name)
    @ObservationIgnored private var files: [Int: Known] = [:]

    struct Known: Equatable {
        let path: String
        let sizes: Set<Int>
        /// when core said so
        var at = Date()
    }

    /// Whether file `id` is on this Mac, and where; remembered in `here`. `asset` is the whole file when the caller has
    /// it (its page), else core is asked for it once.
    @discardableResult func look(_ id: Int, api: API, asset: Asset? = nil) async -> URL? {
        guard let root = await watchedRoot(api) else { return found(id, nil) }
        if let asset, asset.versions != nil { files[id] = Self.known(asset) }
        if files[id] == nil {
            guard let a = try? await api.asset(id) else { return here[id] }     // core didn't answer: as it was
            files[id] = Self.known(a)
        }
        guard let f = files[id], let url = Self.place(of: f.path, under: root, home: home) else { return found(id, nil) }
        if Self.present(url, sizes: f.sizes) { return found(id, url) }
        // there with another size: a version shared since? core's asked again, at most once a minute
        guard Self.present(url, sizes: []), Date().timeIntervalSince(f.at) > 60, let a = try? await api.asset(id)
        else { return found(id, nil) }
        let fresh = Self.known(a)
        files[id] = fresh
        return found(id, Self.present(url, sizes: fresh.sizes) ? url : nil)
    }

    /// Shows file `id` in Finder when it's on this Mac (looked at again first: it may have gone); false when it isn't.
    @discardableResult func show(_ id: Int, api: API?) async -> Bool {
        guard let api, let url = await look(id, api: api) else { return false }
        reveal(url)
        return true
    }

    /// ⇧F on a selected post (post.show_in_finder): the first of its files that's on this Mac, or why there's none.
    func show(post m: Message, model: AppModel) async {
        for a in m.attachments {
            if await show(a.asset.id, api: model.api) { return }
        }
        model.notice = m.attachments.isEmpty ? "That post has no file" : "That post's file isn't on this Mac"
    }

    /// The first of a post's files that's on this Mac, as last looked at (its menus' Show in Finder).
    func first(of m: Message) -> Int? { m.attachments.first { here[$0.asset.id] != nil }?.asset.id }

    /// Starts over: core's watched folder and each file asked for again (keys-smoke's checks, each with its own core).
    func forget() {
        root = nil
        asking = nil
        files = [:]
        here = [:]
    }

    private func found(_ id: Int, _ url: URL?) -> URL? {
        if here[id] != url { here[id] = url }
        return url
    }

    private func watchedRoot(_ api: API) async -> String? {
        if let r = root, r.board == api.baseURL, r.root != nil || Date().timeIntervalSince(r.at) < 60 { return r.root }
        if let asking { return await asking.value }
        let ask = Task { try? await api.files(path: "").root }
        asking = ask
        let got = await ask.value
        root = (api.baseURL, got.flatMap { $0.isEmpty ? nil : $0 }, Date())
        asking = nil
        return root?.root
    }

    /// A file's path, and the sizes it had as shared: each version's, as its machine read it (`source.size`), or its own
    /// file's when it was shared as it is.
    nonisolated static func known(_ a: Asset) -> Known {
        let versions = (a.versions ?? []) + [a.latest].compactMap { $0 }
        return Known(path: a.path, sizes: Set(versions.compactMap { $0.source?["size"]?.int ?? $0.original?.size }))
    }

    /// root/path on this Mac: `root` as core has it (~ is your home), `path` a file's, under it. Nil for a path that
    /// would leave the folder (.., or a full path of its own) or a root that isn't a full path.
    nonisolated static func place(of path: String, under root: String, home: URL) -> URL? {
        let base = root == "~" ? home.path : root.hasPrefix("~/") ? home.path + String(root.dropFirst()) : root
        guard base.hasPrefix("/"), !path.isEmpty, !path.hasPrefix("/"), !path.hasPrefix("~"),
              !path.split(separator: "/").contains("..") else { return nil }
        let folder = URL(filePath: base, directoryHint: .isDirectory).standardizedFileURL
        let url = folder.appending(path: path, directoryHint: .notDirectory).standardizedFileURL
        let inside = folder.path.hasSuffix("/") ? folder.path : folder.path + "/"
        return url.path.hasPrefix(inside) ? url : nil
    }

    /// Whether `url` is a file here (not a folder or a link) of one of `sizes`; any size when none is known.
    nonisolated static func present(_ url: URL, sizes: Set<Int>) -> Bool {
        guard let at = try? FileManager.default.attributesOfItem(atPath: url.path),
              at[.type] as? FileAttributeType == .typeRegular else { return false }
        return sizes.isEmpty || (at[.size] as? NSNumber).map { sizes.contains($0.intValue) } == true
    }
}
