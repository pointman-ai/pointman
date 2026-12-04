import AuthenticationServices
import CryptoKit
import Foundation
import SwiftUI

// Secrets from a reply box, without the value ever being posted (James, channel 2318 [2332]):
// `/secrets add GRAFANA_API_KEY` opens a sheet with a hidden field, the app seals the value to each
// machine that may open it, and core keeps only the sealed copies (shape in [2333]). An agent's
// request for a secret is a card on its post (SecretRequestCard) whose Continue opens its form (AskedForm).
// Shared with the Mac.

/// "/secrets add NAME" or "/secrets add NAME value": what the reply box takes instead of posting. A value
/// typed inline leaves the box at once, and is sealed and stored; with none, the form opens for it. Either way
/// what's posted is `/secrets add NAME pointman://secret/NAME` (SecretPointers), which this leaves alone.
enum SecretCommand {
    static func parse(_ text: String) -> (name: String, value: String?)? {
        guard let m = text.wholeMatch(of: /\/secrets?\s+add\s+([A-Za-z_][A-Za-z0-9_.\-]*)(?:\s+([\s\S]*))?/) else { return nil }
        let value = m.2.map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) }
        if let value, value.wholeMatch(of: /pointman:\/\/secret\/[A-Za-z_][A-Za-z0-9_.\-]*/) != nil { return nil }  // the pointer: a post
        return (String(m.1), value?.isEmpty == true ? nil : value)
    }

    /// Holds a value: what's never kept in a draft (Drafts.save).
    static func holdsValue(_ text: String) -> Bool {
        text.contains("add") && parse(text.trimmingCharacters(in: .whitespacesAndNewlines))?.value != nil
    }

    /// The command as you type it: the box hands over once the name is finished (a space after it),
    /// so the value goes into the hidden field, not the box.
    static func ready(_ text: String) -> (name: String, value: String?)? {
        guard let parsed = parse(text) else { return nil }
        return parsed.value != nil || text.hasSuffix(" ") || text.hasSuffix("\n") ? parsed : nil
    }
}

/// The vault's seal before age ("v1", agent/vault.py `seal(age=False)`), which every node opens: an
/// ephemeral X25519 key agreed with the machine's, HKDF-SHA256 (salt: both public keys, info
/// "messageboard secret v1"), then ChaCha20-Poly1305 with the secret's number as associated data.
/// The sealed copy is base64 of ephemeral key ‖ nonce ‖ ciphertext ‖ tag.
enum VaultSeal {
    static let info = Data("messageboard secret v1".utf8)

    static func seal(_ payload: Data, to machineKey: String, secret: Int) throws -> String {
        try seal(payload, to: machineKey, info: info, authenticating: Data(String(secret).utf8))
    }

    /// The same construction in another domain: a terminal's key has its own info and associated
    /// data (Support/Terminals.swift), so nothing sealed for one opens as the other.
    static func seal(_ payload: Data, to machineKey: String, info: Data, authenticating context: Data) throws -> String {
        guard let theirs = Data(base64Encoded: machineKey), theirs.count == 32 else { throw SealError.badKey }
        let recipient = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: theirs)
        let ephemeral = Curve25519.KeyAgreement.PrivateKey()
        let mine = ephemeral.publicKey.rawRepresentation
        let shared = try ephemeral.sharedSecretFromKeyAgreement(with: recipient)
        let key = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: mine + theirs, sharedInfo: info, outputByteCount: 32)
        let box = try ChaChaPoly.seal(payload, using: key, authenticating: context)
        return (mine + box.combined).base64EncodedString()        // combined: nonce ‖ ciphertext ‖ tag
    }

    /// What's sealed: one variable, as a .env line would hold it (vault.py `read` with keys).
    static func payload(name: String, value: String) throws -> Data {
        try JSONSerialization.data(withJSONObject: ["kind": "env", "vars": [name: value]], options: [.sortedKeys])
    }

    /// What's sealed for a form with several fields (MB-912) or named values (MB-926): the item's one record, every
    /// variable by name, and `plain`, the shown ones' names, sorted (a name not in it is hidden). An empty one is left out.
    /// `plain` names the fields whose entries lose the whitespace around them first; the others are sealed as typed.
    static func payload(vars: [String: String], plain: Set<String> = []) throws -> Data {
        let kept = vars.reduce(into: [String: String]()) { out, v in
            let value = plain.contains(v.key) ? v.value.trimmingCharacters(in: .whitespacesAndNewlines) : v.value
            if !value.isEmpty { out[v.key] = value }
        }
        let shown = plain.filter { kept[$0] != nil }.sorted()
        return try JSONSerialization.data(withJSONObject: ["kind": "env", "vars": kept, "plain": shown], options: [.sortedKeys])
    }

    enum SealError: LocalizedError {
        case badKey
        var errorDescription: String? { "A machine's key isn't a key the vault can seal to." }
    }
}

/// What the sheet opens with: a name, maybe a value typed inline, maybe the request it answers.
struct SecretDraft: Identifiable {
    let id = UUID()
    var name: String
    var value: String = ""
    /// the post where an agent asked for it (it then gets access, and hears it's in)
    var request: Int? = nil
    /// when to use it, which agents read (an asked form's, MB-935)
    var note = ""
    /// the channel whose reply box it came from: core says there that it's in (never the value)
    var channel: Int? = nil
    var access: [String] = []
    /// an extension's form (`/rota add`, Support/ExtensionForms.swift): the name comes from its item
    /// and a label, and the value must fit its pattern
    var form: ExtensionForm? = nil
    var label = ""
    /// what's typed in a form's fields (MB-912), by the field's name
    var vars: [String: String] = [:]
    /// an open form's values (MB-926), each named by the person: an extension's open form, or an agent's ask with `fields`
    var rows: OpenRows? = nil
    /// why storing it at once didn't work: the form then opens with it, the value still there
    var problem: String? = nil

    /// The form's needed: an extension's, no value yet, or storing it at once failed. A reply box's
    /// `/secrets add NAME value` is stored without it (SecretCompose).
    var needsForm: Bool { form != nil || value.isEmpty || problem != nil || request != nil }

    init(name: String, value: String = "", request: Int? = nil, access: [String] = []) {
        self.name = name
        self.value = value
        self.request = request
        self.access = access
    }

    init(form: ExtensionForm) {
        self.name = form.form.asksLabel ? "" : form.form.item
        self.form = form
        if form.form.isOpen { rows = OpenRows(starting: form.form.fields ?? []) }
    }
}

/// A reply box's form while it's open, kept outside the views that draw it (the Mac's Navigator keeps one per channel): what's
/// typed in it, and its sign-in with the link it opened and the code typed for it. A sign-in's page opening beside the channel
/// re-places the channel's panel, which rebuilt the reply box, and the form went, the code GitHub's page asks for with it
/// (James, channel 17421 [18748]; EXT-64). In memory only, never saved: the value is a secret.
@MainActor @Observable
final class KeptSecretForm {
    /// the form as it opened (the reply box's draft)
    var draft: SecretDraft
    /// what's typed in it since (SecretSheet), and its sign-in (SignInSection): read as the form's views are made again, so
    /// typing redraws nothing
    @ObservationIgnored var typed: SecretDraft?
    @ObservationIgnored var signIn: ExtensionSignIn.State?
    @ObservationIgnored var opened: String?
    @ObservationIgnored var code = ""
    /// Sign in yourself (EXT-156): the Sign-in page typed, and the pane its sign-in opened beside the form
    @ObservationIgnored var start = ""
    @ObservationIgnored var pane: PaneRequest?

    init(_ draft: SecretDraft) { self.draft = draft }
}

/// Storing a secret from the app: core makes the version and says which machines to seal it for,
/// the app seals it to each, and core keeps the sealed copies ([2333]). Core never has the value.
enum VaultWrite {
    /// The version core made: its id (`sec_12`), the item it's under, its number, and the machines to seal it for.
    struct Made {
        struct Target { let machine: String; let key: String }
        let id: String
        let item: String?
        let version: Int?
        let sealTo: [Target]
    }

