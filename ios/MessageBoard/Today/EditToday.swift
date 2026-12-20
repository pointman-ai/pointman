import SwiftUI

// Today's sections (docs/dev/today.md, "Your order"; channel 7945): which sections Today shows and in what order,
// saved as `app.today.sections`. Shown ones first, in order; under them the rest you could add, core's and
// your extensions'. Opened from Settings › General › Today's sections (channel 649 [9176]). On the iPhone and
// the iPad, a page of Settings like any other: a switch each, Edit to drag the shown ones, saved as you go.
// On the Mac, a sheet, all of it by keyboard (James, 5179 [5994]): ↑/↓ pick, ⌥↑/⌥↓ move, Space or ⌫ hides or
// shows, A adds from a KeyPicker, Return saves and Esc cancels. In step with the config files (James, 7945
// [8039]): it reads your settings again as it opens and follows them while it's open (an app.toml edit comes
// as `config.updated`), and its saves go to core, whose nodes write app.toml. Shared with the Mac.

struct EditTodayView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    private let start: [String]?
    private let offers: [TodayOffer]?
    private let source: (any TodayCore)?
    private let close: (() -> Void)?
    @State private var order: TodayOrder?
    @State private var problem: String?
    @State private var saving = false
    /// the order to save once the save on its way is answered
    @State private var next: [String]?

    /// `order`: the order to start from (else yours, from your settings). `offers`: what you could add (renders,
    /// tests; else asked of core). `source`: where to ask (else the board). `close`: what the Mac's Save and
    /// Cancel do once they're done (else the sheet goes).
    init(order: [String]? = nil, offers: [TodayOffer]? = nil, source: (any TodayCore)? = nil, close: (() -> Void)? = nil) {
        self.start = order
        self.offers = offers
        self.source = source
        self.close = close
    }

    var body: some View {
        content
            .onAppear {
                if order == nil { order = TodayOrder(order: start ?? (model.config ?? AppConfig()).todaySections, offers: offers) }
            }
            .task { await loadOffers() }
            // yours as saved now, not as last read (app.toml may have changed since)
            .task { if start == nil { await model.refreshConfig(force: true) } }
            .onChange(of: (model.config ?? AppConfig()).todaySections) { _, now in
                if start == nil, !saving { withAnimation(.snappy) { order?.follow(now) } }
            }
    }

    /// Said under the list: why it couldn't save or list, or that your order changed elsewhere meanwhile.
    private var notes: [String] {
        var out: [String] = []
        if order?.overtaken == true {
            out.append("Your order changed in app.toml or on another device while you were here: Save puts this one in its place, Cancel keeps that.")
        }
        if let problem { out.append(problem) }
        return out
    }

    /// What core offers besides (extensions' sections), and the titles it gives core's.
    private func loadOffers() async {
        guard offers == nil, let source = source ?? model.api else { return }
        do {
            let page = try await source.today(sections: nil, available: true)
            order?.offer(page.available ?? [], sections: page.sections)
        } catch {
            problem = "Your extensions' sections couldn't be listed: \(LoadFailure(error).message)"
        }
    }

    // MARK: iPhone and iPad

    private var content: some View {
        List {
            if let order {
                Section {
                    ForEach(order.shown) { row($0, shown: true) }
                        .onMove { from, to in change { $0.move(fromOffsets: from, toOffset: to) } }
                } header: {
                    Text("Shown")
                } footer: {
                    Text(order.shown.isEmpty ? "Today shows only the date." : "In this order on Today. Edit to move them.")
                }
                if !order.hidden.isEmpty {
                    Section("More to add") { ForEach(order.hidden) { row($0, shown: false) } }
                }
            }
            ForEach(notes, id: \.self) { note in
                Section { Text(note).font(.footnote).foregroundStyle(.secondary) }
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Today's sections")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { EditButton() }
    }

    private func row(_ row: TodayOrder.Row, shown: Bool) -> some View {
        Toggle(isOn: Binding(get: { shown }, set: { _ in change { $0.toggle(row.id) } })) {
            TodayOrderRowLabel(row: row, shown: shown)
        }
        .deleteDisabled(true)
        .moveDisabled(!shown)
        .accessibilityActions {
            if shown {
                Button("Move up") { change { _ = $0.move(row.id, by: -1) } }
                Button("Move down") { change { _ = $0.move(row.id, by: 1) } }
            }
        }
        .accessibilityIdentifier("edit-today-\(row.id)")
    }

    /// A switch flipped or a row moved: shown at once and saved, as Settings' others are.
    private func change(_ edit: (inout TodayOrder) -> Void) {
        guard order != nil else { return }
        withAnimation(.snappy) { edit(&order!) }
        guard let order, order.changed || saving else { return }
        next = order.ids
        guard !saving else { return }       // it goes when the save on its way is answered
        saving = true
        Task {
            while let ids = next {
                next = nil
                if ids == self.order?.saved { continue }      // moved back to what was just saved
                let said = await model.setConfig(quiet: true) { _ in [AppConfig.todayKey: .array(ids.map(JSONValue.string))] }
                if let said {
                    // back to what's saved, so the switches say what Today shows
                    next = nil
                    problem = "Couldn't save: \(said)"
                    withAnimation(.snappy) { self.order?.revert() }
                } else {
                    problem = nil
                    self.order?.took(ids)
                }
            }
            saving = false
        }
    }

    // MARK: the Mac, by keyboard

}

/// A section's name and what it is, as Edit Today lists it: dimmer while it isn't shown.
struct TodayOrderRowLabel: View {
    let row: TodayOrder.Row
    let shown: Bool

    var body: some View {
        HStack(spacing: Space.m) {
            Image(systemName: row.symbol).font(.body).foregroundStyle(shown ? Tone.working : .secondary)
                .frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title).font(.body.weight(shown ? .semibold : .regular)).lineLimit(1)
                if let from = row.from, !row.gone, row.detail == "From \(from)" {
                    RefWords([.words("From "), .ref(from, Ref.ext(from))])     // the extension it's from (MB-660)
                        .font(.caption).foregroundStyle(.secondary)
                } else if !row.detail.isEmpty {
                    Text(row.detail).font(.caption).foregroundStyle(row.gone ? AnyShapeStyle(Tone.warm) : AnyShapeStyle(.secondary))
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 0)
        }
        .foregroundStyle(shown ? .primary : .secondary)
        .contentShape(Rectangle())
    }
}
