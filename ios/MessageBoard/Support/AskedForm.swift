import SwiftUI

// An agent's asked form (ask_secret; MB-935, James's pick A, channel 649 [76830]): its card's Continue opens one large
// field per value, its label above it, and "When to use" last, a note agents read. Cancel · title · Done. A sheet on the
// phone; on the Mac in place under its card. `/secrets add` and an extension's `add` keep SecretSheet. Shared with the Mac.

/// What's typed in an agent's form, and how storing it goes, kept by its post (AppModel.askedForms): closed before Done, it
/// opens as it was until the app quits. In memory only, never saved: the values are secrets.
@MainActor @Observable
final class AskedDraft: Identifiable {
    private(set) var draft: SecretDraft
    /// the empty field Done stopped at, by its name
    var needed: String?
    /// why storing it didn't work; the values stay, for another try
    private(set) var failure: String?
    private(set) var saving = false
    /// saving, for over 400 ms
    private(set) var slow = false
    /// stored from here, before the channel reloads
    private(set) var stored = false
    private let blank: SecretDraft

    /// `failure`, `needed`, `stored`, `slow`: renders
    init(_ draft: SecretDraft, needed: String? = nil, failure: String? = nil, stored: Bool = false, slow: Bool = false) {
        self.draft = draft
        self.needed = needed
        self.failure = failure
        self.stored = stored
        self.slow = slow
        var blank = draft
        blank.request = nil                              // a Change answers no request, and is announced nowhere
        blank.channel = nil
        blank.value = ""
        blank.note = ""
        blank.rows = draft.rows.map { rows in
            var rows = rows
            for row in rows.rows { rows.set(row.id, value: "") }
            return rows
        }
        self.blank = blank
    }

    /// Its values by name, or the one it's named for.
    var fields: [OpenRow] { draft.rows?.rows ?? [OpenRow(name: draft.name, value: draft.value, fixed: true)] }

    func set(_ name: String, _ value: String) {
        if let row = draft.rows?.rows.first(where: { $0.name == name }) { draft.rows?.set(row.id, value: value) }
        else if draft.rows == nil { draft.value = value }
        if needed == name && !value.isEmpty { needed = nil }      // a field writes "" as it takes the cursor
    }

    /// When to use: at most core's 300 characters.
    var note: String {
        get { draft.note }
        set { draft.note = String(String.UnicodeScalarView(newValue.unicodeScalars.prefix(300))) }
    }

    /// The first field Done needs: a required one left empty, or with none filled in at all the first.
    var missing: String? {
        fields.first { !$0.optional && $0.kept.isEmpty }?.name ?? (fields.allSatisfy(\.kept.isEmpty) ? fields.first?.name : nil)
    }

    /// For a new version, once it's in the vault: the fields empty, as a value is never read back.
    func change() {
        if draft.request != nil { (draft, needed, failure) = (blank, nil, nil) }
    }

    /// Whether it's in: not when it failed, or is being stored already.
    func store(_ api: API, wire: Wire = .shared, ws: () async throws -> String?) async -> Bool {
        guard !saving else { return false }
        saving = true
        let progress = Task { try? await Task.sleep(for: SecretChip.slow); if !Task.isCancelled { slow = true } }
        defer { progress.cancel(); saving = false; slow = false }
        do {
            guard let ws = try await ws() else { throw VaultWrite.Problem("This board has no workspace.") }
            _ = try await VaultWrite.store(draft, api: api, ws: ws, wire: wire)
            (draft, failure, stored) = (blank, nil, true)
            return true
        } catch {
            failure = LoadFailure.line("Not stored", error)
            AccessibilityNotification.Announcement(failure ?? "").post()
            return false
        }
    }
}

