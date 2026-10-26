import SwiftUI

/// Settings → Vault (iPhone and Mac): the secrets agents keep by name (store_secret), who may use
/// each one, and every store, save, run and reseal. Values never reach the app: only names,
/// machines and paths. From here you can take someone's access away or revoke a secret.
struct VaultSection: View {
    @Environment(AppModel.self) private var model
    @State private var items: [VaultItem] = []
    @State private var open: VaultItem?
    @State private var problem: String?

    var body: some View {
        Section {
            if items.isEmpty {
                Text("Nothing stored yet").foregroundStyle(.secondary)
                    .settingStop(SettingsItem.vault.id)
            }
            ForEach(items) { item in
                let stop = item.id == items.first?.id ? SettingsItem.vault.id : "security.vault.\(item.name)"
                // the row opens the secret; who has it and where it was last used open themselves (MB-660), so the row
                // is a tap, not a button around them
                HStack(alignment: .firstTextBaseline) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(item.name).fontWeight(.medium).foregroundStyle(.primary)
                        RefWords(VaultText.summaryParts(item), stop: stop).font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if item.expired {
                        Text("Expired").font(.caption).foregroundStyle(Tone.warm)
                    } else if let v = item.version {
                        Text("v\(v)").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                }
                .contentShape(Rectangle())
                .onTapGesture { open = item }
                .clickable()
                .accessibilityElement(children: .contain)
                .accessibilityAddTraits(.isButton)
                .accessibilityAction { open = item }
                .contextMenu { RefMenuItems(RefWords.targets(VaultText.summaryParts(item))) }
                .settingStop(stop, activate: { open = item })
                .accessibilityIdentifier("vault-\(item.name)")
            }
            if let problem {
                Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
            }
        } header: {
            Text("Vault")
        } footer: {
            Text("Secrets agents keep by name. They use them without seeing them, on machines you've approved. Every use is logged here; values never are.")
        }
        .task { await load() }
        .sheet(item: $open, onDismiss: { Task { await load() } }) { item in
            VaultItemSheet(name: item.name)
        }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            items = try await api.vault()
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
    }
}

/// One secret: who has it, its versions, its log, and revoking.
struct VaultItemSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let name: String
    @State private var item: VaultItem?
    @State private var problem: String?
    @State private var confirmRevoke = false
    @State private var removing: String?
    @State private var revokedPaths: [String]?

    var body: some View {
        NavigationStack {
            Form {
                if let item {
                    Section {
                        LabeledContent("What", value: VaultText.what(item))
                        if let v = item.version { LabeledContent("Version", value: "v\(v)") }
                        // who and where open their own pages (MB-660): their profile, the machine's page
                        if let by = item.createdBy { LabeledContent("Stored first by") { RefLink("@\(by)", Ref.member(by)) } }
                        LabeledContent("Sealed for") {
                            if item.machines.isEmpty { Text("–") } else {
                                // each machine as a chip with whether it's online; its names as links where they don't fit
                                ViewThatFits(in: .horizontal) {
                                    HStack(spacing: Space.xs) {
                                        ForEach(item.machines, id: \.self) { RefChip(model.look(machine: $0), url: Ref.machine($0), small: true) }
                                    }
                                    Text(VaultText.machines(item.machines))
                                }
                            }
                        }
                        if let e = item.expiresAt {
                            LabeledContent(item.expired ? "Expired" : "Expires", value: Fmt.ago(e))
                        }
                        if let note = item.note, !note.isEmpty { Text(note).font(.callout) }
                    }
                    Section {
                        ForEach(item.access, id: \.self) { handle in
                            HStack {
                                RefLink("@\(handle)", Ref.member(handle))
                                Spacer()
                                if handle != item.createdBy {
                                    Button("Remove", role: .destructive) { removing = handle }
                                        .buttonStyle(.borderless).clickable().font(.callout)
                                }
                            }
                        }
                    } header: {
                        Text("Who can use it")
                    }
                    Section("Log") {
                        if item.log.isEmpty { Text("No uses yet").foregroundStyle(.secondary) }
                        ForEach(item.log) { entry in
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(alignment: .firstTextBaseline) {
                                    Label { Text(VaultText.linked(entry)) } icon: { Image(systemName: VaultText.icon(entry.action)) }
                                        .font(.callout)
                                    Spacer()
                                    Text(Fmt.ago(entry.at)).font(.caption).foregroundStyle(.secondary)
                                }
                                if let detail = entry.detail, !detail.isEmpty {
                                    Text(detail).font(.caption.monospaced()).foregroundStyle(.secondary)
                                        .lineLimit(2).textSelection(.enabled)
                                }
                            }
                        }
                    }
                    if item.revokedAt == nil {
                        Section {
                            Button("Revoke \(item.name)…", role: .destructive) { confirmRevoke = true }
                        } footer: {
                            Text("Deletes every seal, so no agent can use it again. Files it was already saved to stay where they are; revoking lists them.")
                        }
                    }
                } else if problem == nil {
                    MarkLoader()
                }
                if let problem {
                    Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
                }
            }
            .formStyle(.grouped)
            .navigationTitle(name)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .task { await load() }
            .confirmationDialog("Revoke \(name)?", isPresented: $confirmRevoke, titleVisibility: .visible) {
                Button("Revoke for Everyone", role: .destructive) { Task { await revoke() } }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("No agent will be able to use it again.")
            }
            .confirmationDialog("Take \(name) away from @\(removing ?? "")?",
                                isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
                                titleVisibility: .visible, presenting: removing) { handle in
                Button("Remove @\(handle)", role: .destructive) { Task { await remove(handle) } }
                Button("Cancel", role: .cancel) {}
            }
            .alert("Revoked \(name)", isPresented: Binding(get: { revokedPaths != nil },
                                                            set: { if !$0 { revokedPaths = nil } })) {
                Button("OK") { dismiss() }
            } message: {
                Text(revokedPaths?.isEmpty == false
                     ? "It's still in these files:\n" + (revokedPaths ?? []).joined(separator: "\n")
                     : "It was never saved to a file.")
            }
        }
        #if os(macOS)
        .frame(minWidth: 480, minHeight: 520)
        #else
        .linksClose { SettingsNav.shared.shown = false }     // Settings' sheet, this one with it: what opens isn't behind them
        #endif
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            item = try await api.vaultItem(name)
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
    }

    private func remove(_ handle: String) async {
        guard let api = model.api else { return }
        do {
            try await api.removeVaultAccess(name, handle: handle)
        } catch {
            problem = LoadFailure(error).message
        }
        await load()
    }

    private func revoke() async {
        guard let api = model.api else { return }
        do {
            revokedPaths = try await api.revokeVault(name).savedAt
        } catch {
            problem = LoadFailure(error).message
        }
    }
}