    static func store(_ draft: SecretDraft, api: API, ws: String, wire: Wire = .shared) async throws -> Made {
        let v1 = wire === Wire.shared ? BoardV1(api) : BoardV1(base: api.baseURL, token: api.token, transport: H3Transport(wire: wire))
        let note = draft.note.trimmingCharacters(in: .whitespacesAndNewlines)
        let ask = Components.Schemas.CreateSecretVersionRequest(access: draft.access.isEmpty ? nil : draft.access.map { .init($0) },
                                                               channel: draft.channel.map { .init($0) },
                                                               note: note.isEmpty ? nil : note, request: draft.request.map { .init($0) }, secret: .init(draft.name))
        let made: Made = try await said(missing: "This board can't take secrets from the app yet.") {
            switch try await v1.client.createSecretVersion(path: .init(workspace_id: ws, secret_id: draft.name), body: .json(ask)) {
            case .created(let made):
                let got = try made.body.json
                guard let id = got.secretVersion?.id else { throw BoardV1.Failure.answer("secret version") }
                return Made(id: id, item: got.secretVersion?.secret?.name,     // its name: a pointer names it, never by id (MB-709)
                            version: got.secretVersion?.version.map(Int.init),
                            sealTo: (got.sealTo ?? []).compactMap { t in
                                guard let machine = MachineNames.shared.key(t.machine), let key = t.key else { return nil }
                                return Made.Target(machine: machine, key: key)
                            })
            case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
            }
        }
        guard let number = Int(made.id.split(separator: "_").last ?? "") else { throw Problem("Core's answer had no secret number.") }
        let payload: Data
        if let rows = draft.rows {                                  // named values (MB-926): one record, the shown ones in `plain`
            payload = try VaultSeal.payload(vars: rows.vars, plain: Set(rows.plain))
        } else if let form = draft.form?.form, let rows = form.rows {
            payload = try VaultSeal.payload(vars: draft.vars.filter { v in rows.contains { $0.name == v.key } },
                                            plain: Set(rows.filter(\.plain).map(\.name)))
        } else {
            payload = try VaultSeal.payload(name: draft.name, value: draft.value)
        }
        let seals = try made.sealTo.map {
            Components.Schemas.Seal(machine: .init($0.machine), sealed: try VaultSeal.seal(payload, to: $0.key, secret: number))
        }
        let body = Components.Schemas.SealSecretVersionRequest(seals: seals, secret: .init(draft.name), secretVersion: .init(made.id))
        try await said(missing: "This board can't take secrets from the app yet.") {
            switch try await v1.client.sealSecretVersion(path: .init(workspace_id: ws, secret_id: .init(draft.name), secretVersion_id: made.id),
                                                         body: .json(body)) {
            case .ok: return
            case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
            }
        }
        return made
    }

    private struct Empty: Decodable {}
    private struct Envelope: Decodable { struct E: Decodable { let message: String }; let error: E }

    struct Problem: LocalizedError {
        let message: String
        /// core's status, when it answered
        var status: Int? = nil
        init(_ message: String, status: Int? = nil) {
            self.message = message
            self.status = status
        }
        var errorDescription: String? { message }
    }

    /// A typed call with its refusal as a Problem, as `send` gives one: core's words and status, and `missing` for a
    /// board without the route (405, or a 404 that isn't core's own).
    static func said<T>(missing: String, _ call: () async throws -> T) async throws -> T {
        do { return try await call() } catch let f as BoardV1.Failure {
            if f.status == 405 || (f.status == 404 && (f.code == "http_404" || f.message == "Not Found")) {
                throw Problem(missing, status: f.status)
            }
            throw Problem(f.message, status: f.status)
        }
    }

    /// One call to core with the app's token, core's {"error": {message}} as the error's words; a GET
    /// has no body. `missing`: what a board without the route says.
    static func send<T: Decodable>(_ method: String, _ path: String, _ body: [String: Any]?, api: API,
                                   missing: String = "This board can't take secrets from the app yet.",
                                   wire: Wire = .shared) async throws -> T {
        var req = URLRequest(url: api.baseURL.appending(path: path))
        req.httpMethod = method
        req.setValue("Bearer \(api.token)", forHTTPHeaderField: "Authorization")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.setValue(UUID().uuidString, forHTTPHeaderField: "Idempotency-Key")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await wire.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            let said = (try? JSONDecoder().decode(Envelope.self, from: data))?.error.message
            if status == 405 || (status == 404 && (said == nil || said == "Not Found")) { throw Problem(missing, status: status) }   // no such route
            throw Problem(said ?? "Core answered \(status).", status: status)
        }
        if T.self == Empty.self, data.isEmpty { return Empty() as! T }
        return try JSONDecoder().decode(T.self, from: data.isEmpty ? Data("{}".utf8) : data)
    }
}

/// Handles typed for who else may use a secret (James, 649 [6585]: spaces, commas, whatever's between them):
/// each one an @handle, lowercase, one space between them. The one being typed stays as it is, a lone "@" too,
/// so the @ list can suggest it; a separator after it finishes it.
enum HandleList {
    static let separators: Set<Character> = [" ", ",", ";", "\n", "\t"]

    static func formatted(_ text: String) -> String {
        let raw = text.split(whereSeparator: { separators.contains($0) })
        let ended = text.last.map { separators.contains($0) } ?? true
        var out = raw.map { $0.drop(while: { $0 == "@" }).lowercased() }.filter { !$0.isEmpty }.map { "@" + $0 }
        if !ended, let last = raw.last, last.allSatisfy({ $0 == "@" }) { out.append("@") }
        return out.joined(separator: " ") + (ended && !out.isEmpty ? " " : "")
    }

    /// The handles in it, without their @s.
    static func handles(in text: String) -> [String] {
        text.split(whereSeparator: { separators.contains($0) }).map { $0.drop(while: { $0 == "@" }).lowercased() }.filter { !$0.isEmpty }
    }

    /// What's typed after the @ of the handle being typed, or nil when none is (the text ends with a separator).
    static func typing(_ text: String) -> String? {
        guard let last = text.last, !separators.contains(last) else { return nil }
        let word = text.split(whereSeparator: { separators.contains($0) }).last ?? ""
        return word.hasPrefix("@") ? String(word.dropFirst()) : nil
    }

    /// Handles typed in full as the ids core takes (`mem_12`, VEL-231): each matched to a member's handle, any case;
    /// those nobody here has apart.
    static func ids(for handles: [String], in members: [Member]) -> (ids: [String], nobody: [String]) {
        let by = Dictionary(members.map { ($0.handle.lowercased(), $0.id) }, uniquingKeysWith: { a, _ in a })
        return (handles.compactMap { by[$0].map { "mem_\($0)" } }, handles.filter { by[$0] == nil })
    }
}

/// An open form's field with the cursor (MB-926): a row's name or its value.
enum OpenFocus: Hashable {
    case name(UUID), value(UUID)

    var row: UUID {
        switch self { case .name(let id), .value(let id): id }
    }
}

