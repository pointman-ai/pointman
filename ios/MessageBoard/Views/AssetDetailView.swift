import SwiftUI

struct AssetDetailView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let assetId: Int
    var initialSeek: Double?
    var initialVersion: Int?
    /// what the channel already knows about it: shown at once while the full asset loads
    var preview: ChannelMedia?
    /// the page on screen (in a pager, neighbours are built ahead but mustn't play)
    var isCurrent = true
    /// the channel's files, for swiping in the full-screen view, and how to follow there
    var gallery: [ChannelMedia] = []
    var onShow: (String) -> Void = { _ in }

    /// images are asked for at about the screen's width; the full-screen view gets sharper ones
    static let imagePixels: CGFloat = 1280

    init(assetId: Int, initialSeek: Double? = nil, initialVersion: Int? = nil, preview: ChannelMedia? = nil,
         isCurrent: Bool = true, gallery: [ChannelMedia] = [], onShow: @escaping (String) -> Void = { _ in }) {
        self.assetId = assetId
        self.initialSeek = initialSeek
        self.initialVersion = initialVersion
        self.preview = preview
        self.isCurrent = isCurrent
        self.gallery = gallery
        self.onShow = onShow
        _asset = State(initialValue: preview?.asset)
        _versionId = State(initialValue: initialVersion ?? preview?.version?.id)
    }

    @State private var asset: Asset?
    @State private var versionId: Int?
    @State private var player = PlayerModel()
    @State private var error: String?

    @State private var noteText = ""
    @State private var stampTime = true
    @State private var pinMode = false
    @State private var pendingPin: CGPoint?
    @State private var sending = false
    @FocusState private var composing: Bool

    @State private var zoom: FileRef?
    @State private var fullPage: URL?
    @State private var comparing: CompareItem?
    @State private var confirmDelete = false
    @State private var toast: String?
    @State private var offline = false
    @State private var oldPostingToChannel = false
    @State private var discussions: [Message] = []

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
                        Text(TextMemo.attributed(caption)).font(.callout)          // its refs and links open (MB-660)
                            .padding(12).frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.accentColor.opacity(0.08), in: RoundedRectangle(cornerRadius: 10))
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
            .padding()
        }
        .scrollDismissesKeyboard(.interactively)
        .navigationTitle(asset?.title ?? "")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if isCurrent {
                if let save = Saveable.of(version, api: model.api) {           // the file itself onto the phone (MB-915)
                    ToolbarItem(placement: .topBarTrailing) { SaveMenu(item: save) }
                }
                ToolbarItem(placement: .topBarTrailing) { menu }
            }
        }
        .task { await load(); await loadDiscussions() }
        .refreshable { await load(); await loadDiscussions() }
        .task(id: isCurrent ? version?.id : nil) { if isCurrent { loadMedia() } }
        .onChange(of: isCurrent) { _, now in if !now { player.player.pause() } }
        .onDisappear { player.player.pause() }
        .sheet(item: $zoom) { file in
            let images = gallery.compactMap { m in
                m.version?.pictureFile.map { GalleryImage(id: m.id, file: $0, save: Saveable.of(m.version, api: model.api)) }
            }
            let here = images.first { $0.file.sha256 == file.sha256 }
            ZoomGallery(images: here == nil ? [GalleryImage(id: "only", file: file, save: Saveable.of(version, api: model.api))] : images,
                        start: here?.id ?? "only") { id in if id != here?.id && id != "only" { onShow(id) } }
        }
        .fullScreenCover(item: $fullPage) { url in FullScreenPage(url: url, title: asset?.title ?? "") }
        .fullScreenCover(item: $comparing) { c in
            CompareView(before: c.before, after: c.after, beforeLabel: c.beforeLabel, afterLabel: c.afterLabel)
        }
        .sheet(isPresented: $oldPostingToChannel) {
            if let asset { ShareToChannelSheet(item: .asset(asset, versionId: version?.id)) }
        }
        .confirmationDialog("Delete this from the review server?", isPresented: $confirmDelete, titleVisibility: .visible) {
            Button("Delete all versions", role: .destructive) { Task { await deleteAsset() } }
        } message: {
            Text("The files on the Mac aren't touched. If the file changes again it will be published again.")
        }
        .overlay(alignment: .bottom) {
            if let toast {
                Text(toast).font(.footnote.weight(.medium)).padding(.horizontal, 14).padding(.vertical, 10)
                    .background(.regularMaterial, in: Capsule()).padding(.bottom, 20)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
    }

    // MARK: viewer

    @ViewBuilder
    private func viewer(_ asset: Asset, _ v: Version) -> some View {
        switch kind {
        case "video", "timeline":
            VideoView(player: player.player)
                .aspectRatio(v.videoFile?.aspect ?? 16 / 9, contentMode: .fit)
                .clipShape(RoundedRectangle(cornerRadius: 14))
            if let meta = v.timeline {
                TimelineStrip(meta: meta, notes: notes.filter { $0.versionId == v.id }, player: player)
            }
        case "audio":
            AudioScrubber(player: player, waveform: v.file("waveform"),
                          marks: notes.compactMap { $0.versionId == v.id ? $0.timecode : nil })
        case "image":
            PinnedImage(file: v.pictureFile, placeholder: v.thumb, notes: notes.filter { $0.versionId == v.id }, pinMode: pinMode,
                        pending: pendingPin, onTap: { pendingPin = $0; composing = true },
                        onOpen: { zoom = v.pictureFile })
                .clipShape(RoundedRectangle(cornerRadius: 14))
        case "model":
            ModelViewer(usdz: v.file("usdz"), preview: v.file("preview"))
        case "page":
            if let page = v.pageUrl, let api = model.api {
                WebPage(url: api.url(page))
                    .frame(height: 540)
                    .clipShape(RoundedRectangle(cornerRadius: 14))
                    .overlay(RoundedRectangle(cornerRadius: 14).stroke(.quaternary))
                Button { fullPage = api.url(page) } label: {
                    Label("Open full screen", systemImage: "arrow.up.left.and.arrow.down.right")
                }
                .buttonStyle(.bordered)
            }
        case "document":
            if let doc = v.file("document") { DocumentViewer(file: doc) }
        default:
            if let pdf = v.pdf {
                DocumentViewer(file: pdf)
            } else if let file = Attachment(asset: asset, version: v).fileCard {
                FileCard(file: file, name: asset.title).clipShape(RoundedRectangle(cornerRadius: 14))
            } else {
                RemoteImage(file: v.thumb, contentMode: .fit)
            }
        }
    }

    private func loadMedia() {
        guard let v = version, let api = model.api else { return }
        guard let file = v.videoFile ?? v.audioFile else { return }
        let url = MediaCache.shared.isOffline(file) ? MediaCache.shared.offlineURL(for: file) : api.media(file)
        let seek = player.url == nil ? initialSeek : nil
        player.load(url, duration: file.duration ?? v.duration, seek: seek)
        offline = MediaCache.shared.isOffline(file)
    }

    // MARK: header

    private func header(_ asset: Asset, _ v: Version) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(asset.title).font(.title3.bold()).textSelection(.enabled)
                    Text(asset.path).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
                }
                Spacer()
                KindBadge(kind: kind)
            }
            if versions.count > 1 {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(versions) { ver in
                            let on = ver.id == v.id
                            Button { versionId = ver.id } label: {
                                VStack(spacing: 1) {
                                    Text("v\(ver.number)").font(.caption.weight(.bold))
                                    Text(Fmt.ago(ver.createdAt)).font(.mono(.caption2))
                                }
                                .padding(.horizontal, 10).padding(.vertical, 5)
                                .background(on ? Tone.new : Color.secondary.opacity(0.15), in: Capsule())   // ink's own fill (MB-868)
                                .foregroundStyle(on ? Tone.ink : Color.primary)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                if let other = compareTarget(v), let a = compareFile(v), let b = compareFile(other) {
                    Button {
                        comparing = CompareItem(before: b, after: a, beforeLabel: "v\(other.number)", afterLabel: "v\(v.number)")
                    } label: {
                        Label("Compare with v\(other.number)", systemImage: "square.split.2x1")
                    }
                    .buttonStyle(.bordered).controlSize(.small).font(.smallControl)
                }
            }
            HStack(spacing: 12) {
                Label(Fmt.ago(v.createdAt), systemImage: "clock")
                if let by = v.publishedBy {
                    if let who = model.members.first(where: { $0.handle == by }) {     // who published it (MB-660)
                        RefLink(Ref.member(who.handle)) { Label(who.name, systemImage: "person").foregroundStyle(Tone.new) }
                    } else {
                        Label(by, systemImage: "person")
                    }
                }
                if offline { Label("Offline", systemImage: "arrow.down.circle.fill") }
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
                    Text("Become markers in Resolve").font(.caption2).foregroundStyle(.secondary)
                }
            }
            composer
            ForEach(notes) { note in
                NoteRow(note: note, otherVersion: note.versionId != v.id ? note.versionNumber : nil,
                        pinIndex: pinIndex(note, v),
                        onSeek: { t in player.seek(t, play: true) },
                        onVersion: { if let id = note.versionId { versionId = id } },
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
            MentionSuggestions(text: $noteText, context: MentionContext(asset: assetId))
            TextField(isTimed ? "Note at \(Fmt.timecode(player.time))… (@ an agent to ask it)" : "Add a note… (@ an agent to ask it)",
                      text: $noteText, axis: .vertical)
                .lineLimit(1...6)
                .focused($composing)
                .accessibilityIdentifier("note-field")
                .padding(10)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
            HStack(spacing: 8) {
                if isTimed {
                    Toggle(isOn: $stampTime) {
                        Label(Fmt.timecode(player.time), systemImage: "clock").font(.mono(.caption))
                    }
                    .toggleStyle(.button).controlSize(.small)
                }
                if kind == "image" {
                    Toggle(isOn: $pinMode) {
                        Label(pendingPin == nil ? "Pin" : "Pinned", systemImage: pendingPin == nil ? "mappin" : "mappin.circle.fill")
                            .font(.caption)
                    }
                    .toggleStyle(.button).controlSize(.small)
                    .accessibilityIdentifier("pin-toggle")
                    .onChange(of: pinMode) { _, on in if !on { pendingPin = nil } }
                }
                Spacer()
                Button {
                    Task { await sendNote() }
                } label: {
                    if sending { MarkLoader() } else { Label("Add", systemImage: "arrow.up.circle.fill") }
                }
                .inkButton().controlSize(.small).font(.smallControl)
                .accessibilityIdentifier("note-add")
                .disabled(noteText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || sending)
            }
        }
    }

    // MARK: discussions

    /// Messages on the board that attach this file (including notes that mentioned someone).
    private var discussionsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("On the board").font(.headline)
            ForEach(discussions) { m in
                NavigationLink(value: Route.channel(m.channelId ?? m.id, focus: m.id)) {      // at the post (MB-610)
                    HStack(alignment: .top, spacing: 10) {
                        authorLink(m) { Avatar(member: m.author, size: 28) }     // who wrote it, its channel (MB-660)
                        VStack(alignment: .leading, spacing: 3) {
                            HStack(spacing: 6) {
                                authorLink(m) { Text(m.author?.name ?? "Someone").font(.subheadline.weight(.semibold)) }
                                RefLink(Ref.oldChannel(m.oldChannelId)) {
                                    Text(m.oldChannelTitle ?? "").font(.caption).foregroundStyle(.secondary)
                                }
                                Spacer()
                                Text(Fmt.ago(m.createdAt)).font(.mono(.caption2)).foregroundStyle(.secondary)
                            }
                            Text(MessageText.attributed(m.body.components(separatedBy: "\n\n📝").first ?? m.body))
                                .font(.callout).lineLimit(3).multilineTextAlignment(.leading)
                            if m.replyCount > 0 {
                                Text("\(m.replyCount) \(m.replyCount == 1 ? "reply" : "replies")")
                                    .font(.caption.weight(.medium)).foregroundStyle(Tone.new)
                            }
                        }
                        Image(systemName: "chevron.right").font(.caption).foregroundStyle(.tertiary)
                    }
                    .padding(10)
                    .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 10))
                }
                .buttonStyle(.plain)
                .contextMenu { RefMenuItems(model.withStates(Self.refs(m))) }
            }
        }
    }

    /// A post's author: their profile (MB-660), where it has one.
    @ViewBuilder private func authorLink<L: View>(_ m: Message, @ViewBuilder _ label: () -> L) -> some View {
        if let handle = m.author?.handle { RefLink(Ref.member(handle), label: label) } else { label() }
    }

    /// What a post the file is on names, for its menu (MB-660): its author, channel, and the links in its text.
    static func refs(_ m: Message) -> [RefTarget] {
        var out: [RefTarget] = []
        if let a = m.author { out.append(.member(a.handle, name: a.name)) }
        if let title = m.oldChannelTitle { out.append(.oldChannel(m.oldChannelId, name: title)) }
        return out + RefTargets.links(inPost: m.body)
    }

    // MARK: details

    private func details(_ asset: Asset, _ v: Version) -> some View {
        DisclosureGroup("Details") {
            VStack(alignment: .leading, spacing: 6) {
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
            .padding(.top, 6)
        }
        .font(.subheadline)
    }

    private func row(_ label: String, _ value: String) -> some View {
        HStack(alignment: .top) {
            Text(label).foregroundStyle(.secondary)
            Spacer()
            Text(value).multilineTextAlignment(.trailing).textSelection(.enabled)
        }
        .font(.caption)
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
            ShowInCallItem { CallShow.file(assetId) }       // first while you're in a call (VOICE-16)
            if let link = version?.link {                 // a design: where it lives (Open in Claude)
                Link(destination: link.url) { Label(link.label, systemImage: "arrow.up.right.square") }.tint(Tone.new)
            }
            if let v = version, let main = mainFile(v) {
                if offline {
                    Button { Task { await MediaCache.shared.removeOffline(main); offline = false; show("Removed offline copy") } } label: {
                        Label("Remove offline copy", systemImage: "arrow.down.circle.dotted")
                    }
                } else {
                    Button { Task { await saveOffline(main) } } label: { Label("Save offline", systemImage: "arrow.down.circle") }
                }
                if let api = model.api {
                    ShareLink(item: api.url(v.pageUrl ?? main.url)) { Label("Share link (24 h)", systemImage: "square.and.arrow.up") }
                }
            }
            if asset != nil {
                Button { copyLink(version: version?.id, time: nil) } label: {
                    Label("Copy link", systemImage: "link")
                }
                .accessibilityIdentifier("copy-link")
                if isTimed, player.time > 0.5 {
                    Button { copyLink(version: version?.id, time: player.time) } label: {
                        Label("Copy link at \(Fmt.timecode(player.time))", systemImage: "link.badge.plus")
                    }
                }
            }
            if let asset {
                Button { oldPostingToChannel = true } label: { Label("Share to a thread…", systemImage: "bubble.left.and.bubble.right") }
                if asset.kind == "timeline", let tl = version?.timeline {
                    Button { Task { await request("resolve_render", ["timeline": .string(tl.name)], "Render queued on the Mac") } } label: {
                        Label("Render a fresh preview", systemImage: "arrow.clockwise")
                    }
                } else if !asset.path.hasPrefix("resolve/") {
                    Button { Task { await request("publish", ["path": .string(asset.path)], "Asked the Mac to republish") } } label: {
                        Label("Republish from the Mac", systemImage: "arrow.clockwise")
                    }
                }
                Button { UIPasteboard.general.string = asset.path; show("Path copied") } label: {
                    Label("Copy path", systemImage: "doc.on.doc")
                }
                Button(role: .destructive) { confirmDelete = true } label: { Label("Delete from server", systemImage: "trash") }
            }
        } label: {
            Image(systemName: "ellipsis.circle")
        }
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
            composing = false
            await load()
            await model.refreshStatus()
            if note.messageId != nil {
                show("Posted on the board too")
                await loadDiscussions()
            }
        } catch { show(LoadFailure(error).message) }
    }

    private func loadDiscussions() async {
        guard let api = model.api else { return }
        if let found = try? await api.assetMessages(assetId) { discussions = found }
    }

    /// messageboard://asset/ID?v=…&t=…: paste it into any message and agents get the file (and moment) attached.
    private func copyLink(version: Int?, time: Double?) {
        UIPasteboard.general.string = AppModel.link(asset: assetId, version: version, time: time)
        show(time.map { "Link at \(Fmt.timecode($0)) copied" } ?? "Link copied: paste it in a message")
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

    private func saveOffline(_ file: FileRef) async {
        guard let api = model.api else { return }
        show("Downloading…")
        do {
            _ = try await MediaCache.shared.download(file, from: api.media(file))
            offline = true
            show("Saved for offline viewing")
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

struct CompareItem: Identifiable {
    let before: FileRef
    let after: FileRef
    let beforeLabel: String
    let afterLabel: String
    var id: String { before.sha256 + after.sha256 }
}

extension URL: @retroactive Identifiable {
    public var id: String { absoluteString }
}

struct NoteRow: View {
    @Environment(AppModel.self) private var model
    let note: Note
    var otherVersion: Int?
    var pinIndex: Int?
    var onSeek: (Double) -> Void
    /// its other version, shown in its place
    var onVersion: () -> Void = {}
    var onCopyLink: () -> Void = {}
    var onToggle: () -> Void
    var onDelete: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Button(action: onToggle) {
                Image(systemName: note.resolved ? "checkmark.circle.fill" : "circle")
                    .font(.title3).foregroundStyle(note.resolved ? Tone.done : Color.secondary)
            }
            .buttonStyle(.plain)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    if let t = note.timecode {
                        Button { onSeek(t) } label: {
                            Text(Fmt.timecode(t)).font(.mono(.caption).weight(.semibold))
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(Color.accentColor.opacity(0.15), in: Capsule())
                        }
                        .buttonStyle(.plain).foregroundStyle(Tone.new)
                    }
                    if let pinIndex {
                        Text("\(pinIndex)").font(.caption2.bold()).foregroundStyle(Tone.ink)
                            .frame(width: 18, height: 18).background(Tone.new, in: Circle())   // ink's own fill (MB-868)
                    }
                    if let otherVersion {                       // shows the file at that version (MB-660)
                        Button { onVersion() } label: { Text("v\(otherVersion)").font(.caption2).foregroundStyle(Tone.new) }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Show version \(otherVersion)")
                    }
                    Spacer()
                    SyncBadge(note: note)
                }
                Text(MessageText.attributed(note.body)).strikethrough(note.resolved, color: .secondary)
                    .foregroundStyle(note.resolved ? .secondary : .primary)
                HStack(spacing: 8) {
                    if let author = note.author, let who = model.members.first(where: { $0.handle == author }) {
                        HStack(spacing: 0) {                    // who wrote it: their profile (MB-660)
                            RefLink(Ref.member(who.handle)) { Text(who.name).foregroundStyle(Tone.new) }
                            Text(" · \(Fmt.ago(note.createdAt))")
                        }
                        .font(.caption2).foregroundStyle(.secondary)
                    } else {
                        Text("\(note.author ?? "") · \(Fmt.ago(note.createdAt))").font(.caption2).foregroundStyle(.secondary)
                    }
                    if let mid = note.messageId {
                        // the note's post, in its channel: the post's id isn't its channel's (it opened "no such
                        // channel", or another channel with that number; iobugs, channel 7376)
                        Button { model.openLink(.channel(mid, focus: mid)) } label: {
                            Label("Discussion", systemImage: "bubble.left.and.bubble.right").font(.caption2.weight(.medium))
                        }
                        .buttonStyle(.plain).foregroundStyle(Tone.new)
                    }
                }
            }
        }
        .padding(10)
        .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 10))
        .contextMenu {
            Button(note.resolved ? "Reopen" : "Resolve", action: onToggle)
            Button("Copy text") { UIPasteboard.general.string = note.body }
            Button("Copy link to this moment", action: onCopyLink)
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
                Label("Marker in Resolve", systemImage: "bookmark.fill").font(.caption2).foregroundStyle(.purple)
            } else if note.syncInfo?["marker"]?.string == "failed" {
                Label("Marker failed", systemImage: "exclamationmark.triangle").font(.caption2).foregroundStyle(Tone.warm)
            } else {
                Label("On the Mac", systemImage: "checkmark.circle").font(.caption2).foregroundStyle(.secondary)
            }
        } else {
            Label("Not synced yet", systemImage: "clock").font(.caption2).foregroundStyle(.tertiary)
        }
    }
}
