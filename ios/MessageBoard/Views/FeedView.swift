import SwiftUI

struct FeedView: View {
    @Environment(AppModel.self) private var model
    @State private var items: [FeedItem] = []
    @State private var next: String?
    @State private var kind: String?
    @State private var loading = false
    @State private var error: String?
    /// items newer than this get a "new" dot; captured when the feed opens
    @State private var highlightAfter: Double = .infinity

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 18, pinnedViews: [.sectionHeaders]) {
                MacBanner()
                KindFilter(selection: $kind)
                if let error, items.isEmpty {
                    ContentUnavailableView("Can't reach the server", systemImage: "wifi.exclamationmark",
                                           description: Text(error))
                } else if items.isEmpty && !loading {
                    ContentUnavailableView("Nothing published yet", systemImage: "film.stack",
                                           description: Text("New videos, images, 3D files and review pages from the Mac show up here."))
                }
                ForEach(days, id: \.0) { day, dayItems in
                    Section {
                        ForEach(FeedEntry.group(dayItems)) { entry in
                            switch entry {
                            case .single(let item):
                                NavigationLink(value: Route.asset(item.asset.id)) {
                                    FeedCard(item: item, isNew: item.version.createdAt > highlightAfter)
                                }
                                .buttonStyle(.plain)
                            case .burst(let items):
                                let first = items[0].asset
                                NavigationLink(value: Route.assetFolder(first.project, first.parentPath)) {
                                    FeedBurstCard(items: items, isNew: items[0].version.createdAt > highlightAfter)
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    } header: {
                        Text(day)
                            .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.vertical, 6)
                            .background(.bar)
                    }
                }
                if next != nil {
                    ProgressView().frame(maxWidth: .infinity).task { await loadMore() }
                }
            }
            .padding(.horizontal)
            .padding(.bottom, 24)
        }
        .overlay { if loading && items.isEmpty { ProgressView() } }
        .refreshable { await load() }
        .task(id: kind) { await load() }
        .navigationTitle("Dailies")
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                NavigationLink(value: Route.projects) { Image(systemName: "folder") }
                    .accessibilityLabel("Projects")
                NavigationLink(value: Route.notes) { Image(systemName: "text.bubble") }
                    .accessibilityLabel("Review notes")
                SettingsButton()
            }
        }
    }

    private var days: [(String, [FeedItem])] {
        var out: [(String, [FeedItem])] = []
        for item in items {
            let day = Fmt.day(item.version.date)
            if out.last?.0 == day { out[out.count - 1].1.append(item) } else { out.append((day, [item])) }
        }
        return out
    }

    private func load() async {
        guard let api = model.api else { return }
        if highlightAfter == .infinity { highlightAfter = model.lastSeenFeedAt }
        loading = true
        defer { loading = false }
        do {
            let page = try await api.feed(kind: kind)
            items = page.items
            next = page.next
            error = nil
            if kind == nil, let newest = page.items.first?.version.createdAt, newest > model.lastSeenFeedAt {
                model.lastSeenFeedAt = newest
            }
            model.newCount = 0
        } catch {
            self.error = error.localizedDescription
        }
    }

    private func loadMore() async {
        guard let api = model.api, let cursor = next else { return }
        if let page = try? await api.feed(before: cursor, kind: kind) {
            items += page.items
            next = page.next
        } else {
            next = nil
        }
    }
}

struct FeedCard: View {
    let item: FeedItem
    var isNew = false

    var body: some View {
        let v = item.version, a = item.asset
        VStack(alignment: .leading, spacing: 8) {
            ZStack {
                if a.kind == "audio" {
                    RemoteImage(file: v.file("waveform"), maxPixel: 1200, contentMode: .fit)
                        .padding(.horizontal, 12)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(Color(white: 0.1))
                } else {
                    RemoteImage(file: v.thumb, maxPixel: 900)
                }
            }
            .fillBox(16 / 9)
            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(alignment: .topLeading) {
                HStack {
                    KindBadge(kind: a.kind)
                    Spacer()
                    if isNew {
                        Text("NEW").font(.caption2.weight(.heavy))
                            .padding(.horizontal, 7).padding(.vertical, 3)
                            .background(Color.accentColor, in: Capsule()).foregroundStyle(.white)
                    }
                }
                .padding(8)
            }
            .overlay(alignment: .bottomTrailing) {
                HStack(spacing: 6) {
                    if v.number > 1 { pill("v\(v.number)") }
                    if let d = v.duration, a.kind != "image" { pill(Fmt.timecode(d)) }
                }
                .padding(8)
            }
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(a.title).font(.headline).lineLimit(1)
                    Text([a.project.name, a.folder].filter { !$0.isEmpty }.joined(separator: " · "))
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer()
                VStack(alignment: .trailing, spacing: 2) {
                    Text(Fmt.time(v.date)).font(.caption).foregroundStyle(.secondary)
                    if a.openNotes > 0 {
                        Label("\(a.openNotes)", systemImage: "text.bubble").font(.caption).foregroundStyle(.tint)
                    }
                }
            }
            if let caption = v.caption, !caption.isEmpty {
                Text(caption).font(.subheadline).foregroundStyle(.secondary).lineLimit(3)
            }
        }
        .contentShape(Rectangle())
    }

    private func pill(_ text: String) -> some View {
        Text(text).font(.caption2.monospacedDigit().weight(.semibold))
            .padding(.horizontal, 6).padding(.vertical, 3)
            .background(.black.opacity(0.6), in: Capsule()).foregroundStyle(.white)
    }
}