/// The form: the name, the value in a hidden field, who else may use it, and Store. Nothing here
/// is posted; once it's stored the value is gone from the app too. A sheet on the phone; on the Mac
/// it opens in place, in the panel it was asked from (`secretForm`), so the rest of the app stays free.
struct SecretSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State var draft: SecretDraft
    /// once it's in the vault (a request's card then says so before the channel reloads)
    var onStored: () -> Void = {}
    /// closes it where it was opened in place (the Mac); a sheet dismisses itself
    var close: (() -> Void)? = nil
    /// a reply box's: given the stored item's name once it's in, it posts that name's pointer there (SecretCommands)
    var onPointer: ((String) -> Void)? = nil
    /// a reply box's form kept outside it (KeptSecretForm, the Mac): what's typed goes there too, to come back as it was
    var kept: KeptSecretForm? = nil
    @State var others = ""
    /// who else may use it, picked from the list (chips on the phone); typed handles join them on Store
    @State var picked: [MentionCandidate] = []
    /// typed handles nobody here has, as Store found them: nothing's sent
    @State var noOne: [String] = []
    /// who's here couldn't be loaded (offline): typed handles weren't judged, nothing's sent
    @State var unchecked = false
    @FocusState private var othersFocused: Bool
    #if os(macOS)
    @State private var picker = MentionPicker()
    #endif
    @State private var storing = false
    @State private var problem: String?
    @FocusState private var valueFocused: Bool
    @FocusState private var labelFocused: Bool
    /// the form's field with the cursor (MB-912), by name
    @FocusState private var fieldFocused: String?
    /// an open form's name or value with the cursor (MB-926), by row
    @FocusState private var openFocus: OpenFocus?
    /// Return in the label of a form that signs in: Sign in, without reaching for the button
    @State private var signInGo = 0
    /// Sign in yourself's pane (EXT-156): beside the form on the Mac, over it on the phone, until it's saved or cancelled
    @State private var pane: PaneRequest?
    /// Save the Sign-in's key (form.save_sign_in): Save, as its button would
    @State private var signInSave = 0
    #if os(macOS)
    /// the form's keys (keys.toml's form.*) while it's up (formKey), for events in its own window only (`home`)
    @State private var monitor: Any?
    @State private var home = WorkflowWindow()
    #endif

    private var canStore: Bool {
        if let form = draft.form?.form {
            let fits = draft.rows.map(\.ready) ?? (form.rows != nil ? form.fieldsReady(draft.vars) : form.accepts(draft.value))
            return !storing && fits && form.labelOK(draft.label)
        }
        let filled = draft.rows.map(\.ready) ?? !draft.value.isEmpty
        return !storing && filled && draft.name.wholeMatch(of: /[A-Za-z_][A-Za-z0-9_.\-]*/) != nil
    }

    private var title: String {
        draft.form.map { "Add a \($0.form.title)" } ?? "Add a secret"
    }

    var body: some View {
        #if os(macOS)
        inPlace
        #else
        NavigationStack {
            VStack(spacing: 0) {
                if let pane {                                // Sign in yourself: the page, with the form under it to Save
                    SignInPaneView(request: pane)
                    Divider()
                }
                fields
            }
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { cancel() } }
                ToolbarItem(placement: .confirmationAction) {
                    if storing { MarkLoader() } else {
                        Button(draft.form == nil ? "Store" : "Add") { Task { await store() } }.disabled(!canStore).accessibilityIdentifier("secret-store")
                    }
                }
            }
        }
        #endif
    }

    private var fields: some View {
        Form {
            if let problem {
                Section { Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.needsYou) }
            }
            if let form = draft.form { formFields(form) } else { secretFields }
        }
        .onChange(of: [draft.name, draft.label, draft.value]) { _, _ in kept?.typed = draft }
        .onChange(of: draft.vars) { _, _ in kept?.typed = draft }
        .onChange(of: draft.rows) { _, _ in kept?.typed = draft }
        .onAppear {
            if problem == nil { problem = draft.problem }     // storing it at once didn't work
            if pane == nil { pane = kept?.pane }               // made again beside its sign-in's pane (the Mac)
            guard kept?.signIn == nil else { return }         // back as its sign-in's page opened: the keys stay there
            let fielded = draft.form?.form.rows != nil || draft.rows != nil
            if draft.form?.form.asksLabel == true, !(fielded && !draft.label.isEmpty && draft.form?.form.labelOK(draft.label) == true) {
                labelFocused = true      // a label that came with the command (/browser add work) is done: on to the first field
            } else if let first = draft.form?.form.rows?.first {
                fieldFocused = first.name
            } else if draft.form?.form.signIn == true {
                return                   // Sign in first (an open form's Sign-in page takes the cursor there)
            } else if let first = draft.rows?.rows.first {
                openFocus = first.fixed ? .value(first.id) : .name(first.id)
            } else if draft.value.isEmpty {
                valueFocused = true
            }
        }
    }

    #if os(macOS)
    /// In place, in the panel it was asked from, so nothing else waits on it (James, 12 Oct: rota's sign-in
    /// sheet held the whole app while it was open): its title with Cancel and Add, then the fields. Esc cancels;
    /// Return in the value adds, in a label that signs in starts the sign-in, and in the code sends it.
    private var inPlace: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: draft.form == nil ? "lock.fill" : "person.badge.key").foregroundStyle(Tone.warm)
                Text(title).font(.headline)
                Spacer()
                Button("Cancel") { cancel() }
                    .help("Cancel (Esc)")
                    .accessibilityIdentifier("secret-cancel")
                if storing { MarkLoader().controlSize(.small) } else {
                    Button(draft.form == nil ? "Store" : "Add") { Task { await store() } }
                        .inkButton()
                        .disabled(!canStore)
                        .help("Return in the value")
                        .accessibilityIdentifier("secret-store")
                }
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            Divider()
            fields
                .formStyle(.grouped)
                .scrollContentBackground(.hidden)
                .frame(minHeight: 200, idealHeight: 320, maxHeight: 380)
        }
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Tone.warm.opacity(0.5)))
        .onExitCommand { cancel() }
        .background(WorkflowWindowReader(into: home))
        .onAppear { monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [home] e in
            // only its own window's: a monitor a closed form left behind takes nothing
            guard let w = home.window, w.isVisible, e.window === w else { return e }
            return formKey(e) ? nil : e
        } }
        .onDisappear(perform: stopKeys)
        .accessibilityIdentifier("secret-form")
    }

    /// The form's keys (keys.toml's form.*) that take ⌘ or ⌃, typing in a field too: a local monitor, as the workflow
    /// editor's are. A value's keys act on this form's rows while its cursor is in it; Save while Sign in yourself's page
    /// is open beside it, where the cursor is. True when it took the key.
    private func formKey(_ e: NSEvent) -> Bool {
        guard !e.modifierFlags.intersection([.command, .control]).isEmpty,
              case .act(let id) = Keys.shared.pressed(in: "form", e) else { return false }
        switch id {
        case "form.add_value":
            guard hasCursor, draft.rows?.canAdd == true else { return false }
            addRow()
        case "form.show_value":
            guard let id = openFocus?.row else { return false }
            toggleRow(id)
        case "form.remove_value":
            guard let id = openFocus?.row, draft.rows?.row(id)?.fixed == false else { return false }
            removeRow(id)
        case "form.save_sign_in":
            guard pane != nil else { return false }
            signInSave += 1
        default: return false
        }
        return true
    }

    private func stopKeys() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }
    #endif

    /// whether one of this form's own fields has the cursor (not another panel's form)
    private var hasCursor: Bool { openFocus != nil || fieldFocused != nil || labelFocused || valueFocused }

    private func cancel() {
        draft.value = ""
        draft.vars = [:]
        draft.rows = nil
        showPane(nil)                                  // Sign in yourself's session ends with its pane (EXT-156)
        finish()
    }

    /// Sign in yourself's pane (EXT-156), or none: on the Mac it opens in a panel beside the channel through the panes'
    /// own open (SignInPanes), on the phone over the form (SignInPaneView).
    private func showPane(_ request: PaneRequest?) {
        let was = pane ?? kept?.pane
        guard request != was else { return }
        #if os(macOS)
        if let was { SignInPanes.close(was) }
        if let request { SignInPanes.open(request, beside: draft.channel) }
        #endif
        pane = request
        kept?.pane = request
    }

    /// What a link in the form does first: the iPhone's and iPad's sheet goes, as Cancel, so what it opens isn't behind
    /// it; the Mac's form is in place, beside what opens.
    private var beforeLink: () -> Void {
        #if os(macOS)
        {}
        #else
        cancel
        #endif
    }

    private func finish() {
        if let close { close() } else { dismiss() }
    }

    /// Return in the value: add it, once it would be accepted.
    private func submitValue() {
        if canStore { Task { await store() } }
    }

    /// An extension's form: how to get the value, a label when its item has one, the value, checked.
    /// One that signs in by itself (MB-216) has Sign in first, and pasting a value under it.
    @ViewBuilder private func formFields(_ f: ExtensionForm) -> some View {
        let signs = f.form.signIn == true
        if let help = f.form.help, !help.isEmpty {
            Section {
                Text((try? AttributedString(markdown: help)) ?? AttributedString(help)).font(.callout)
            }
        }
        if signs {
            if f.form.asksLabel {
                Section { labelField } footer: { labelProblem(f) }
            }
            SignInSection(form: f, label: draft.label, go: signInGo, save: signInSave, kept: kept, beforeLink: beforeLink,
                          onPane: { showPane($0) }) { signedIn($0, f) }
        }
        if f.form.isOpen {
            if f.form.asksLabel && !signs { Section { labelField } footer: { labelProblem(f) } }
            openRows(header: signs ? "Or add the values yourself" : "Values")
            Section {} footer: {
                VStack(alignment: .leading, spacing: 4) {
                    if !f.form.asksLabel { labelProblem(f) }      // a fixed item's label came with the command
                    itemFooter(f)
                }
            }
        } else if let rows = f.form.rows {
            if f.form.asksLabel && !signs { Section { labelField } footer: { labelProblem(f) } }
            ForEach(rows) { row in fieldRow(row, rows: rows) }
            Section {} footer: {
                VStack(alignment: .leading, spacing: 4) {
                    if !f.form.asksLabel { labelProblem(f) }      // a fixed item's label came with the command
                    itemFooter(f)
                }
            }
        } else {
        Section {
            if f.form.asksLabel && !signs { labelField }
            SecureField(f.form.placeholder ?? "Value", text: $draft.value)
                .focused($valueFocused)
                .onSubmit(submitValue)
                .accessibilityIdentifier("secret-value")
        } header: {
            if signs { Text("Or paste one") }
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                if !draft.value.isEmpty && !f.form.accepts(draft.value) {
                    Text("That doesn't look like a \(f.form.title)\(f.form.placeholder.map { " (\($0))" } ?? "").")
                        .foregroundStyle(Tone.needsYou)
                }
                if !signs || !f.form.asksLabel { labelProblem(f) }   // a fixed item's label came with the command
                itemFooter(f)
            }
        }
        }
    }

    /// The extension it's for opens its page (MB-660); the item isn't stored yet, so it stays words.
    private func itemFooter(_ f: ExtensionForm) -> some View {
        Text(AttributedString("Stored as \(item(f)) for ") + RefLinks.words(f.ext, Ref.ext(f.ext))
             + AttributedString(", sealed on this device for the machines that may open it. It's never posted, and nobody gets it back, you included."))
            .linksClose(beforeLink)
    }

    /// One field of a form with several (MB-912): its title, the entry (shown as typed when `plain`, else hidden), and its
    /// own words when what's typed doesn't fit. Return goes on to the next field, and on the last adds.
    @ViewBuilder private func fieldRow(_ row: CredentialField, rows: [CredentialField]) -> some View {
        let entry = Binding(get: { draft.vars[row.name] ?? "" }, set: { draft.vars[row.name] = $0 })
        let text = entry.wrappedValue
        let next = rows.firstIndex(of: row).flatMap { $0 + 1 < rows.count ? rows[$0 + 1].name : nil }
        Section {
            Group {
                if row.plain {
                    TextField(row.placeholder ?? row.title, text: entry)
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                } else {
                    SecureField(row.placeholder ?? row.title, text: entry)
                }
            }
            .focused($fieldFocused, equals: row.name)
            .onSubmit { if let next { fieldFocused = next } else { submitValue() } }
            .accessibilityIdentifier("secret-field-\(row.name)")
        } header: {
            Text(row.optional ? "\(row.title) (optional)" : row.title)
        } footer: {
            if !text.isEmpty && !row.fine(text) {
                Text("That doesn't look like a \(row.title)\(row.placeholder.map { " (\($0))" } ?? "").")
                    .foregroundStyle(Tone.needsYou)
            }
        }
    }

    /// An open form's rows (MB-926): each its name, its value (shown as it's typed, or hidden), Shown/Hidden and Remove;
    /// a required one it started with keeps its name. Then + Add a value. All from the keys: Tab goes name, value, next row;
    /// Return the same, and in the last value adds the form; on the Mac keys.toml's form.* (⌥⌘A adds a value, ⇧⌘. shows or
    /// hides the one with the cursor, ⇧⌘⌫ removes it: formKey).
    @ViewBuilder private func openRows(header: String) -> some View {
        let rows = draft.rows ?? OpenRows()
        ForEach(Array(rows.rows.enumerated()), id: \.element.id) { i, row in
            openRow(row, at: i, in: rows, header: i == 0 ? header : nil)
        }
        Section {
            Button(action: addRow) { Label("Add a value", systemImage: "plus") }
                .buttonStyle(.borderless)
                .disabled(!rows.canAdd)
                .help(rows.canAdd ? formHint("Add a value", "form.add_value") : "\(OpenRows.most) values at most")
                .accessibilityIdentifier("secret-add-value")
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                Text("Agents use each value by its name. A hidden one is never shown to them or in their answers.")
                #if os(macOS)
                if let keys = Self.rowKeys { Text(keys).foregroundStyle(.tertiary) }
                #endif
            }
        }
    }

    @ViewBuilder private func openRow(_ row: OpenRow, at i: Int, in rows: OpenRows, header: String?) -> some View {
        let name = Binding(get: { draft.rows?.row(row.id)?.name ?? "" }, set: { draft.rows?.rename(row.id, $0) })
        let value = Binding(get: { draft.rows?.row(row.id)?.value ?? "" }, set: { draft.rows?.set(row.id, value: $0) })
        let placeholder = row.title ?? "Value"
        Section {
            HStack(spacing: 8) {
                if row.fixed {                               // asked for by name: it stays
                    Text(row.name).font(.mono(.body)).accessibilityIdentifier("secret-row-name-\(i)")
                    if let title = row.title { Text(title).foregroundStyle(.secondary).lineLimit(1) }
                } else {
                    TextField("Name", text: name, prompt: Text("NAME, like EMAIL"))
                        .labelsHidden()                     // the Mac's form would draw its label left of the name
                        .font(.mono(.body))
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.characters)
                        #endif
                        .focused($openFocus, equals: .name(row.id))
                        .onSubmit { openFocus = .value(row.id) }
                        .accessibilityIdentifier("secret-row-name-\(i)")
                }
                Spacer(minLength: 4)
                Button { toggleRow(row.id) } label: {
                    Label(row.plain ? "Shown" : "Hidden", systemImage: row.plain ? "eye" : "eye.slash")
                        .font(.callout)
                }
                .buttonStyle(.borderless)
                .foregroundStyle(row.plain ? Tone.warm : .secondary)
                .help(formHint(row.plain ? "Shown as it's typed, and agents may see it" : "Hidden: agents use it but never see it",
                                       "form.show_value"))
                .accessibilityIdentifier("secret-row-shown-\(i)")
                if !row.fixed {
                    Button { removeRow(row.id) } label: { Image(systemName: "minus.circle") }
                        .buttonStyle(.borderless)
                        .foregroundStyle(.secondary)
                        .help(formHint("Remove it", "form.remove_value"))
                        .accessibilityLabel(row.name.isEmpty ? "Remove this value" : "Remove \(row.name)")
                        .accessibilityIdentifier("secret-row-remove-\(i)")
                }
            }
            .alignmentGuide(.listRowSeparatorLeading) { d in d[.leading] }   // the line under it spans the row, not from Shown
            Group {
                if row.plain {
                    TextField(placeholder, text: value)
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                } else {
                    SecureField(placeholder, text: value)
                }
            }
            .focused($openFocus, equals: .value(row.id))
            .onSubmit { returnInValue(row.id) }
            .accessibilityIdentifier("secret-row-value-\(i)")
        } header: {
            if let header { Text(header) }
        } footer: {
            if let trouble = rows.problem(row) { Text(trouble).foregroundStyle(Tone.needsYou) }
            else if row.optional { Text("Optional: left out when it's empty.") }
        }
    }

    /// The values' keys as they're bound now (keys.toml's form.*, yours over them), each left out with none:
    /// "⌥⌘A adds a value · ⇧⌘. shows or hides one · ⇧⌘⌫ removes it"; nil with none at all.
    static var rowKeys: String? {
        let parts = [("form.add_value", "adds a value"), ("form.show_value", "shows or hides one"), ("form.remove_value", "removes it")]
            .compactMap { id, what in Keys.shared.label(id).isEmpty ? nil : "\(Keys.shared.label(id)) \(what)" }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// + Add a value: a new hidden row at the end, its name with the cursor.
    private func addRow() {
        guard let id = draft.rows?.add() else { return }
        Task { @MainActor in openFocus = .name(id) }            // once it's drawn
    }

    /// Shown or hidden; the cursor stays in its value, which is drawn again as the other kind of field.
    private func toggleRow(_ id: UUID) {
        let had = openFocus
        draft.rows?.toggle(id)
        if had?.row == id { Task { @MainActor in openFocus = .value(id) } }
    }

    /// Gone (not a required one), the cursor on to the row after it, else the one before.
    private func removeRow(_ id: UUID) {
        guard let rows = draft.rows, let i = rows.rows.firstIndex(where: { $0.id == id }) else { return }
        guard draft.rows?.remove(id) == true else { return }
        let left = draft.rows?.rows ?? []
        let next = i < left.count ? left[i] : left.last
        openFocus = next.map { $0.fixed ? .value($0.id) : .name($0.id) }
    }

    /// Return in a value: on to the next row (its value when it's a required one), and in the last, add the form.
    private func returnInValue(_ id: UUID) {
        let rows = draft.rows?.rows ?? []
        guard let i = rows.firstIndex(where: { $0.id == id }) else { return }
        if i + 1 < rows.count {
            let next = rows[i + 1]
            openFocus = next.fixed ? .value(next.id) : .name(next.id)
        } else {
            submitValue()
        }
    }

    private var labelField: some View {
        TextField("Label, like work", text: $draft.label)
            .autocorrectionDisabled()
            #if os(iOS)
            .textInputAutocapitalization(.never)
            #endif
            .onChange(of: draft.label) { _, now in if now != now.lowercased() { draft.label = now.lowercased() } }
            .focused($labelFocused)
            .onSubmit {                                  // a form that signs in: Sign in; else on to the value
                if draft.form?.form.signIn == true, CredentialForm.validLabel(draft.label) { signInGo += 1
                } else if let first = draft.form?.form.rows?.first { fieldFocused = first.name
                } else if let first = draft.rows?.rows.first { openFocus = first.fixed ? .value(first.id) : .name(first.id)
                } else { valueFocused = true }
            }
            .accessibilityIdentifier("credential-label")
    }

    @ViewBuilder private func labelProblem(_ f: ExtensionForm) -> some View {
        if !draft.label.isEmpty && !f.form.labelOK(draft.label) {
            Text(f.form.labelRule).foregroundStyle(Tone.needsYou)
        }
    }

    /// The vault item the form stores, with the label typed so far.
    private func item(_ f: ExtensionForm) -> String {
        draft.label.isEmpty ? f.form.item : f.form.name(label: draft.label)
    }

    private func signedIn(_ s: ExtensionSignIn.State, _ f: ExtensionForm) {
        showPane(nil)
        draft.value = ""
        model.notice = "Signed in: \(s.item ?? item(f))\(s.version.map { " v\($0)" } ?? "") is in the vault"
            + (s.note.map { ". \($0)" } ?? "")                 // what the extension says of it (EXT-156)
        onStored()
        finish()
    }

    /// A secret by name, and who else may use it.
    @ViewBuilder private var secretFields: some View {
        Section {
            TextField("Name", text: $draft.name)
                .font(.mono(.body))
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.characters)
                #endif
                .accessibilityIdentifier("secret-name")
            SecureField("Value", text: $draft.value)
                .focused($valueFocused)
                .onSubmit(submitValue)
                .accessibilityIdentifier("secret-value")
        } footer: {
            Text("Sealed on this device for the machines that may open it. It's never posted, and nobody gets the value back, you included.")
        }
        Section {
            #if os(iOS)
            if !picked.isEmpty { FlowRow { ForEach(picked) { accessChip($0) } } }
            #endif
            TextField("Type a name", text: $others)
                .focused($othersFocused)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #else
                .mentionKeys(picker, text: $others) { picker.suggestions(for: others, members: model.members, me: model.me?.id) }
                #endif
                // each one an @handle, one space between them, whatever was typed between (James, 649 [6585])
                .onChange(of: others) { _, now in
                    let tidy = HandleList.formatted(now)
                    if tidy != now { others = tidy }
                    noOne = []
                    unchecked = false
                }
                .accessibilityIdentifier("secret-access")
            #if os(macOS)
            if HandleList.typing(others) != nil {       // who's on the board, as for an @ in a reply
                MentionSuggestions(picker: picker, text: $others)
            }
            #else
            if HandleList.typing(others) != nil || (othersFocused && others.isEmpty) {   // the list as soon as it's tapped
                MentionSuggestions(text: .constant(others.isEmpty ? "@" : others), onPick: pick, picked: Set(picked.map(\.id)))
            }
            #endif
        } header: {
            Text("Who else may use it")
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                if !noOne.isEmpty {
                    Text("No one here is \(noOne.map { "@" + $0 }.joined(separator: ", "))").foregroundStyle(Tone.needsYou)
                        .accessibilityIdentifier("secret-access-no-one")
                }
                if unchecked {
                    HStack {
                        Text("Couldn't check who's here.").foregroundStyle(Tone.needsYou)
                        Button("Retry") { Task { await store() } }.accessibilityIdentifier("secret-access-retry")
                    }
                }
                Text("Agents use it by name: save_secret or use_secret.")
            }
        }
    }

    #if os(iOS)
    /// One picked: `@handle ×`, a tap anywhere on it (44 pt) takes it off.
    private func accessChip(_ c: MentionCandidate) -> some View {
        Button { picked.removeAll { $0.id == c.id } } label: {
            HStack(spacing: 4) {
                Text("@\(c.typed)")
                Image(systemName: "xmark").font(.caption2.weight(.bold)).foregroundStyle(.secondary)
            }
            .font(.subheadline)
            .padding(.horizontal, 10).padding(.vertical, 5)
            .background(.tint.opacity(0.14), in: Capsule())
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(c.typed), remove")
        .accessibilityIdentifier("secret-access-\(c.handle)")
    }

    /// A tap in the list: theirs, and what was typed to find them goes.
    private func pick(_ c: MentionCandidate) {
        picked.append(c)
        others = others.split(separator: " ").dropLast().map { $0 + " " }.joined()
    }
    #endif

    private func store() async {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        storing = true
        problem = nil
        defer { storing = false }
        var d = draft
        if let form = d.form?.form { d.name = form.name(label: d.label) }
        let handles = HandleList.handles(in: others)
        var members = model.members
        if !handles.isEmpty, members.isEmpty {          // not loaded yet: load them, never "No one here" on a guess
            members = (try? await api.members()) ?? []
        }
        unchecked = !handles.isEmpty && members.isEmpty
        guard !unchecked else { return }
        let typed = HandleList.ids(for: handles, in: members)
        noOne = typed.nobody
        guard noOne.isEmpty else { return }
        var seen = Set<String>()
        d.access = (picked.map { "mem_\($0.id)" } + typed.ids).filter { seen.insert($0).inserted }
        do {
            let made = try await VaultWrite.store(d, api: api, ws: ws)
            draft.value = ""
            draft.vars = [:]
            draft.rows = nil
            model.notice = "Stored \(made.item ?? d.name)\(made.version.map { " v\($0)" } ?? "") in the vault"
            onStored()
            if d.form == nil, let onPointer { onPointer(made.item ?? d.name) }
            finish()
        } catch {
            problem = LoadFailure(error).message
        }
    }
}

