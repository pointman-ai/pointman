import AppKit
import QuickLook
import SwiftUI

/// One file: its viewer, versions, review notes (timed, or pinned on an image) and where it's
/// been discussed. The Mac's version of ios/MessageBoard/Views/AssetDetailView.swift.
struct AssetDetailView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openWindow) private var openWindow
    @Environment(\.inPanel) private var inPanel
    let assetId: Int
    var initialSeek: Double?
    var initialVersion: Int?
    /// what the thread already knows about it: shown at once while the full asset loads
    var preview: ThreadMedia?
    var threadId: Int?

    /// images are asked for at about the column's width on a Retina screen
    static let imagePixels: CGFloat = 1920

    init(assetId: Int, initialSeek: Double? = nil, initialVersion: Int? = nil, preview: ThreadMedia? = nil,
         threadId: Int? = nil) {
        self.assetId = assetId
        self.initialSeek = initialSeek
        self.initialVersion = initialVersion
        self.preview = preview
        self.threadId = threadId
        _asset = State(initialValue: preview?.asset)
        _versionId = State(initialValue: initialVersion ?? preview?.version?.id)
    }

    @State private var asset: Asset?
    @State private var versionId: Int?
    @State private var player = PlayerModel()
    @State private var error: String?

    @State private var noteText = ""
    @State private var picker = MentionPicker()
    @State private var stampTime = true
    @State private var pinMode = false
    @State private var pendingPin: CGPoint?
    @State private var sending = false

    @State private var quickLook: URL?
    @State private var comparing: CompareItem?
    @State private var confirmDelete = false
    @State private var toast: String?
    @State private var discussions: [Message] = []
    /// the pane's visible height: a file's preview takes it (MB-258; James, thread 649 [3729])
    @State private var paneHeight: CGFloat = 0
    /// the page has scrolled down from its top, the preview part-way out of sight: a scroll over it scrolls on
    @State private var pageScrolled = false

    private var versions: [Version] { asset?.versions ?? [] }
    private var version: Version? {
        versions.first { $0.id == versionId } ?? preview?.version.flatMap { $0.id == versionId ? $0 : nil } ?? asset?.latest
    }
    /// what it shows as: for a version shared as it is, what its file is (`Version.asIs`)
    private var kind: String { version?.asIs?.kind ?? asset?.kind ?? "" }
    private var isTimed: Bool { ["video", "audio", "timeline"].contains(kind) }
    private var notes: [Note] { asset?.notes ?? [] }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if let asset, let version {
                    viewer(asset, version)
                    header(asset, version)
                    if let caption = version.caption, !caption.isEmpty {
                        Text(TextMemo.attributed(caption)).textSelection(.enabled)     // what it names opens (MB-660)
                            .padding(12).frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.accentColor.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
                    }
                    notesSection(asset, version)
                    if !discussions.isEmpty { discussionsSection }
                    details(asset, version)
                } else if let error {
                    ContentUnavailableView("Couldn't load", systemImage: "exclamationmark.triangle", description: Text(error))
                } else {
                    MarkLoader().frame(maxWidth: .infinity, minHeight: 300)
                }
            }
            .padding(20)
            .frame(maxWidth: 1100)
            .frame(maxWidth: .infinity)
        }
        .onGeometryChange(for: CGFloat.self) { g in g.size.height - g.safeAreaInsets.top - g.safeAreaInsets.bottom } action: {
            paneHeight = $0
        }
        .onScrollGeometryChange(for: Bool.self) { g in g.contentOffset.y + g.contentInsets.top > 2 } action: { _, scrolled in
            pageScrolled = scrolled
        }
        .windowTitle(asset?.title ?? "")                 // in a panel, its strip has the title and the window keeps its own
        .toolbar { if !inPanel { ToolbarItem { menu } } }
        .task { await load(); await lookHere(); await loadDiscussions() }
        .task(id: version?.id) { loadMedia() }
        .onDisappear { player.player.pause() }
        .quickLookPreview($quickLook)
        .sheet(item: $comparing) { c in CompareView(item: c) }
        .confirmationDialog("Delete this from the board?", isPresented: $confirmDelete) {
            Button("Delete All Versions", role: .destructive) { Task { await deleteAsset() } }
        } message: {
            Text("The files on the Mac aren't touched. If the file changes again it will be published again.")
        }
        .overlay(alignment: .bottom) {
            if let toast {
                Text(toast).font(.callout.weight(.medium)).padding(.horizontal, 14).padding(.vertical, 8)
                    .background(.regularMaterial, in: Capsule()).padding(.bottom, 20)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
    }

    // MARK: viewer

    /// A preview fills the pane, its padding aside, and the rest is a scroll below it.
    private var viewerHeight: CGFloat { max(360, paneHeight - 40) }

    @ViewBuilder
    private func viewer(_ asset: Asset, _ v: Version) -> some View {
        switch kind {
        case "video", "timeline":
            VideoView(player: player.player, pageScrolled: pageScrolled)
                .id(v.id)                                    // each version opens fitted
                .aspectRatio(v.videoFile?.aspect ?? 16 / 9, contentMode: .fit)
                .frame(maxHeight: viewerHeight)
                .clipShape(RoundedRectangle(cornerRadius: 12))
            if let meta = v.timeline {
                TimelineStrip(meta: meta, notes: notes.filter { $0.versionId == v.id }, player: player)
            }
        case "audio":
            AudioScrubber(player: player, waveform: v.file("waveform"),
                          marks: notes.compactMap { $0.versionId == v.id ? $0.timecode : nil })
        case "image":
            PinnedImage(file: v.pictureFile, placeholder: v.thumb, notes: notes.filter { $0.versionId == v.id }, pinMode: pinMode,
                        pending: pendingPin, pageScrolled: pageScrolled, onTap: { pendingPin = $0 },
                        onOpen: { if let f = v.pictureFile { Task { await preview(f) } } })
                .id(v.id)                                    // each version opens fitted
                .frame(height: viewerHeight)
                .clipShape(RoundedRectangle(cornerRadius: 12))
        case "model":
            ModelViewer(usdz: v.file("usdz"), preview: v.file("preview"))
        case "page":
            if let page = v.pageUrl, let api = model.api {
                WebPage(url: api.url(page))
                    .frame(height: viewerHeight)
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).stroke(.quaternary))
                Button { NSWorkspace.shared.open(api.url(page)) } label: {
                    Label("Open in Browser", systemImage: "safari")
                }
            }
        case "document":
            if let doc = v.file("document") { DocumentViewer(file: doc) }
        default:
            let card = v.pdf == nil ? Attachment(asset: asset, version: v).fileCard : nil
            if let pdf = v.pdf {
                DocumentViewer(file: pdf)
            } else if let card {
                FileCard(file: card, name: asset.title).clipShape(RoundedRectangle(cornerRadius: 12))   // its Open is Quick Look
            } else {
                RemoteImage(file: v.thumb, contentMode: .fit).frame(maxHeight: 400)
            }
            if card == nil, let main = mainFile(v) ?? v.pdf {
                Button { Task { await preview(main) } } label: { Label("Quick Look", systemImage: "eye") }
            }
        }
    }

    private func loadMedia() {
        guard let v = version, let api = model.api else { return }
        guard let file = v.videoFile ?? v.audioFile else { return }
        let url = MediaCache.shared.isOffline(file) ? MediaCache.shared.offlineURL(for: file) : api.media(file)
        let seek = player.url == nil ? initialSeek : nil
        player.load(url, duration: file.duration ?? v.duration, seek: seek)
    }

    // MARK: header

    private func header(_ asset: Asset, _ v: Version) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(asset.title).font(.title2.bold()).textSelection(.enabled)
                    HStack(spacing: Space.s) {
                        Text(asset.path).font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                        if here {                                   // on this Mac too (LocalFiles): files.show_in_finder, ⇧F
                            Button { Task { await showInFinder() } } label: { Label("Show in Finder", systemImage: "folder") }
                                .buttonStyle(.borderless).controlSize(.small).clickable()
                                .help(Self.help("Show in Finder", "files.show_in_finder"))
                        }
                    }
                }
                Spacer()
                KindBadge(kind: kind)
            }
            if versions.count > 1 {
                HStack(spacing: 10) {
                    Picker("Version", selection: Binding(get: { v.id }, set: { versionId = $0 })) {
                        ForEach(versions) { ver in
                            Text("v\(ver.number) · \(Fmt.ago(ver.createdAt))").tag(ver.id)
                        }
                    }
                    .frame(maxWidth: 260)
                    if let other = compareTarget(v), let a = compareFile(v), let b = compareFile(other) {
                        Button {
                            comparing = CompareItem(before: b, after: a, beforeLabel: "v\(other.number)", afterLabel: "v\(v.number)")
                        } label: {
                            Label("Compare with v\(other.number)", systemImage: "square.split.2x1")
                        }
                    }
                }
            }
            HStack(spacing: 12) {
                Label(Fmt.ago(v.createdAt), systemImage: "clock")
                if let by = v.publishedBy {                 // who published it opens their profile (MB-660)
                    RefLink(Ref.member(by)) { Label(by, systemImage: "person") }.help("@\(by)'s profile")
                }
            }
            .font(.caption).foregroundStyle(.secondary)
        }
    }

    private func compareTarget(_ v: Version) -> Version? {
        guard ["image", "model", "video", "timeline"].contains(kind) else { return nil }
        return versions.first { $0.number < v.number } ?? versions.first { $0.number > v.number }
    }

    private func compareFile(_ v: Version) -> FileRef? {
        v.file("image") ?? v.file("preview") ?? v.file("poster")
    }

    // MARK: notes

    private func notesSection(_ asset: Asset, _ v: Version) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Notes").font(.headline)
                if asset.openNotes > 0 { Text("\(asset.openNotes) open").font(.caption).foregroundStyle(.secondary) }
                Spacer()
                if kind == "timeline" {
                    Text("Become markers in Resolve").font(.caption).foregroundStyle(.secondary)
                }
            }
            composer
            ForEach(notes) { note in
                NoteRow(note: note, otherVersion: note.versionId != v.id ? note.versionNumber : nil,
                        pinIndex: pinIndex(note, v),
                        onSeek: { t in player.seek(t, play: true) },
                        onCopyLink: { copyLink(version: note.versionId, time: note.timecode) },
                        onToggle: { Task { await toggle(note) } },
                        onDelete: { Task { await deleteNote(note) } })
            }
        }
    }

    private func pinIndex(_ note: Note, _ v: Version) -> Int? {
        guard note.x != nil, note.y != nil, note.versionId == v.id else { return nil }
        return notes.filter { $0.x != nil && $0.y != nil && $0.versionId == v.id }.firstIndex(of: note).map { $0 + 1 }
    }

    private var composer: some View {
        VStack(alignment: .leading, spacing: 8) {
            MentionSuggestions(picker: picker, text: $noteText, context: MentionContext(asset: assetId))
            TextField(isTimed ? "Note at \(Fmt.timecode(player.time))… (@ an agent to ask it)" : "Add a note… (@ an agent to ask it)",
                      text: $noteText, axis: .vertical)
                .textFieldStyle(.plain)
                .lineLimit(1...8)
                .onSubmit { if canSendNote { Task { await sendNote() } } }
                .mentionKeys(picker, text: $noteText) {
                    picker.suggestions(for: noteText, members: model.members, me: model.me?.id)
                }
                .padding(8)
                .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color.secondary.opacity(0.25)))
            HStack(spacing: 8) {
                if isTimed {
                    Toggle(isOn: $stampTime) {
                        Label(Fmt.timecode(player.time), systemImage: "clock").font(.caption.monospacedDigit())
                    }
                    .toggleStyle(.button).controlSize(.small)
                    .help("Stamp the note with the playhead's time")
                }
                if kind == "image" {
                    Toggle(isOn: $pinMode) {
                        Label(pendingPin == nil ? "Pin" : "Pinned", systemImage: pendingPin == nil ? "mappin" : "mappin.circle.fill")
                            .font(.caption)
                    }
                    .toggleStyle(.button).controlSize(.small)
                    .help("Pin the note to a spot on the image")
                    .onChange(of: pinMode) { _, on in if !on { pendingPin = nil } }
                }
                Spacer()
                Button {
                    Task { await sendNote() }
                } label: {
                    if sending { MarkLoader().controlSize(.small) } else { Text("Add Note") }
                }
                .inkButton().controlSize(.small)
                .disabled(!canSendNote)
            }
        }
    }

    private var canSendNote: Bool { !noteText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !sending }

    // MARK: discussions

    /// Posts on the board that attach this file (including notes that mentioned someone).
    private var discussionsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("On the board").font(.headline)
            ForEach(discussions) { m in
                NavigationLink(value: Route.thread(m.threadId ?? m.id, focus: m.id)) {      // at the post (MB-610)
                    HStack(alignment: .top, spacing: 10) {
                        Avatar(member: m.author, size: 26)
                        VStack(alignment: .leading, spacing: 3) {
                            HStack(spacing: 6) {
                                Text(m.author?.name ?? "Someone").fontWeight(.semibold)
                                Text(m.channelTitle ?? "").font(.caption).foregroundStyle(.secondary)
                                Spacer()
                                Text(Fmt.ago(m.createdAt)).font(.caption).foregroundStyle(.secondary)
                            }
                            Text(MessageText.attributed(m.body.components(separatedBy: "\n\n📝").first ?? m.body))
                                .lineLimit(3).multilineTextAlignment(.leading)
                        }
                        Image(systemName: "chevron.right").font(.caption).foregroundStyle(.tertiary)
                    }
                    .padding(10)
                    .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 8))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain).clickable()
            }
        }
    }

    // MARK: details

    private func details(_ asset: Asset, _ v: Version) -> some View {
        DisclosureGroup("Details") {
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 4) {
                row("Project", asset.project.name)
                row("Versions", "\(asset.versionCount)")
                row("Published", v.date.formatted(date: .abbreviated, time: .shortened))
                ForEach(v.meta.keys.sorted().filter { isScalar(v.meta[$0]) }, id: \.self) { key in
                    row(Fmt.label(forKey: key), format(key, v.meta[key]!))
                }
                ForEach(v.files) { f in
                    row("File: \(f.role)", "\(f.name) · \(Fmt.bytes(f.size))")
                }
            }
            .font(.callout)
            .padding(.top, 6)
        }
    }

    private func row(_ label: String, _ value: String) -> some View {
        GridRow {
            Text(label).foregroundStyle(.secondary)
            Text(value).textSelection(.enabled)
        }
    }

    private func isScalar(_ value: JSONValue?) -> Bool {
        switch value {
        case .string, .number, .bool: return true
        case .array(let items): return items.count <= 6 && !items.contains { if case .object = $0 { return true }; return false }
        default: return false
        }
    }

    private func format(_ key: String, _ value: JSONValue) -> String {
        switch key {
        case "bytes": return Fmt.bytes(value.int)
        case "duration": return Fmt.timecode(value.double)
        case "bitrate": return value.double.map { String(format: "%.1f Mbps", $0 / 1e6) } ?? value.display
        case "renderedAt", "lastScan": return value.double.map { Fmt.ago($0) } ?? value.display
        default: return value.display
        }
    }

    // MARK: menu

    private var menu: some View {
        Menu {
            if let link = version?.link {                 // a design: where it lives (Open in Claude)
                Link(link.label, destination: link.url)
                Divider()
            }
            if let v = version, let main = mainFile(v) {
                Button("Quick Look") { Task { await preview(main) } }
                Button("Save As…") { Task { await saveAs(main) } }
                if let api = model.api {
                    Button("Open in Browser") { NSWorkspace.shared.open(api.url(v.pageUrl ?? main.url)) }
                }
                Divider()
            }
            Button("Open in New Window") {
                openWindow(id: "file", value: FileWindow(asset: assetId, version: version?.id, thread: threadId,
                                                         seek: isTimed && player.time > 0.5 ? player.time : nil))
            }
            Button("Copy Link") { copyLink(version: version?.id, time: nil) }
            if isTimed, player.time > 0.5 {
                Button("Copy Link at \(Fmt.timecode(player.time))") { copyLink(version: version?.id, time: player.time) }
            }
            if let asset {
                Button("Copy Path") { Pasteboard.copy(asset.path); show("Path copied") }
                if here { Button("Show in Finder") { Task { await showInFinder() } } }
                Divider()
                if asset.kind == "timeline", let tl = version?.timeline {
                    Button("Render a Fresh Preview") {
                        Task { await request("resolve_render", ["timeline": .string(tl.name)], "Render queued on the Mac") }
                    }
                } else if !asset.path.hasPrefix("resolve/") && !asset.path.hasPrefix("board/") {
                    Button("Republish from the Mac") {
                        Task { await request("publish", ["path": .string(asset.path)], "Asked the Mac to republish") }
                    }
                }
                Button("Delete from Board…", role: .destructive) { confirmDelete = true }
            }
        } label: {
            Label("More", systemImage: "ellipsis.circle")
        }
    }

    /// It's on this Mac too, in the watched folder it was shared from (LocalFiles)
    private var here: Bool { LocalFiles.shared.here[assetId] != nil }

    /// "Show in Finder (⇧F)": with the action's keys in force, if it has any
    private static func help(_ what: String, _ id: String) -> String {
        let keys = Keys.shared.label(id)
        return keys.isEmpty ? what : "\(what) (\(keys))"
    }

    private func mainFile(_ v: Version) -> FileRef? {
        v.file("video") ?? v.file("audio") ?? v.file("usdz") ?? v.file("image") ?? v.file("document") ?? v.file("file")
    }

    // MARK: actions

    private func load() async {
        guard let api = model.api else { return }
        do {
            let a = try await api.asset(assetId)
            asset = a
            if versionId == nil { versionId = initialVersion }
            if versionId == nil || !(a.versions ?? []).contains(where: { $0.id == versionId }) {
                versionId = a.latest?.id
            }
            error = nil
        } catch { self.error = LoadFailure(error).message }
    }

    private func sendNote() async {
        guard let api = model.api, let v = version else { return }
        sending = true
        defer { sending = false }
        let body = NoteBody(body: noteText.trimmingCharacters(in: .whitespacesAndNewlines), versionId: v.id,
                            timecode: isTimed && stampTime ? player.time : nil,
                            x: pendingPin.map { Double($0.x) }, y: pendingPin.map { Double($0.y) })
        do {
            let note = try await api.addNote(asset: assetId, body)
            noteText = ""
            pendingPin = nil
            pinMode = false
            await load()
            await model.refreshStatus()
            if note.messageId != nil {
                show("Posted on the board too")
                await loadDiscussions()
            }
        } catch { show(LoadFailure(error).message) }
    }

    private func lookHere() async {
        guard let api = model.api else { return }
        await LocalFiles.shared.look(assetId, api: api, asset: asset)
    }

    private func showInFinder() async {
        if await !LocalFiles.shared.show(assetId, api: model.api) { show("It isn't on this Mac any more") }
    }

    private func loadDiscussions() async {
        guard let api = model.api else { return }
        if let found = try? await api.assetMessages(assetId) { discussions = found }
    }

    /// messageboard://asset/ID?v=…&t=…: paste it into any post and agents get the file (and moment) attached.
    private func copyLink(version: Int?, time: Double?) {
        Pasteboard.copy(AppModel.link(asset: assetId, version: version, time: time))
        show(time.map { "Link at \(Fmt.timecode($0)) copied" } ?? "Link copied: paste it in a post")
    }

    private func toggle(_ note: Note) async {
        guard let api = model.api else { return }
        _ = try? await api.patchNote(note.id, NotePatchBody(resolved: !note.resolved))
        await load()
        await model.refreshStatus()
    }

    private func deleteNote(_ note: Note) async {
        guard let api = model.api else { return }
        try? await api.deleteNote(note.id)
        await load()
    }

    private func deleteAsset() async {
        guard let api = model.api else { return }
        do {
            try await api.deleteAsset(assetId)
            dismiss()
        } catch { show(LoadFailure(error).message) }
    }

    /// The full-size file in Quick Look: zoom, full screen, 3D, pages of a PDF.
    private func preview(_ file: FileRef) async {
        guard let api = model.api else { return }
        do {
            quickLook = try await MediaCache.shared.download(file, from: api.media(file))
        } catch { show(LoadFailure(error).message) }
    }

    private func saveAs(_ file: FileRef) async {
        guard let api = model.api else { return }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = file.name
        panel.canCreateDirectories = true
        guard panel.runModal() == .OK, let dest = panel.url else { return }
        show("Downloading…")
        do {
            let local = try await MediaCache.shared.download(file, from: api.media(file))
            try? FileManager.default.removeItem(at: dest)
            try FileManager.default.copyItem(at: local, to: dest)
            show("Saved \(dest.lastPathComponent)")
        } catch { show(LoadFailure(error).message) }
    }

    private func request(_ kind: String, _ params: [String: JSONValue], _ message: String) async {
        guard let api = model.api else { return }
        do {
            _ = try await api.createRequest(kind, params: params)
            show(model.macOnline ? message : message + " (when it's back online)")
        } catch { show(LoadFailure(error).message) }
    }

    private func show(_ message: String) {
        withAnimation { toast = message }
        Task {
            try? await Task.sleep(for: .seconds(2.5))
            withAnimation { if toast == message { toast = nil } }
        }
    }
}