struct KindFilter: View {
    @Binding var selection: String?

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                chip(nil, "All", "square.grid.2x2")
                ForEach(Kind.filters, id: \.self) { k in chip(k, Kind.label(k), Kind.icon(k)) }
            }
        }
    }

    private func chip(_ kind: String?, _ label: String, _ icon: String) -> some View {
        let on = selection == kind
        return Button {
            selection = kind
        } label: {
            Label(label, systemImage: icon).font(.footnote.weight(.medium))
                .padding(.horizontal, 12).padding(.vertical, 7)
                .background(on ? Color.accentColor : Color.secondary.opacity(0.15), in: Capsule())
                .foregroundStyle(on ? Color.white : Color.primary)
        }
        .buttonStyle(.plain)
    }
}

/// Shown when the Mac hasn't checked in: everything published is still here.
struct MacBanner: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if let agent = model.agent, !agent.online {
            HStack(spacing: 10) {
                Image(systemName: "moon.zzz.fill").foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Mac offline").font(.subheadline.weight(.semibold))
                    Text("Last seen \(Fmt.ago(agent.lastSeen)). Requests wait until it's back.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
            }
            .padding(12)
            .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 12))
        } else if let active = model.agent?.info.queue?.active, let job = active.first {
            HStack(spacing: 10) {
                ProgressView().controlSize(.small)
                Text("Mac is publishing \((job.path ?? "").split(separator: "/").last.map(String.init) ?? "…")")
                    .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                Spacer()
                if let p = job.progress { Text("\(Int(p * 100))%").font(.caption.monospacedDigit()).foregroundStyle(.secondary) }
            }
            .padding(10)
            .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 12))
        }
    }
}


/// Consecutive items from the same folder (a render pass, a batch of debug
/// images, an asset catalog) collapse into one card so they don't bury the feed.
enum FeedEntry: Identifiable {
    case single(FeedItem)
    case burst([FeedItem])

    static let minBurst = 4

    var id: String {
        switch self {
        case .single(let i): return "s\(i.id)"
        case .burst(let items): return "b\(items[0].id)-\(items.count)"
        }
    }

    static func group(_ items: [FeedItem]) -> [FeedEntry] {
        var out: [FeedEntry] = []
        var run: [FeedItem] = []
        func flush() {
            if run.count >= minBurst { out.append(.burst(run)) } else { out += run.map { .single($0) } }
            run = []
        }
        for item in items {
            if let last = run.last, last.asset.project.slug == item.asset.project.slug,
               last.asset.parentPath == item.asset.parentPath {
                run.append(item)
            } else {
                flush()
                run = [item]
            }
        }
        flush()
        return out
    }
}

struct FeedBurstCard: View {
    let items: [FeedItem]
    var isNew = false

    var body: some View {
        let a = items[0].asset
        VStack(alignment: .leading, spacing: 8) {
            let shown = Array(items.prefix(6))
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 3), count: 3), spacing: 3) {
                ForEach(shown) { item in
                    RemoteImage(file: item.version.thumb, maxPixel: 400).fillBox(1)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(alignment: .topLeading) {
                HStack {
                    Label("\(items.count) items", systemImage: "square.stack.3d.up.fill")
                        .font(.caption2.weight(.semibold))
                        .padding(.horizontal, 7).padding(.vertical, 3)
                        .background(.ultraThinMaterial, in: Capsule())
                    Spacer()
                    if isNew {
                        Text("NEW").font(.caption2.weight(.heavy))
                            .padding(.horizontal, 7).padding(.vertical, 3)
                            .background(Color.accentColor, in: Capsule()).foregroundStyle(.white)
                    }
                }
                .padding(8)
            }
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(a.folder.isEmpty ? a.project.name : (a.folder.split(separator: "/").last.map(String.init) ?? a.folder))
                        .font(.headline).lineLimit(1)
                    Text("\(a.project.name) · \(a.folder) · \(kindSummary)").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer()
                Text(Fmt.time(items[0].version.date)).font(.caption).foregroundStyle(.secondary)
            }
        }
        .contentShape(Rectangle())
    }

    private var kindSummary: String {
        let counts = Dictionary(grouping: items, by: \.asset.kind).mapValues(\.count)
        return counts.sorted { $0.value > $1.value }.map { "\($0.value) \(Kind.label($0.key).lowercased())" }
            .joined(separator: ", ")
    }
}