/// Sign in, on the sheet of an extension's form that signs the person in itself (MB-216): the
/// machine's node starts it, the link it gives opens here (or copy it to any device), the code that
/// page shows goes back, and the node stores the value. Core is asked each second until it's done.
/// A button's help with its key (keys.toml's form.*) on the Mac, which takes them; the iPad's keyboard doesn't.
private func formHint(_ what: String, _ id: String) -> String {
    #if os(macOS)
    return Keys.shared.hint(what, id)
    #else
    return what
    #endif
}

struct SignInSection: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let form: ExtensionForm
    let label: String
    /// bumped by Return in the form's label: starts the sign-in as the button would
    var go = 0
    /// bumped by Save the Sign-in's key (form.save_sign_in, the Mac): Save, as its button would
    var save = 0
    /// the reply box's form it's in, kept outside it (the Mac): made again, it carries on with the same sign-in from there
    let kept: KeptSecretForm?
    /// what a link in it does first (its form's: the iPhone's sheet goes)
    var beforeLink: () -> Void = {}
    /// Sign in yourself's pane to show beside the form, once its sign-in answers with one; nil once it's over (EXT-156)
    var onPane: (PaneRequest?) -> Void = { _ in }
    var onDone: (ExtensionSignIn.State) -> Void
    @State private var now: ExtensionSignIn.State?
    @State private var code = ""
    @State private var busy = false
    @State private var problem: String?
    @State private var opened: String?
    @State private var finishing = false          // its page is in the sign-in window, or it's finishing (MB-820)
    /// an open form's Sign-in page (EXT-156): where Sign in yourself starts
    @State private var start = ""
    @FocusState private var codeFocused: Bool
    @FocusState private var startFocused: Bool
    @Environment(\.webAuthenticationSession) private var webSession

    /// `now`: a sign-in already under way (the Mac's renders start from one).
    init(form: ExtensionForm, label: String, go: Int = 0, save: Int = 0, now: ExtensionSignIn.State? = nil, kept: KeptSecretForm? = nil,
         beforeLink: @escaping () -> Void = {}, onPane: @escaping (PaneRequest?) -> Void = { _ in },
         onDone: @escaping (ExtensionSignIn.State) -> Void) {
        self.form = form
        self.label = label
        self.go = go
        self.save = save
        self.kept = kept
        self.beforeLink = beforeLink
        self.onPane = onPane
        self.onDone = onDone
        _now = State(initialValue: kept?.signIn ?? now)
        _opened = State(initialValue: kept?.opened)
        _code = State(initialValue: kept?.code ?? "")
        _start = State(initialValue: kept?.start ?? "")
    }

    private var labelOK: Bool { form.form.labelOK(label) }
    /// where Sign in yourself's pane opens: a panel beside the form on the Mac, over it on the phone
    #if os(macOS)
    private static let paneSide = "beside"
    #else
    private static let paneSide = "above"
    #endif
    /// Sign in yourself (EXT-156): an open form that signs in starts in the extension's own pane, at the page typed
    private var yourself: Bool { form.form.isOpen }
    /// Sign in yourself starts at an https link, and can't without one (EXT-164)
    private var startOK: Bool { !yourself || ExtensionSignIn.start(start) != nil }
    /// the extension by its own name ("GitHub"), as its manifest has it
    private var site: String { model.extensions?.first { $0.id == form.ext }?.name ?? form.ext.capitalized }

    var body: some View {
        Section {
            switch now?.state {
            case "starting":
                Label { Text(yourself ? "Opening a browser on \(MachineNames.shared.name(form.machine))…"
                             : "Asking \(MachineNames.shared.name(form.machine)) for a sign-in link…") } icon: { MarkLoader().controlSize(.small) }
            case "code" where now?.pane != nil:          // Sign in yourself: in the pane, then Save (EXT-156)
                #if os(macOS)
                Label("Sign in on the page beside this form", systemImage: "rectangle.righthalf.inset.filled")
                #else
                Label("Sign in on the page above", systemImage: "rectangle.tophalf.inset.filled")
                #endif
                Button { Task { await send(ExtensionSignIn.save) } } label: {
                    if busy { MarkLoader().controlSize(.small) } else { Label("Save", systemImage: "checkmark") }
                }
                .inkButton()
                .disabled(busy)
                .help(formHint("Save the signed-in session as this login", "form.save_sign_in"))
                .accessibilityIdentifier("sign-in-save")
            case "code":
                if let url = now?.url.flatMap(URL.init(string:)) {
                    Button { openPage(url) } label: { Label("Open the sign-in page", systemImage: "safari") }
                        .accessibilityIdentifier("sign-in-open")
                }
                SecureField("Code from the page", text: $code)
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .focused($codeFocused)
                    .onSubmit { Task { await send() } }
                    .accessibilityIdentifier("sign-in-code")
                Button { Task { await send() } } label: {
                    if busy { MarkLoader().controlSize(.small) } else { Text("Send the code") }
                }
                .disabled(busy || code.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("sign-in-send")
            case "waiting":                             // the code to enter on the page, and nothing to send back (EXT-69)
                if let url = now?.url.flatMap(URL.init(string:)) {
                    Button { openPage(url) } label: { Label("Open the sign-in page", systemImage: "safari") }
                        .accessibilityIdentifier("sign-in-open")
                }
                if let shown = now?.code { SignInCode(code: shown) }
                if finishing {
                    Label { Text("Signing in to \(site)…") } icon: { MarkLoader().controlSize(.small) }
                } else {
                    Label { Text("Waiting for \(site)'s page…") } icon: { MarkLoader().controlSize(.small) }
                }
            case "storing", "done":
                Label { Text("\(MachineNames.shared.name(form.machine)) is storing it in the vault…") } icon: { MarkLoader().controlSize(.small) }
            default:                                    // not started, or failed
                if yourself {
                    TextField("Sign-in page, https://…", text: $start)
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        .keyboardType(.URL)
                        #endif
                        .focused($startFocused)
                        .onSubmit { if startOK && labelOK && !busy { Task { await begin() } } }
                        .onChange(of: start) { _, typed in kept?.start = typed }
                        .accessibilityIdentifier("sign-in-page")
                }
                Button { Task { await begin() } } label: {
                    Label(yourself ? (now == nil ? "Sign in yourself" : "Start again") : (now == nil ? "Sign in" : "Start again"),
                          systemImage: "person.badge.key")
                }
                .disabled(busy || !labelOK || !startOK)
                .accessibilityIdentifier("sign-in-start")
            }
        } header: {
            Text(yourself ? "Sign in yourself" : "Sign in")
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                if let trouble = problem ?? (now?.state == "failed" ? now?.error ?? "The sign-in didn't finish." : nil) {
                    Text(trouble).foregroundStyle(Tone.needsYou)
                }
                if yourself && !start.isEmpty && !startOK {
                    Text("The sign-in page is an https:// link.").foregroundStyle(Tone.needsYou)
                }
                if now?.state == "code" && now?.pane != nil {
                    Text(now?.prompt ?? "Sign in there, codes and emailed links too, then Save.")
                } else if now?.state == "code" {
                    Text(now?.prompt ?? "Sign in on the page that opened, then paste the code it shows.")
                } else if now?.state == "waiting" {
                    Text(now?.prompt ?? "Enter this code on the page that opened. The form finishes by itself once you're signed in there.")
                } else if (now == nil || now?.state == "failed") && yourself {
                    Text(RefLinks.words(form.ext, Ref.ext(form.ext)) + AttributedString(" on ") + RefLinks.words(MachineNames.shared.name(form.machine), Ref.machine(form.machine))
                         + AttributedString(" opens that page in a browser of its own, \(Self.paneSide) this form, with Control. Sign in there, then Save: the signed-in session is kept as this login, and nobody sees it, you included."))
                        .linksClose(beforeLink)
                } else if now == nil || now?.state == "failed" {
                    // the extension and its machine open their pages (MB-660)
                    Text(RefLinks.words(form.ext, Ref.ext(form.ext)) + AttributedString(" on ") + RefLinks.words(MachineNames.shared.name(form.machine), Ref.machine(form.machine))
                         + AttributedString(" opens a page where you sign in, on this device or any other, and you paste the code it shows here. It goes into the vault without anyone seeing it, you included."))
                        .linksClose(beforeLink)
                }
            }
        }
        .task(id: now?.id) { await follow() }
        .onChange(of: go) { _, _ in
            guard (now == nil || now?.state == "failed") && !busy && labelOK else { return }
            if yourself && start.isEmpty { startFocused = true } else if startOK { Task { await begin() } }   // Return in the label
        }
        .onChange(of: save) { _, _ in
            guard now?.inPane == true, !busy else { return }
            Task { await send(ExtensionSignIn.save) }
        }
        .onChange(of: now?.state) { _, state in
            if state == "code" && now?.pane == nil { codeFocused = true }    // back from the page: paste, Return
        }
        .onChange(of: code) { _, typed in kept?.code = typed }
        .onAppear {
            if yourself && now == nil && labelOK { startFocused = true }      // the label came with the command: on to the page
        }
    }

    private func begin() async {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        busy = true
        problem = nil
        defer { busy = false }
        let page = yourself ? ExtensionSignIn.start(start) : nil
        do { show(try await ExtensionSignIn.start(form, label: label, start: page, api: api, ws: ws)) } catch { problem = LoadFailure(error).message }
    }

    /// Save in Sign in yourself's pane: the code "save" (EXT-156 §3), the existing code path.
    private func send(_ given: String) async {
        guard !busy, let id = now?.id, let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        busy = true
        problem = nil
        defer { busy = false }
        do { show(try await ExtensionSignIn.code(given, for: id, api: api, ws: ws)) } catch { problem = LoadFailure(error).message }
    }

    private func send() async {
        let typed = code.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !typed.isEmpty, !busy, let id = now?.id, let api = model.api,
              let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        busy = true
        problem = nil
        defer { busy = false }
        do {
            let s = try await ExtensionSignIn.code(typed, for: id, api: api, ws: ws)
            code = ""
            show(s)
        } catch {
            problem = LoadFailure(error).message
        }
    }

    /// Core's state for this sign-in each second, until it's done or failed (or the sheet closes).
    private func follow() async {
        guard let id = now?.id, now?.finished == false, let api = model.api,
              let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        var misses = 0
        while !Task.isCancelled, now?.id == id, now?.finished == false {
            try? await Task.sleep(for: .seconds(1))
            guard !Task.isCancelled else { return }
            do {
                show(try await ExtensionSignIn.state(id, api: api, ws: ws))
                misses = 0
            } catch {
                misses += 1
                if misses >= 10 { problem = LoadFailure(error).message; return }
            }
        }
    }

    /// The link opens once, when it first arrives; once the value is stored, the page it opened goes too
    /// (`signInDone`; James, Rota channel 8028). Kept first: on the Mac the page's panel re-places the channel's, and this form
    /// is made again from `kept`.
    private func show(_ s: ExtensionSignIn.State) {
        now = s
        kept?.signIn = s
        if s.inPane, let request = ExtensionSignIn.paneRequest(s, form: form), opened != "pane:" + s.id {
            opened = "pane:" + s.id                      // Sign in yourself: its pane, once (EXT-156)
            kept?.opened = opened
            onPane(request)
        } else if s.state == "code" || s.state == "waiting", let link = s.url, opened != link, let url = URL(string: link) {
            opened = link
            kept?.opened = link
            openPage(url)
        }
        if s.state == "failed", opened?.hasPrefix("pane:") == true {   // its pane goes with it; Start again opens another
            opened = nil
            kept?.opened = nil
            onPane(nil)
        }
        if s.state == "done", opened?.hasPrefix("pane:") == true {
            opened = nil
            kept?.opened = nil
            onPane(nil)
        }
        if s.state == "done" {
            if let link = opened {
                opened = nil
                kept?.opened = nil
                NotificationCenter.default.post(name: .signInDone, object: URL(string: link)?.absoluteString ?? link)
            }
            onDone(s)
        }
    }

    /// The sign-in's page, named for the extension it's for (SignInPages). One that comes back to core's /oauth/callback
    /// opens in the system's sign-in window instead, and is finished here as you (SignInWindow, MB-820).
    private func openPage(_ url: URL) {
        if SignInWindow.isSignIn(url, board: model.api?.baseURL) {
            Task { await signInWindow(url) }
            return
        }
        SignInPages.opened(url, by: form.ext)
        openURL(url)
    }

    private func signInWindow(_ url: URL) async {
        guard !finishing else { return }
        finishing = true
        problem = nil
        defer { finishing = false }
        do {
            if let s = try await SignInWindow.run(url, session: webSession, model: model) { show(s) }   // closed: as it was
        } catch is SignInWindow.NotYours {
            problem = SignInWindow.cantOpen                                    // not yours, or not waiting (MB-832)
        } catch let refused as SignInWindow.Refused {
            problem = "\(site) didn't sign you in: \(refused.words)"          // the provider's words, or the callback's
        } catch {
            problem = LoadFailure(error).message                               // core's: whose it is, used or expired
        }
    }
}