enum VaultText {
    static func what(_ item: VaultItem) -> String {
        if item.kind == "env", let keys = item.keys, !keys.isEmpty { return keys.joined(separator: ", ") }
        return item.kind == "file" ? "A file" : "–"
    }

    static func summary(_ item: VaultItem) -> String {
        let who = item.access.map { "@\($0)" }.joined(separator: ", ")
        if let last = item.log.first {
            return "\(who) · \(action(last)) \(Fmt.ago(last.at))"
        }
        return who
    }

    /// `summary` with each person and machine opening it (MB-660); the same words.
    static func summaryParts(_ item: VaultItem) -> [RefWords.Part] {
        var out: [RefWords.Part] = []
        for (i, h) in item.access.enumerated() {
            if i > 0 { out.append(.words(", ")) }
            out.append(.ref("@\(h)", Ref.member(h)))
        }
        guard let last = item.log.first else { return out }
        return out + [.words(" · ")] + actionParts(last) + [.words(" \(Fmt.ago(last.at))")]
    }

    /// `action` with who did it and the machine as links.
    static func actionParts(_ e: VaultLogEntry) -> [RefWords.Part] {
        let words = action(e)
        var refs: [(String, URL)] = []
        if let by = e.by { refs.append(("@\(by)", Ref.member(by))) }
        if let m = e.machine { refs.append((m, Ref.machine(m))) }
        var out: [RefWords.Part] = []
        var rest = Substring(words)
        for (label, url) in refs {
            let key = url.host() == "machine" ? " on " + label : label
            guard let at = rest.range(of: key) else { continue }
            let start = url.host() == "machine" ? rest.index(at.lowerBound, offsetBy: 4) : at.lowerBound
            out.append(.words(String(rest[..<start])))
            out.append(.ref(label, url))
            rest = rest[at.upperBound...]
        }
        if !rest.isEmpty { out.append(.words(String(rest))) }
        return out.filter { if case .words(let w) = $0 { !w.isEmpty } else { true } }
    }

    static func action(_ e: VaultLogEntry) -> String {
        let by = e.by.map { "@\($0)" } ?? "Someone"
        let on = e.machine.map { " on \($0)" } ?? ""
        let v = e.version.map { " v\($0)" } ?? ""
        switch e.action {
        case "stored": return "\(by) stored\(v)\(on)"
        case "saved": return "\(by) saved\(v)\(on)"
        case "run": return "\(by) ran a command with\(v)\(on)"
        case "resealed": return "Sealed\(v)\(on)"
        case "granted": return "\(by) gave access"
        case "ungranted": return "Access taken away"
        case "revoked": return "Revoked"
        default: return "\(by) \(e.action)\(v)\(on)"
        }
    }

    /// A use's line with who did it opening their profile and the machine its page (MB-660).
    static func linked(_ e: VaultLogEntry) -> AttributedString {
        RefLinks.linked(action(e), [(e.by.map { "@\($0)" } ?? "", e.by.map(Ref.member)),
                                    (e.machine ?? "", e.machine.map(Ref.machine))])
    }

    /// "mac-m4, nixos": each machine opening its page.
    static func machines(_ names: [String]) -> AttributedString {
        RefLinks.linked(names.joined(separator: ", "), names.map { ($0, Ref.machine($0) as URL?) })
    }

    static func icon(_ action: String) -> String {
        switch action {
        case "stored": return "tray.and.arrow.down"
        case "saved": return "doc.badge.arrow.up"
        case "run": return "terminal"
        case "resealed": return "lock.rotation"
        case "granted": return "person.badge.plus"
        case "ungranted": return "person.badge.minus"
        case "revoked": return "xmark.seal"
        default: return "circle"
        }
    }
}

extension View {
    /// Links in a sheet that covers the app (the iPhone's and iPad's): `close` puts it away first, then the link opens
    /// as the app's links do, so what it opens isn't hidden behind the sheet.
    func linksClose(_ close: @escaping () -> Void) -> some View { modifier(LinksClose(close: close)) }
}

private struct LinksClose: ViewModifier {
    /// the app's, from outside the sheet
    @Environment(\.openURL) private var openURL
    let close: () -> Void

    func body(content: Content) -> some View {
        content.environment(\.openURL, OpenURLAction { url in
            close()
            openURL(url)
            return .handled
        })
    }
}
