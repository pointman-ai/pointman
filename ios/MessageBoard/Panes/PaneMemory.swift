import Foundation

// What each pane view last showed on this device (blocks and boards, as core keeps them), so a pane
// draws at once while core answers its open: at launch the rota pane showed a spinner for ~2 s, and
// any panel opened again for the open's round trip (0.3–0.6 s; optimisation sprint, channel 6216).
// It shows with its inputs off until the node's pane takes its place. Pages aren't kept (their files
// are the node's alone), nor terminals. Shared with the Mac.

@MainActor
final class PaneMemory {
    struct Kept: Codable {
        var snapshot: PaneOpened.Snapshot
        var at: Date
    }

    /// views kept, the most recently seen first to stay
    static let most = 40
    /// how long after a change it's written (tests: at once)
    static var saveAfter: Duration = .seconds(3)

    private var kept: [String: Kept] = [:]
    /// a quick preview session per view, so a view's body doesn't make a new one each time
    private var previews: [String: (at: Date, pane: PaneSession)] = [:]
    private let file: URL?
    private var saving: Task<Void, Never>?

    /// `file`: where it's kept between launches (nil: this launch only, as in tests)
    init(file: URL?) {
        self.file = file
        if let file, let data = try? Data(contentsOf: file),
           let read = try? JSONDecoder().decode([String: Kept].self, from: data) { kept = read }
    }

    /// A view as one key: its extension, pane, target and machine (not what the person looks at).
    nonisolated static func key(_ r: PaneRequest) -> String {
        let target = PaneJSON.any(r.target).flatMap { try? JSONSerialization.data(withJSONObject: $0, options: [.sortedKeys, .fragmentsAllowed]) }
            .flatMap { String(data: $0, encoding: .utf8) } ?? ""
        return [r.ext, r.open, r.machine ?? "", target].joined(separator: "\n")
    }

    /// What the view showed last, as a pane that can't take input: for its slot while its open is out.
    func preview(_ r: PaneRequest) -> PaneSession? {
        let key = Self.key(r)
        guard let k = kept[key] else { return nil }
        if let p = previews[key], p.at == k.at { return p.pane }
        let opened = PaneOpened(id: "seen", extension: r.ext, open: r.open, machine: r.machine, state: "opening",
                                format: k.snapshot.format, title: k.snapshot.title, snapshot: k.snapshot)
        let pane = PaneSession(opened, request: r, link: nil)
        previews[key] = (k.at, pane)
        return pane
    }

    /// The pane's content now, for the next time its view opens.
    func keep(_ pane: PaneSession) {
        guard let r = pane.request, let content = pane.content, let format = pane.format,
              format == .blocks || format == .board else { return }
        let asOf = pane.asOf.map { ISO8601DateFormatter().string(from: $0) }
        let snap = PaneOpened.Snapshot(format: format, title: pane.title, asOf: asOf,
                                       blocks: format == .blocks ? content : nil, board: format == .board ? content : nil)
        let key = Self.key(r)
        if kept[key]?.snapshot == snap { return }
        kept[key] = Kept(snapshot: snap, at: Date())
        if kept.count > Self.most {
            for (old, _) in kept.sorted(by: { $0.value.at > $1.value.at }).dropFirst(Self.most) { kept[old] = nil; previews[old] = nil }
        }
        saveSoon()
    }

    /// Written a moment after the last change (a pane can change every second), encoded and written off
    /// the main thread (a copy of what's kept: the rota pane changes about every second).
    private func saveSoon() {
        guard let file, saving == nil else { return }
        saving = Task { [weak self] in
            try? await Task.sleep(for: Self.saveAfter)
            guard let self else { return }
            self.saving = nil
            let kept = self.kept
            await Task.detached(priority: .utility) {
                guard let data = try? JSONEncoder().encode(kept) else { return }
                try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
                try? data.write(to: file, options: [.atomic])
            }.value
        }
    }
}
