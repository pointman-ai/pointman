import SwiftUI

// Edit Today (docs/dev/today.md, "Your order"; thread 7945): which sections Today shows and in what order,
// saved as `app.today.sections`. Shown ones first, in order; under them the rest you could add, core's and
// your extensions'. A sheet on the iPhone and the iPad (drag to reorder, − to hide, + to add); on the Mac all of
// it by keyboard (James, 5179 [5994]): ↑/↓ pick, ⌥↑/⌥↓ move, Space hides or shows, A adds from a KeyPicker,
// Return saves and Esc cancels. In step with the config files (James, 7945 [8039]): it reads your settings
// again as it opens and follows them while it's open (an app.toml edit comes as `config.updated`), and its
// save goes to core, whose nodes write app.toml. Shared with the Mac.

struct EditTodayView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    private let start: [String]?
    private let offers: [TodayOffer]?
    private let source: (any TodaySource)?
    private let close: (() -> Void)?
    @State private var order: TodayOrder?
    @State private var problem: String?
    @State private var saving = false
    #if os(macOS)
    @State private var picked: String?
    @State private var adding = false
    @FocusState private var focused: Bool
    #endif

    /// `order`: the order to start from (else yours, from your settings). `offers`: what you could add (renders,
    /// tests; else asked of core). `source`: where to ask (else the board). `close`: what Save and Cancel do
    /// once they're done (else the sheet goes).
    init(order: [String]? = nil, offers: [TodayOffer]? = nil, source: (any TodaySource)? = nil, close: (() -> Void)? = nil) {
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

    private func save() {
        guard let order, !saving else { return }
        guard order.changed else { return finish() }
        saving = true
        let ids = order.ids
        Task {
            let said = await model.setConfig(quiet: true) { _ in [AppConfig.todayKey: .array(ids.map(JSONValue.string))] }
            saving = false
            if let said { problem = "Couldn't save: \(said)" } else { finish() }
        }
    }

    private func finish() {
        if let close { close() } else { dismiss() }
    }

    // MARK: iPhone and iPad

    #if os(iOS)
    private var content: some View {
        NavigationStack {
            List {
                if let order {
                    Section {
                        ForEach(order.shown) { row($0, shown: true) }
                            .onMove { self.order?.move(fromOffsets: $0, toOffset: $1) }
                    } header: {
                        headline("Shown")
                    } footer: {
                        Text(order.shown.isEmpty ? "Today shows only the date." : "Saved as app.today.sections, in app.toml too.")
                    }
                    if !order.hidden.isEmpty {
                        Section { ForEach(order.hidden) { row($0, shown: false) } } header: { headline("More to add") }
                    }
                }
                ForEach(notes, id: \.self) { note in
                    Section { Text(note).font(.footnote).foregroundStyle(.secondary) }
                }
            }
            .environment(\.editMode, .constant(.active))
            .lookSky()
            .navigationTitle("Edit Today")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { finish() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { save() }.fontWeight(.semibold).disabled(saving || order == nil)
                }
            }
        }
    }

    private func headline(_ text: String) -> some View {
        Text(text).font(.headline).foregroundStyle(Color.primary).textCase(nil)
    }

    private func row(_ row: TodayOrder.Row, shown: Bool) -> some View {
        HStack(spacing: Space.m) {
            Button { withAnimation(.snappy) { order?.toggle(row.id) } } label: {
                Image(systemName: shown ? "minus.circle.fill" : "plus.circle.fill")
                    .font(.title3).symbolRenderingMode(.palette)
                    .foregroundStyle(.white, shown ? Tone.needsYou : Tone.done)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(shown ? "Hide \(row.title)" : "Show \(row.title)")
            TodayOrderRowLabel(row: row, shown: shown)
        }
        .lookRow()
        .deleteDisabled(true)
        .moveDisabled(!shown)
        .accessibilityActions {
            if shown {
                Button("Move up") { withAnimation { _ = order?.move(row.id, by: -1) } }
                Button("Move down") { withAnimation { _ = order?.move(row.id, by: 1) } }
            }
        }
        .accessibilityIdentifier("edit-today-\(row.id)")
    }
    #endif

    // MARK: the Mac, by keyboard

    #if os(macOS)
    private var content: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Edit Today").font(.title3.weight(.semibold))
                Text("What Today shows, and in what order: app.today.sections, in app.toml too").font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, Space.xl).padding(.top, Space.l).padding(.bottom, Space.m)
            if adding, let order {
                KeyPicker(title: "Add a section", prompt: "Find a section",
                          rows: order.hidden.map { KeyPick(id: $0.id, title: $0.title, detail: $0.detail, mark: .symbol($0.symbol)) },
                          numbered: true,
                          pick: { pick, _ in
                              withAnimation(.snappy) { self.order?.show(pick.id) }
                              picked = pick.id
                              adding = false
                          },
                          back: { adding = false })
                    .padding(.horizontal, Space.xl).padding(.bottom, Space.l)
                    .frame(maxHeight: .infinity, alignment: .top)
            } else {
                list
            }
            ForEach(notes, id: \.self) { note in
                Text(note).font(.callout).foregroundStyle(.secondary)
                    .padding(.horizontal, Space.xl).padding(.bottom, Space.s)
            }
            Divider()
            HStack(spacing: Space.m) {
                HStack(spacing: 14) {
                    Text("↑↓ pick")
                    Text("⌥↑↓ move")
                    Text("space hide or show")
                    Text("A add")
                }
                .font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button("Cancel") { finish() }
                    .keyboardShortcut(adding ? nil : .cancelAction)
                Button("Save") { save() }
                    .keyboardShortcut(adding ? nil : .defaultAction)
                    .disabled(saving || order == nil)
            }
            .padding(.horizontal, Space.l).padding(.vertical, Space.s)
        }
        .frame(width: 500, height: 580)
        .background { SkyBackground() }
        .onChange(of: adding) { _, now in if !now { focused = true } }
    }

    private var list: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: Space.m) {
                    if let order {
                        Text("Shown").font(.headline)
                        card {
                            if order.shown.isEmpty {
                                Text("None: Today shows only the date.").font(.subheadline).foregroundStyle(.secondary)
                                    .padding(Space.s)
                            }
                            ForEach(Array(order.shown.enumerated()), id: \.element.id) { i, row in macRow(row, number: i + 1) }
                        }
                        if !order.hidden.isEmpty {
                            Text("More to add").font(.headline).padding(.top, Space.s)
                            card { ForEach(order.hidden) { macRow($0, number: nil) } }
                        }
                    }
                }
                .padding(.horizontal, Space.xl).padding(.bottom, Space.l)
            }
            .onChange(of: picked) { _, id in
                if let id { withAnimation(.snappy(duration: 0.15)) { proxy.scrollTo(id, anchor: nil) } }
            }
        }
        .focusable()
        .focused($focused)
        .focusEffectDisabled()
        .defaultFocus($focused, true)
        .onAppear { focused = true }
        .onKeyPress(keys: [.upArrow, .downArrow], phases: [.down, .repeat]) { press in
            let by = press.key == .upArrow ? -1 : 1
            if press.modifiers.contains(.option) {
                guard let id = current?.id else { return .handled }
                withAnimation(.snappy(duration: 0.15)) { _ = order?.move(id, by: by) }
            } else {
                step(by)
            }
            return .handled
        }
        .onKeyPress(.space) {
            if let id = current?.id { withAnimation(.snappy(duration: 0.15)) { order?.toggle(id) }; picked = id }
            return .handled
        }
        .onKeyPress(keys: [.delete, .deleteForward]) { _ in
            if let id = current?.id, order?.isShown(id) == true { withAnimation(.snappy(duration: 0.15)) { order?.hide(id) } }
            return .handled
        }
        .onKeyPress(characters: CharacterSet(charactersIn: "aA+")) { _ in
            guard order?.hidden.isEmpty == false else { return .handled }
            adding = true
            return .handled
        }
    }

    /// The row picked: the one moved to, else the first.
    private var current: TodayOrder.Row? {
        guard let rows = order?.rows else { return nil }
        return rows.first { $0.id == picked } ?? rows.first
    }

    private func step(_ by: Int) {
        guard let rows = order?.rows, !rows.isEmpty else { return }
        let i = rows.firstIndex { $0.id == current?.id } ?? 0
        picked = rows[min(max(0, i + by), rows.count - 1)].id
    }

    private func card<Content: View>(@ViewBuilder _ rows: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 2) { rows() }
            .padding(Space.xs)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
    }

    private func macRow(_ row: TodayOrder.Row, number: Int?) -> some View {
        let on = row.id == current?.id
        return HStack(spacing: Space.s) {
            Group {
                if let number {
                    Text("\(number)").font(.caption.monospacedDigit().weight(.semibold)).foregroundStyle(.secondary)
                } else {
                    Image(systemName: "plus").font(.caption.weight(.semibold)).foregroundStyle(Tone.done)
                }
            }
            .frame(width: 18, height: 18)
            .background(RoundedRectangle(cornerRadius: 4).fill(Color.primary.opacity(0.08)))
            TodayOrderRowLabel(row: row, shown: number != nil)
        }
        .padding(.horizontal, Space.s).padding(.vertical, Space.xs)
        .background(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous)
            .fill(on ? AnyShapeStyle(Tone.working.opacity(0.22)) : AnyShapeStyle(Color.clear)))
        // as KeyPicker's: the theme's accent, which stays when the window isn't key
        .overlay(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous)
            .strokeBorder(on ? AnyShapeStyle(Tone.working.opacity(0.6)) : AnyShapeStyle(Color.clear), lineWidth: 1))
        .contentShape(Rectangle())
        .onTapGesture(count: 2) { withAnimation(.snappy(duration: 0.15)) { order?.toggle(row.id) }; picked = row.id }
        .onTapGesture { picked = row.id; focused = true }
        .id(row.id)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("edit-today-\(row.id)")
    }
    #endif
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
                if !row.detail.isEmpty {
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