extension URL: @retroactive Identifiable {
    public var id: String { absoluteString }
}

struct NoteRow: View {
    let note: Note
    var otherVersion: Int?
    var pinIndex: Int?
    var onSeek: (Double) -> Void
    var onCopyLink: () -> Void = {}
    var onToggle: () -> Void
    var onDelete: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Button(action: onToggle) {
                Image(systemName: note.resolved ? "checkmark.circle.fill" : "circle")
                    .font(.title3).foregroundStyle(note.resolved ? Tone.done : Color.secondary)
            }
            .buttonStyle(.plain).clickable()
            .help(note.resolved ? "Reopen" : "Resolve")
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    if let t = note.timecode {
                        Button { onSeek(t) } label: {
                            Text(Fmt.timecode(t)).font(.caption.monospacedDigit().weight(.semibold))
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(Color.accentColor.opacity(0.15), in: Capsule())
                        }
                        .buttonStyle(.plain).clickable().foregroundStyle(.tint)
                        .help("Play from here")
                    }
                    if let pinIndex {
                        Text("\(pinIndex)").font(.caption2.bold()).foregroundStyle(Tone.ink)
                            .frame(width: 18, height: 18).background(Color.accentColor, in: Circle())
                    }
                    if let otherVersion { Text("v\(otherVersion)").font(.caption2).foregroundStyle(.secondary) }
                    Spacer()
                    SyncBadge(note: note)
                }
                Text(MessageText.attributed(note.body)).strikethrough(note.resolved, color: .secondary)
                    .foregroundStyle(note.resolved ? .secondary : .primary)
                    .textSelection(.enabled)
                HStack(spacing: 8) {
                    Group {                                     // its author opens their profile (MB-660)
                        if let author = note.author, !author.isEmpty {
                            RefLink(Ref.member(author)) { Text(author) }.help("@\(author)'s profile")
                        }
                        Text("· \(Fmt.ago(note.createdAt))")
                    }
                    .font(.caption).foregroundStyle(.secondary)
                    if let mid = note.messageId {
                        // the note's post, where it is: its id isn't its thread's (it opened another thread, or none;
                        // MB-610, as the iPhone's since iobugs, thread 7376)
                        RefLink(Ref.post(mid, thread: mid)) {
                            Label("Discussion", systemImage: "bubble.left.and.bubble.right").font(.caption.weight(.medium))
                        }
                        .foregroundStyle(.tint)
                    }
                }
            }
        }
        .padding(10)
        .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 8))
        .contextMenu {
            Button(note.resolved ? "Reopen" : "Resolve", action: onToggle)
            Button("Copy Text") { Pasteboard.copy(note.body) }
            Button("Copy Link to This Moment", action: onCopyLink)
            Divider()
            Button("Delete", role: .destructive, action: onDelete)
        }
    }
}