/// A sign-in's code to enter on its page (EXT-69; James, channel 17421 [19057]: "the code to enter is very easy to miss - and
/// also cannot be copied"): large, monospaced and selectable, with Copy.
struct SignInCode: View {
    let code: String
    @State private var copied = false

    var body: some View {
        HStack(spacing: 12) {
            Text(code)
                .font(.mono(.title).weight(.semibold))
                .textSelection(.enabled)
                .accessibilityIdentifier("sign-in-code-shown")
            Spacer(minLength: 8)
            Button {
                Self.copy(code)
                copied = true
            } label: {
                Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
            }
            .accessibilityIdentifier("sign-in-copy")
        }
        .padding(.vertical, 4)
    }

    /// Kept out of clipboard histories and Handoff, as a revealed secret is (SecretCopy).
    static func copy(_ code: String) { SecretCopy.copy(code) }
}

/// The pages sign-ins opened, by link, and the extension each is for: the Mac's page panel showing one is
/// named for it ("Rota"), not for the sign-in site's host (James, Rota channel 8028 [8035]).
@MainActor
enum SignInPages {
    private static var names: [String: String] = [:]

    static func opened(_ url: URL, by ext: String) { names[url.absoluteString] = ext.capitalized }

    /// The extension's name for a page opened with this link; nil for any other page.
    static func title(for link: String?) -> String? { link.flatMap { names[$0] } }
}