struct AskedForm: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    let typed: AskedDraft
    let request: SecretRequest
    let close: () -> Void
    /// the field with the cursor, by its name; "" is When to use's
    @FocusState private var focus: String?

    var body: some View {
        #if os(macOS)
        VStack(spacing: 0) {
            HStack(spacing: Space.m) {
                Button("Cancel", action: close).help("Cancel (Esc)").accessibilityIdentifier("asked-cancel")
                Text(request.shown).font(.headline).lineLimit(1).frame(maxWidth: .infinity)
                doneButton.inkButton().help(Keys.shared.hint("Done", "form.done"))
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            Divider()
            fields
        }
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).stroke(Tone.warm.opacity(0.5)))
        .frame(maxWidth: 520)
        .onExitCommand(perform: close)
        .formKeys { id in
            guard id == "form.done", focus != nil else { return false }
            done()
            return true
        }
        .accessibilityIdentifier("asked-form")
        #else
        NavigationStack {
            VStack(spacing: 0) {
                trouble.padding(.horizontal, Space.l)    // above what scrolls, so it's seen from any field
                ScrollView { fields }.scrollDismissesKeyboard(.interactively)
            }
            .navigationTitle(request.shown)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel", action: close).keyboardShortcut(.cancelAction).accessibilityIdentifier("asked-cancel")
                }
                ToolbarItem(placement: .confirmationAction) { doneButton.keyboardShortcut(.return, modifiers: .command) }
            }
        }
        #endif
    }

    @ViewBuilder private var doneButton: some View {
        if typed.slow { MarkLoader().controlSize(.small).accessibilityLabel("Storing…") } else {
            Button("Done", action: done).accessibilityIdentifier("asked-done")
        }
    }

    @ViewBuilder private var trouble: some View {
        if let failure = typed.failure {
            FailedLine(text: failure, retry: store)
        }
    }

    private var fields: some View {
        VStack(alignment: .leading, spacing: Space.l) {
            #if os(macOS)
            trouble
            #endif
            ForEach(typed.fields, id: \.name, content: field)
            Text(request.sealedLine).font(.caption).foregroundStyle(.secondary)
            labelled("When to use (optional, 300 characters)", "", spoken: "When to use, optional, 300 characters",
                     hint: "Agents read this, and it's posted in the thread. It isn't sealed.") {
                TextField("", text: Binding(get: { typed.note }, set: { typed.note = $0 }), axis: .vertical).lineLimit(1...4)
                    .onSubmit(done)
            }
            Text("Agents read this, and it's posted in the thread. It isn't sealed.").font(.caption).foregroundStyle(.secondary)
                .padding(.top, Space.xs - Space.l)
                .accessibilityHidden(true)
            #if os(macOS)
            Text(["Tab next field", Keys.shared.label("form.done").isEmpty ? nil : "\(Keys.shared.label("form.done")) done", "Esc cancel"]
                .compactMap { $0 }.joined(separator: " · "))
                .font(.caption).foregroundStyle(.tertiary)
            #endif
        }
        .disabled(typed.saving)
        .padding(Space.l)
        .onAppear { focus = typed.needed ?? typed.missing }
    }

    /// Return goes on to the next field, and from the last value to When to use.
    private func field(_ row: OpenRow) -> some View {
        let label = row.title ?? row.name
        let text = Binding(get: { typed.fields.first { $0.name == row.name }?.value ?? "" }, set: { typed.set(row.name, $0) })
        return labelled(row.optional ? label : "\(label) *", row.name, spoken: row.optional ? label : "\(label), required") {
            Group {
                if row.plain {
                    TextField("", text: text)
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                } else {
                    SecureField("", text: text)
                }
            }
            .onSubmit {
                let names = typed.fields.map(\.name)
                focus = names.firstIndex(of: row.name).flatMap { $0 + 1 < names.count ? names[$0 + 1] : nil } ?? ""
            }
            .accessibilityIdentifier("asked-field-\(row.name)")
        }
    }

    /// A field with its label above it, and "Needed" beside that when Done stopped there (under it at the largest text).
    private func labelled(_ label: String, _ name: String, spoken: String, hint: String = "",
                          @ViewBuilder _ entry: () -> some View) -> some View {
        let needed = typed.needed == name, lit = needed || focus == name
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: Space.s))
        return VStack(alignment: .leading, spacing: Space.xs) {
            layout {
                Text(label).foregroundStyle(.secondary)
                if needed { Text("Needed").fontWeight(.semibold).foregroundStyle(Tone.needsYou) }
            }
            .font(.subheadline)
            .accessibilityHidden(true)                   // the field says both
            entry()
                .textFieldStyle(.plain)
                .focused($focus, equals: name)
                .accessibilityLabel(needed ? "\(spoken), needed" : spoken)
                .accessibilityHint(hint)
                .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                #if os(iOS)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
                .onTapGesture { focus = name }
                #endif
                .background(RoundedRectangle(cornerRadius: Radius.control, style: .continuous).fill(Color.primary.opacity(Fill.card)))
                .overlay(RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
                    .strokeBorder(needed ? Tone.needsYou : lit ? Tone.new : Color.primary.opacity(Fill.chip), lineWidth: lit ? 2 : 1))
        }
    }

    private func done() {
        typed.needed = typed.missing
        if let needed = typed.needed { focus = needed } else { Task { await store() } }
    }

    private func store() async {
        guard let api = model.api else { return }
        if await typed.store(api, ws: { try await model.workspaceID(BoardV1(api)) }) { close() }
    }
}

extension SecretRequest {
    /// What it's called: its plain title, else the name it's kept by.
    var shown: String { title ?? name }
    /// Its values are named, so it's kept for its extension, not the asker (core's `answered`).
    var several: Bool { fields?.isEmpty == false }
    var sealedLine: String { "Sealed on this device. @\(by) never sees \(several ? "the hidden ones" : "it")." }
}