/// Whether the Mac has picked a note up (review-notes.md, or a marker in Resolve).
struct SyncBadge: View {
    let note: Note

    var body: some View {
        if note.syncedAt != nil {
            if note.markerFrame != nil {
                Label("Marker in Resolve", systemImage: "bookmark.fill").font(.caption).foregroundStyle(.purple)
            } else if note.syncInfo?["marker"]?.string == "failed" {
                Label("Marker failed", systemImage: "exclamationmark.triangle").font(.caption).foregroundStyle(Tone.warm)
            } else {
                Label("On the Mac", systemImage: "checkmark.circle").font(.caption).foregroundStyle(.secondary)
            }
        } else {
            Label("Not synced yet", systemImage: "clock").font(.caption).foregroundStyle(.tertiary)
        }
    }
}

// MARK: - a thread's files, one at a time

/// Opens on the file you clicked using what the thread already showed, then loads the thread's
/// full list. ← → (or the toolbar arrows) step through the thread's other files.
struct AssetPager: View {
    @Environment(AppModel.self) private var model
    let threadId: Int
    let assetId: Int
    var version: Int?
    var seek: Double?

    @State private var pages: [Page]
    @State private var selection: String
    @FocusState private var focused: Bool
    private let startKey: String

    struct Page: Identifiable, Hashable {
        let id: String
        let assetId: Int
        let version: Int?
        let media: ThreadMedia?
    }

