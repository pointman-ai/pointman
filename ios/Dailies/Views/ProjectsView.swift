import SwiftUI

struct ProjectsView: View {
    @Environment(AppModel.self) private var model
    @State private var projects: [Project] = []
    @State private var error: String?
    @State private var query = ""
    @State private var results: [Asset] = []

    private let columns = [GridItem(.adaptive(minimum: 160), spacing: 14)]

    var body: some View {
        ScrollView {
            if !query.isEmpty {
                LazyVGrid(columns: columns, spacing: 16) {
                    ForEach(results) { asset in
                        NavigationLink(value: Route.asset(asset.id)) { AssetTile(asset: asset, showProject: true) }
                            .buttonStyle(.plain)
                    }
                }
                .padding()
            } else {
                LazyVGrid(columns: columns, spacing: 16) {
                    ForEach(projects) { project in
                        NavigationLink(value: Route.project(ProjectRef(slug: project.slug, name: project.name))) {
                            ProjectCard(project: project)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding()
                if projects.isEmpty, let error {
                    ContentUnavailableView("Can't load projects", systemImage: "wifi.exclamationmark", description: Text(error))
                }
            }
        }
        .navigationTitle("Projects")
        .searchable(text: $query, prompt: "Search every file")
        .task(id: query) {
            guard !query.isEmpty, let api = model.api else { return }
            try? await Task.sleep(for: .milliseconds(250))
            results = (try? await api.assets(q: query)) ?? []
        }
        .refreshable { await load() }
        .task { await load() }
        .toolbar { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            projects = try await api.projects()
            error = nil
        } catch { self.error = error.localizedDescription }
    }
}

struct ProjectCard: View {
    @Environment(AppModel.self) private var model
    let project: Project

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Group {
                if let cover = project.coverUrl {
                    CoverImage(path: cover)
                } else {
                    Rectangle().fill(.quaternary).overlay(Image(systemName: "folder").font(.largeTitle).foregroundStyle(.secondary))
                }
            }
            .fillBox(4 / 3)
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            Text(project.name).font(.headline).lineLimit(1)
            HStack(spacing: 6) {
                Text("\(project.assetCount) items").font(.caption).foregroundStyle(.secondary)
                Spacer()
                ForEach(project.kinds.keys.sorted(), id: \.self) { k in
                    Image(systemName: Kind.icon(k)).font(.caption2).foregroundStyle(.secondary)
                }
            }
            Text("Updated \(Fmt.ago(project.updatedAt))").font(.caption2).foregroundStyle(.tertiary)
        }
    }
}

/// A cover image referenced by URL only (projects list); the path's sha is the cache key.
struct CoverImage: View {
    @Environment(AppModel.self) private var model
    let path: String
    @State private var image: UIImage?

    var body: some View {
        ZStack {
            if let image { Image(uiImage: image).resizable().scaledToFill() } else { Rectangle().fill(.quaternary) }
        }
        .task(id: path) {
            guard let api = model.api else { return }
            let sha = path.split(separator: "/").dropFirst(1).first.map(String.init) ?? path
            image = await MediaCache.shared.image(sha: sha, url: api.url(path), maxPixel: 600)
        }
    }
}

struct AssetTile: View {
    let asset: Asset
    var showProject = false

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            ZStack {
                if asset.kind == "audio" {
                    RemoteImage(file: asset.latest?.file("waveform"), maxPixel: 600, contentMode: .fit)
                        .padding(8).frame(maxWidth: .infinity, maxHeight: .infinity).background(Color(white: 0.1))
                } else {
                    RemoteImage(file: asset.latest?.thumb, maxPixel: 500)
                }
            }
            .fillBox(1)
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(alignment: .topLeading) {
                Image(systemName: Kind.icon(asset.kind)).font(.caption2.weight(.bold))
                    .padding(5).background(.ultraThinMaterial, in: Circle()).padding(6)
            }
            .overlay(alignment: .bottomTrailing) {
                HStack(spacing: 4) {
                    if asset.openNotes > 0 {
                        Label("\(asset.openNotes)", systemImage: "text.bubble.fill")
                    }
                    if asset.versionCount > 1 { Text("v\(asset.versionCount)") }
                }
                .font(.caption2.weight(.semibold)).labelStyle(.titleAndIcon)
                .padding(.horizontal, 6).padding(.vertical, 3)
                .background(.black.opacity(0.55), in: Capsule()).foregroundStyle(.white)
                .padding(6)
                .opacity(asset.openNotes > 0 || asset.versionCount > 1 ? 1 : 0)
            }
            Text(asset.title).font(.caption.weight(.medium)).lineLimit(1)
            Text(showProject ? asset.project.name : Fmt.ago(asset.updatedAt))
                .font(.caption2).foregroundStyle(.secondary).lineLimit(1)
        }
    }
}

struct ProjectDetailView: View {
    @Environment(AppModel.self) private var model
    let project: ProjectRef
    /// show one folder only (from a grouped feed card), e.g. "work/catalog"
    var folder: String? = nil
    @State private var assets: [Asset] = []
    @State private var kind: String?
    @State private var loaded = false

    private let columns = [GridItem(.adaptive(minimum: 104), spacing: 12)]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                KindFilter(selection: $kind)
                ForEach(groups, id: \.0) { folder, items in
                    VStack(alignment: .leading, spacing: 8) {
                        Text(folder.isEmpty ? "Top level" : folder)
                            .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                        LazyVGrid(columns: columns, spacing: 14) {
                            ForEach(items) { asset in
                                NavigationLink(value: Route.asset(asset.id)) { AssetTile(asset: asset) }
                                    .buttonStyle(.plain)
                            }
                        }
                    }
                }
                if loaded && assets.isEmpty {
                    ContentUnavailableView("Nothing here", systemImage: "tray")
                }
            }
            .padding()
        }
        .navigationTitle(folder.map { $0.split(separator: "/").last.map(String.init) ?? $0 } ?? project.name)
        .task(id: kind) {
            guard let api = model.api else { return }
            assets = (try? await fetch(api)) ?? []
            loaded = true
        }
        .refreshable {
            if let api = model.api { assets = (try? await fetch(api)) ?? assets }
        }
    }

    private func fetch(_ api: API) async throws -> [Asset] {
        let prefix = folder.map { "\(project.slug)/\($0)/" }
        return try await api.assets(project: project.slug, kind: kind, prefix: prefix)
    }

    private var groups: [(String, [Asset])] {
        let grouped = Dictionary(grouping: assets, by: \.folder)
        return grouped.map { ($0.key, $0.value.sorted { $0.updatedAt > $1.updatedAt }) }
            .sorted { ($0.1.first?.updatedAt ?? 0) > ($1.1.first?.updatedAt ?? 0) }
    }
}
