import SwiftUI

struct NotesView: View {
    @Environment(AppModel.self) private var model
    @State private var showResolved = false
    @State private var notes: [Note] = []
    @State private var error: String?

    var body: some View {
        List {
            Picker("Show", selection: $showResolved) {
                Text("Open").tag(false)
                Text("Resolved").tag(true)
            }
            .pickerStyle(.segmented)
            .listRowBackground(Color.clear)
            .listRowInsets(EdgeInsets())

            ForEach(groups, id: \.0) { title, items in
                Section(title) {
                    ForEach(items) { note in
                        NavigationLink(value: Route.asset(note.assetId, seek: note.timecode)) {
                            NoteListRow(note: note)
                        }
                        .swipeActions(edge: .trailing) {
                            Button(role: .destructive) { Task { await delete(note) } } label: {
                                Label("Delete", systemImage: "trash")
                            }
                        }
                        .swipeActions(edge: .leading) {
                            Button { Task { await toggle(note) } } label: {
                                Label(note.resolved ? "Reopen" : "Resolve",
                                      systemImage: note.resolved ? "arrow.uturn.backward" : "checkmark")
                            }
                            .tint(note.resolved ? .orange : .green)
                        }
                    }
                }
            }
        }
        .overlay {
            if notes.isEmpty {
                ContentUnavailableView(showResolved ? "No resolved notes" : "No open notes", systemImage: "text.bubble",
                                       description: Text("Add notes while reviewing. They go back to the Mac as review-notes.md and Resolve markers."))
            }
        }
        .navigationTitle("Notes")
        .toolbar { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }
        .task(id: showResolved) { await load() }
        .refreshable { await load() }
    }

    private var groups: [(String, [Note])] {
        var out: [(String, [Note])] = []
        for note in notes {
            let key = note.asset.map { "\($0.project.name) · \($0.title)" } ?? "Asset \(note.assetId)"
            if let i = out.firstIndex(where: { $0.0 == key }) { out[i].1.append(note) } else { out.append((key, [note])) }
        }
        return out.map { ($0.0, $0.1.sorted { ($0.timecode ?? .infinity, $0.createdAt) < ($1.timecode ?? .infinity, $1.createdAt) }) }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            notes = try await api.notes(open: !showResolved)
            error = nil
        } catch { self.error = error.localizedDescription }
    }

    private func toggle(_ note: Note) async {
        guard let api = model.api else { return }
        _ = try? await api.patchNote(note.id, NotePatchBody(resolved: !note.resolved))
        await load()
        await model.refreshStatus()
    }

    private func delete(_ note: Note) async {
        guard let api = model.api else { return }
        try? await api.deleteNote(note.id)
        await load()
        await model.refreshStatus()
    }
}

struct NoteListRow: View {
    let note: Note

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                if let t = note.timecode {
                    Text(Fmt.timecode(t)).font(.caption.monospacedDigit().weight(.semibold))
                        .padding(.horizontal, 6).padding(.vertical, 2)
                        .background(Color.accentColor.opacity(0.15), in: Capsule()).foregroundStyle(.tint)
                }
                if note.x != nil { Image(systemName: "mappin").font(.caption).foregroundStyle(.tint) }
                if let v = note.versionNumber { Text("v\(v)").font(.caption2).foregroundStyle(.secondary) }
                Spacer()
                SyncBadge(note: note)
            }
            Text(note.body).font(.body)
            Text("\(note.author ?? "") · \(Fmt.ago(note.createdAt))").font(.caption2).foregroundStyle(.secondary)
        }
        .padding(.vertical, 2)
    }
}

/// Whether the Mac has picked a note up (Resolve marker or review-notes.md).
struct SyncBadge: View {
    let note: Note

    var body: some View {
        if note.syncedAt != nil {
            if note.markerFrame != nil {
                Label("Marker in Resolve", systemImage: "bookmark.fill").font(.caption2).foregroundStyle(.purple)
            } else if note.syncInfo?["marker"]?.string == "failed" {
                Label("Marker failed", systemImage: "exclamationmark.triangle").font(.caption2).foregroundStyle(.orange)
            } else {
                Label("On the Mac", systemImage: "checkmark.circle").font(.caption2).foregroundStyle(.secondary)
            }
        } else {
            Label("Not synced yet", systemImage: "clock").font(.caption2).foregroundStyle(.tertiary)
        }
    }
}