extension Notification.Name {
    /// A sign-in's value is stored: the page its link opened (a panel, a tile, Safari over the app) closes.
    /// The object is the link, as the page was opened with it.
    static let signInDone = Notification.Name("mb.signInDone")
    /// Sign in yourself's pane (EXT-156), on the Mac: opens beside the channel (object: SignInPanes.Open), and closes once
    /// it's saved or cancelled (object: its PaneRequest), which ends its session on the machine.
    static let signInPane = Notification.Name("mb.signInPane")
    static let signInPaneDone = Notification.Name("mb.signInPaneDone")
}

/// Sign in yourself's pane on the Mac (EXT-156): the form asks, the panels open it as they open any extension's pane
/// beside a channel (Panels.openPane), on the form's machine.
enum SignInPanes {
    struct Open {
        let request: PaneRequest
        /// the channel whose form it's for; nil: where there's room
        let channel: Int?
    }

    static func open(_ request: PaneRequest, beside channel: Int?) {
        NotificationCenter.default.post(name: .signInPane, object: Open(request: request, channel: channel))
    }

    static func close(_ request: PaneRequest) {
        NotificationCenter.default.post(name: .signInPaneDone, object: request)
    }
}

#if os(iOS)
/// Sign in yourself's pane on the phone and iPad (EXT-156): over the form, which stays under it for Save, opened through the
/// hub as a link's pane is (LinkPaneSheet), and closed with the form, which ends its session on the machine.
struct SignInPaneView: View {
    @Environment(AppModel.self) private var model
    let request: PaneRequest
    @State private var slot = UUID()
    @State private var trouble: String?