    init(threadId: Int, assetId: Int, version: Int?, seek: Double?, known: [ThreadMedia]) {
        self.threadId = threadId
        self.assetId = assetId
        self.version = version
        self.seek = seek
        let key = ThreadMedia.key(assetId, version)
        startKey = key
        _selection = State(initialValue: key)
        _pages = State(initialValue: AssetPager.pages(from: known, start: key, assetId: assetId, version: version))
    }

    private static func pages(from media: [ThreadMedia], start: String, assetId: Int, version: Int?) -> [Page] {
        var pages = media.map { Page(id: $0.id, assetId: $0.asset.id, version: $0.version?.id, media: $0) }
        if let i = pages.firstIndex(where: { $0.id == start })
            ?? pages.firstIndex(where: { version == nil && $0.assetId == assetId }) {
            let p = pages[i]
            pages[i] = Page(id: start, assetId: p.assetId, version: p.version, media: p.media)
        } else {
            pages = [Page(id: start, assetId: assetId, version: version, media: nil)]
        }
        return pages
    }

    private var index: Int { pages.firstIndex { $0.id == selection } ?? 0 }

    var body: some View {
        let page = pages[index]
        AssetDetailView(assetId: page.assetId,
                        initialSeek: page.id == startKey ? seek : page.media?.timecode,
                        initialVersion: page.version, preview: page.media, threadId: threadId)
            .id(page.id)
            .focusable()
            .focusEffectDisabled()
            .focused($focused)
            .onKeyPress(phases: [.down, .repeat]) { _ in  // H/L, ← → (keys.toml's files.*, yours over them)
                switch Keys.shared.pressed(in: "files") {
                case .act("files.next"): step(1) ? .handled : .ignored
                case .act("files.previous"): step(-1) ? .handled : .ignored
                case .act("files.show_in_finder"): showInFinder()
                case let other: other.unacted
                }
            }
            // a three-column window doesn't show toolbar items or titles from views pushed in the
            // detail column, so the thread's position and arrows sit over the page itself
            .safeAreaInset(edge: .top, spacing: 0) {
                if pages.count > 1 {
                    HStack(spacing: 10) {
                        Button { _ = step(-1) } label: { Image(systemName: "chevron.left") }
                            .disabled(index == 0).help(Self.help("Previous file in the thread", "files.previous"))
                        Text("\(index + 1) of \(pages.count)").font(.callout.monospacedDigit().weight(.medium))
                        Button { _ = step(1) } label: { Image(systemName: "chevron.right") }
                            .disabled(index == pages.count - 1).help(Self.help("Next file in the thread", "files.next"))
                    }
                    .buttonStyle(.borderless).clickable()
                    .padding(.horizontal, 12).padding(.vertical, 5)
                    .background(.regularMaterial, in: Capsule())
                    .overlay(Capsule().stroke(.quaternary))
                    .padding(.top, 8)
                    .frame(maxWidth: .infinity)
                }
            }
            .task { focused = true; await load() }
            .task(id: selection) { prefetchNeighbours() }
    }