    var body: some View {
        Group {
            if let pane = model.paneHub?.session(slot) {
                PaneView(pane: pane, connected: model.paneHub?.connected ?? false)
            } else if let trouble {
                Label(trouble, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.needsYou).padding()
            } else {
                MarkLoader()
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: 340)
        .task(id: request) {
            guard let hub = model.paneHub else { trouble = "Sign in to your board in this app first."; return }
            do { try await hub.open(request, in: slot) } catch is CancellationError {} catch { trouble = LoadFailure(error).message }
        }
        .onDisappear { model.paneHub?.close(slot) }
        .accessibilityIdentifier("sign-in-pane")
    }
}
#endif

/// An agent's form (ask_secret, MB-67/68; MB-935): its title, why, and Continue, which opens it (AskedForm) and stores it
/// as the answer to this request. Core then gives the agent access and replies to wake it. Once stored, the card says who
/// added it, and whoever did can Change it: a new version, its fields empty.
struct SecretRequestCard: View {
    @Environment(AppModel.self) private var model
    let message: Message
    let request: SecretRequest
    /// its form, open
    @State private var form: AskedDraft?

    var body: some View {
        let open = Self.isOpen(request, message, model)
        VStack(alignment: .leading, spacing: 8) {
            VStack(alignment: .leading, spacing: 6) {
                Label(open ? "Form" : "Form · filled in", systemImage: open ? "rectangle.and.pencil.and.ellipsis" : "checkmark.seal.fill")
                    .font(.caption.weight(.semibold)).foregroundStyle(open ? Tone.warm : Tone.done)
                if open {
                    Text(request.shown).font(.headline).textSelection(.enabled)
                    if !request.why.isEmpty {
                        Text(request.why).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    Text(model.me?.isAgent == false ? PeopleLinks.linked(request.sealedLine, [("@\(request.by)", request.by)])
                         : "Waiting for a person to fill it in")        // people store secrets; agents ask
                        .font(.caption).foregroundStyle(.secondary)
                    if model.me?.isAgent == false { button("Continue").inkButton() }
                } else {                                    // stored: the vault, at it (MB-660)
                    RefLink(Ref.secret(request.name)) { Text(request.shown).font(.headline) }
                        .help("Open \(request.name) in the vault")
                    Text(PeopleLinks.linked("In the vault for \(request.several ? "its extension" : "@\(request.by)")\(storer.map { ", added by \($0)" } ?? "").",
                                            [("@\(request.by)", request.by)] + (storerHandle.map { [(storer ?? "", $0)] } ?? [])))
                        .font(.caption).foregroundStyle(.secondary)
                    if storer == "you" { button("Change").buttonStyle(.bordered) }      // core takes a version from its list only
                }
            }
            .padding(10)
            .frame(maxWidth: 520, alignment: .leading)
            .statusCard(open ? Tone.warm : Tone.done, quiet: !open)
        }
        .sheet(item: $form) { AskedForm(typed: $0, request: request) { form = nil } }
    }

    private func button(_ label: String) -> some View {
        Button(label, action: show)
            .controlSize(.large)
            .frame(maxWidth: .infinity, alignment: .trailing)
            .accessibilityLabel("\(label): \(request.shown)")
            .accessibilityIdentifier("secret-request-\(label.lowercased())")
    }

    private func show() {
        guard model.me?.isAgent == false else { return }
        let kept = model.askedForms[message.id] ?? AskedDraft(Self.draft(for: request, post: message.id, channel: message.channelId))
        if !Self.isOpen(request, message, model) { kept.change() }
        model.askedForms[message.id] = kept
        form = kept
    }

    /// Still to fill in: not stored, here or by core's word.
    static func isOpen(_ request: SecretRequest, _ message: Message, _ model: AppModel) -> Bool {
        request.isOpen && model.askedForms[message.id]?.stored != true
    }

    /// Who stored it: you, or the handle core says.
    private var storer: String? {
        guard let by = request.storedBy else { return model.askedForms[message.id]?.stored == true ? "you" : nil }
        return by == model.me?.handle ? "you" : "@" + by
    }

    /// whose profile "stored by @…" opens: not yours
    private var storerHandle: String? {
        guard let by = request.storedBy, by != model.me?.handle else { return nil }
        return by
    }

    /// What its form starts as: the name asked for, and an ask with `fields` has those rows (MB-926).
    static func draft(for request: SecretRequest, post: Int, channel: Int) -> SecretDraft {
        var d = SecretDraft(name: request.name, request: post)
        d.channel = channel
        if let fields = request.fields, !fields.isEmpty { d.rows = OpenRows(starting: fields) }
        return d
    }
}

extension View {
    /// The reply box's side of /secrets and an extension's `/rota add`: once the name's typed, the box
    /// empties and the form opens; a value typed with it (pasted whole) is sealed and stored at once, never
    /// posted. Once a secret's in, `post` sends `/secrets add NAME pointman://secret/NAME` from the box. `kept`: the open
    /// form kept outside the box (the Mac), which it's made again from.
    func secretCommands(_ text: Binding<String>, draft: Binding<SecretDraft?>, channel: Int?, kept: KeptSecretForm? = nil,
                        post: @escaping (String) -> Void) -> some View {
        modifier(SecretCommands(text: text, draft: draft, channel: channel, kept: kept, post: post))
    }
}

private struct SecretCommands: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var text: String
    @Binding var draft: SecretDraft?
    let channel: Int?
    let kept: KeptSecretForm?
    let post: (String) -> Void

    func body(content: Content) -> some View {
        content
            .onChange(of: text) { _, now in
                if let found = SecretCommand.ready(now) {
                    text = ""
                    draft = SecretDraft(name: found.name, value: found.value ?? "")
                } else if let form = ExtensionForms.ready(now, forms: model.extensionForms, commands: model.boardCommands) {
                    text = ""
                    draft = SecretDraft(form: form)
                    if let label = ExtensionForms.label(now, commands: model.boardCommands) { draft?.label = label }
                    draft?.channel = channel
                }
            }
            .onChange(of: draft?.id) { _, _ in
                if let d = draft, !d.needsForm {               // the value came with it: no form
                    draft = nil
                    store(d)
                }
            }
            .modifier(SecretFormPlace(draft: Binding(get: { draft?.needsForm == true ? draft : nil }, set: { draft = $0 }),
                                      above: true, onStored: {}, onPointer: pointer, kept: kept))
    }

    /// Once a secret's in, by either way: `/secrets add NAME pointman://secret/NAME` from the box, never the bare
    /// name (James, channel 10399 [15374]: the form's way posted "ELEVENLABS_API_KEY" and no chip).
    private func pointer(_ name: String) { post(SecretPointers.command(name)) }

    /// Sealed and stored at once; if that fails, the form opens with it and why.
    private func store(_ d: SecretDraft) {
        model.notice = "Storing \(d.name) in the vault…"
        Task {
            do {
                guard let api = model.api, let ws = try await model.workspaceID(BoardV1(api)) else { return }
                let made = try await SecretCompose.store(d, api: api, ws: ws)
                model.notice = "Stored \(made.item ?? d.name)\(made.version.map { " v\($0)" } ?? "") in the vault"
                pointer(made.item ?? d.name)
            } catch {
                var again = d
                again.problem = LoadFailure(error).message
                draft = again
            }
        }
    }
}

/// A reply box's `/secrets add NAME value`: the value sealed on this device to each machine core names and
/// stored, as the form stores it, with no channel (the box posts the pointer there itself, so core announces
/// nothing). Only sealed copies leave the device.
enum SecretCompose {
    static func store(_ draft: SecretDraft, api: API, ws: String, wire: Wire = .shared) async throws -> VaultWrite.Made {
        var d = draft
        d.channel = nil
        return try await VaultWrite.store(d, api: api, ws: ws, wire: wire)
    }
}

extension View {
    /// Where a secret's form opens. On the Mac, in place in the same panel, under this view (`above`: over
    /// it, as for the reply box), so the rest of the app stays free while it's open (James, 12 Oct: rota's
    /// sign-in sheet held the whole window); on the phone, a sheet.
    func secretForm(_ draft: Binding<SecretDraft?>, above: Bool = false, onStored: @escaping () -> Void = {}) -> some View {
        modifier(SecretFormPlace(draft: draft, above: above, onStored: onStored))
    }
}

private struct SecretFormPlace: ViewModifier {
    @Binding var draft: SecretDraft?
    let above: Bool
    let onStored: () -> Void
    /// a reply box's (SecretCommands): given the stored item's name, posts its pointer
    var onPointer: ((String) -> Void)? = nil
    /// a reply box's form kept outside it (the Mac): the form's made again as it was
    var kept: KeptSecretForm? = nil

    func body(content: Content) -> some View {
        #if os(macOS)
        VStack(alignment: .leading, spacing: 8) {
            if above { form }
            content
            if !above { form }
        }
        .animation(.easeOut(duration: 0.15), value: draft?.id)
        #else
        content.sheet(item: $draft) { d in SecretSheet(draft: d, onStored: onStored, onPointer: onPointer) }
        #endif
    }

    #if os(macOS)
    @ViewBuilder private var form: some View {
        if let d = draft {
            let kept = kept?.draft.id == d.id ? kept : nil
            SecretSheet(draft: kept?.typed ?? d, onStored: onStored, close: { draft = nil }, onPointer: onPointer, kept: kept)
                .id(d.id)
                .padding(.horizontal, above ? 16 : 0)
                .transition(.move(edge: above ? .bottom : .top).combined(with: .opacity))
        }
    }
    #endif
}

extension SecretDraft {
    /// What a reply box holds when it's sent, if it's /secrets or an extension's add: the sheet's draft.
    /// A secret's has no channel: the box posts its pointer there (SecretCompose); an extension's form's
    /// is announced by core.
    @MainActor static func taken(from text: String, model: AppModel, channel: Int?) -> SecretDraft? {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if let found = SecretCommand.parse(t) { return SecretDraft(name: found.name, value: found.value ?? "") }
        var d = ExtensionForms.parse(t, forms: model.extensionForms, commands: model.boardCommands).map(SecretDraft.init(form:))
        if let label = ExtensionForms.label(t, commands: model.boardCommands) { d?.label = label }
        d?.channel = channel
        return d
    }
}