    /// "Next file in the thread (→)": with the action's keys in force, if it has any
    private static func help(_ what: String, _ id: String) -> String {
        let keys = Keys.shared.label(id)
        return keys.isEmpty ? what : "\(what) (\(keys))"
    }

    /// ⇧F (files.show_in_finder): the file in Finder, when it's on this Mac too (LocalFiles)
    private func showInFinder() -> KeyPress.Result {
        let id = pages[index].assetId
        Task { if await !LocalFiles.shared.show(id, api: model.api) { model.notice = "That file isn't on this Mac" } }
        return .handled
    }

    private func step(_ delta: Int) -> Bool {
        let i = index + delta
        guard pages.indices.contains(i) else { return false }
        selection = pages[i].id
        return true
    }

    private func load() async {
        guard let api = model.api, let media = try? await api.threadMedia(threadId) else { return }
        model.threadMedia[threadId] = media
        let fresh = AssetPager.pages(from: media, start: startKey, assetId: assetId, version: version)
        if fresh != pages { pages = fresh }
        prefetchNeighbours()
    }

    /// The files either side, at the size they'll be shown, so stepping lands on a finished page.
    private func prefetchNeighbours() {
        guard let api = model.api else { return }
        let near = [index + 1, index - 1, index + 2, index - 2].filter { pages.indices.contains($0) }
        api.prefetchImages(near.compactMap { pages[$0].media?.version }.map { v in
            v.file("image").map { ($0, AssetDetailView.imagePixels) } ?? (v.thumb, 900)
        })
    }
}

// MARK: - a file in its own window

struct FileWindowView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    let ref: FileWindow

    var body: some View {
        NavigationStack {
            Group {
                if let thread = ref.thread {
                    AssetPager(threadId: thread, assetId: ref.asset, version: ref.version, seek: ref.seek,
                               known: model.threadMedia[thread] ?? [])
                } else {
                    AssetDetailView(assetId: ref.asset, initialSeek: ref.seek, initialVersion: ref.version)
                }
            }
            // a thread link in a file's window opens the thread in the main window
            .navigationDestination(for: Route.self) { route in
                if case .thread(let id, let focus) = route {
                    ThreadView(threadId: id, focus: focus)
                } else {
                    RouteView(route: route)
                }
            }
        }
        .frame(minWidth: 640, minHeight: 480)
        .environment(\.openURL, OpenURLAction { url in
            nav.handle(url, links: (model.config ?? AppConfig()).linksOpen) ? .handled : .systemAction
        })
    }
}
