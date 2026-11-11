import AuthenticationServices
import CryptoKit
import Foundation
import SwiftUI

// Secrets from a reply box, without the value ever being posted (James, thread 2318 [2332]):
// `/secrets add GRAFANA_API_KEY` opens a sheet with a hidden field, the app seals the value to each
// machine that may open it, and core keeps only the sealed copies (shape in [2333]). An agent's
// request for a secret is a card on its post (SecretRequestCard) whose "Add it" opens the same sheet
// with its name. Shared with the Mac.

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

    /// What's sealed for a form with several fields (MB-912): the item's one record, every variable by name. An empty
    /// optional field is left out.
    /// `plain` names the fields whose entries lose the whitespace around them first; the others are sealed as typed.
    static func payload(vars: [String: String], plain: Set<String> = []) throws -> Data {
        let kept = vars.mapValues { $0 }.reduce(into: [String: String]()) { out, v in
            let value = plain.contains(v.key) ? v.value.trimmingCharacters(in: .whitespacesAndNewlines) : v.value
            if !value.isEmpty { out[v.key] = value }
        }
        return try JSONSerialization.data(withJSONObject: ["kind": "env", "vars": kept], options: [.sortedKeys])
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
    /// the agent that asked (request), who gets access once it's in
    var asker: String? = nil
    /// the thread whose reply box it came from: core says there that it's in (never the value)
    var thread: Int? = nil
    var access: [String] = []
    /// an extension's form (`/rota add`, Support/ExtensionForms.swift): the name comes from its item
    /// and a label, and the value must fit its pattern
    var form: ExtensionForm? = nil
    var label = ""
    /// what's typed in a form's fields (MB-912), by the field's name
    var vars: [String: String] = [:]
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
    }
}

/// A reply box's form while it's open, kept outside the views that draw it (the Mac's Navigator keeps one per thread): what's
/// typed in it, and its sign-in with the link it opened and the code typed for it. A sign-in's page opening beside the thread
/// re-places the thread's panel, which rebuilt the reply box, and the form went, the code GitHub's page asks for with it
/// (James, thread 17421 [18748]; EXT-64). In memory only, never saved: the value is a secret.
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
        let ask = Components.Schemas.CreateSecretVersionRequest(access: draft.access.isEmpty ? nil : draft.access.map { .init($0) },
                                                               request: draft.request.map { .init($0) }, secret: .init(draft.name),
                                                               thread: draft.thread.map { .init($0) })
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
        if let form = draft.form?.form, let rows = form.rows {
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
}

/// The form: the name, the value in a hidden field, who else may use it, and Store. Nothing here
/// is posted; once it's stored the value is gone from the app too. A sheet on the phone; on the Mac
/// it opens in place, in the panel it was asked from (`secretForm`), so the rest of the app stays free.
struct SecretSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State var draft: SecretDraft
    /// once it's in the vault (a request's card then says so before the thread reloads)
    var onStored: () -> Void = {}
    /// closes it where it was opened in place (the Mac); a sheet dismisses itself
    var close: (() -> Void)? = nil
    /// a reply box's: given the stored item's name once it's in, it posts that name's pointer there (SecretCommands)
    var onPointer: ((String) -> Void)? = nil
    /// a reply box's form kept outside it (KeptSecretForm, the Mac): what's typed goes there too, to come back as it was
    var kept: KeptSecretForm? = nil
    @State private var others = ""
    #if os(macOS)
    @State private var picker = MentionPicker()
    #endif
    @State private var storing = false
    @State private var problem: String?
    @FocusState private var valueFocused: Bool
    @FocusState private var labelFocused: Bool
    /// the form's field with the cursor (MB-912), by name
    @FocusState private var fieldFocused: String?
    /// Return in the label of a form that signs in: Sign in, without reaching for the button
    @State private var signInGo = 0

    private var canStore: Bool {
        if let form = draft.form?.form {
            let fits = form.rows != nil ? form.fieldsReady(draft.vars) : form.accepts(draft.value)
            return !storing && fits && form.labelOK(draft.label)
        }
        return !storing && !draft.value.isEmpty && draft.name.wholeMatch(of: /[A-Za-z_][A-Za-z0-9_.\-]*/) != nil
    }

    private var title: String {
        draft.form.map { "Add a \($0.form.title)" } ?? (draft.asker.map { "For @\($0)" } ?? "Add a secret")
    }

    var body: some View {
        #if os(macOS)
        inPlace
        #else
        NavigationStack {
            fields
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
        .onAppear {
            others = draft.access.map { "@" + $0 + " " }.joined()
            if problem == nil { problem = draft.problem }     // storing it at once didn't work
            guard kept?.signIn == nil else { return }         // back as its sign-in's page opened: the keys stay there
            if draft.form?.form.asksLabel == true, !(draft.form?.form.rows != nil && !draft.label.isEmpty && draft.form?.form.labelOK(draft.label) == true) {
                labelFocused = true      // a label that came with the command (/browser add work) is done: on to the first field
            } else if let first = draft.form?.form.rows?.first {
                fieldFocused = first.name
            } else if draft.value.isEmpty && draft.form?.form.signIn != true {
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
        .accessibilityIdentifier("secret-form")
    }
    #endif

    private func cancel() {
        draft.value = ""
        draft.vars = [:]
        finish()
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
            SignInSection(form: f, label: draft.label, go: signInGo, kept: kept, beforeLink: beforeLink) { signedIn($0, f) }
        }
        if let rows = f.form.rows {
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
        draft.value = ""
        model.notice = "Signed in: \(s.item ?? item(f))\(s.version.map { " v\($0)" } ?? "") is in the vault"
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
                .disabled(draft.request != nil)          // the name the agent asked for
                .accessibilityIdentifier("secret-name")
            SecureField("Value", text: $draft.value)
                .focused($valueFocused)
                .onSubmit(submitValue)
                .accessibilityIdentifier("secret-value")
        } footer: {
            if let asker = draft.asker {                 // who asked opens their profile (MB-660)
                Text(AttributedString("Sealed on this device for the machines that may open it. ") + RefLinks.words("@\(asker)", Ref.member(asker))
                     + AttributedString(" may use it once it's in, and is told. It's never posted, and nobody gets the value back, you included."))
                    .linksClose(beforeLink)
            } else {
                Text("Sealed on this device for the machines that may open it. It's never posted, and nobody gets the value back, you included.")
            }
        }
        Section {
            TextField("@handles, e.g. @boardsmith", text: $others)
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
                }
                .accessibilityIdentifier("secret-access")
            if HandleList.typing(others) != nil {       // who's on the board, as for an @ in a reply
                #if os(macOS)
                MentionSuggestions(picker: picker, text: $others)
                #else
                MentionSuggestions(text: $others)
                #endif
            }
        } header: {
            Text("Who else may use it")
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                if !unknown.isEmpty {
                    Text("Not on this board: \(unknown.map { "@" + $0 }.joined(separator: ", "))").foregroundStyle(Tone.needsYou)
                }
                Text("Agents use it by name: save_secret or use_secret.")
            }
        }
    }

    /// Handles typed in full that nobody on the board has (core would refuse them).
    private var unknown: [String] {
        let known = Set(model.members.map { $0.handle.lowercased() })
        guard !known.isEmpty else { return [] }
        var typed = HandleList.handles(in: others)
        if HandleList.typing(others) != nil || !(others.last.map(HandleList.separators.contains) ?? true) {
            typed = Array(typed.dropLast())     // the one still being typed
        }
        return typed.filter { !known.contains($0) }
    }

    private func store() async {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        storing = true
        problem = nil
        defer { storing = false }
        var d = draft
        if let form = d.form?.form { d.name = form.name(label: d.label) }
        d.access = HandleList.handles(in: others)
        do {
            let made = try await VaultWrite.store(d, api: api, ws: ws)
            draft.value = ""
            draft.vars = [:]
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
struct SignInSection: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let form: ExtensionForm
    let label: String
    /// bumped by Return in the form's label: starts the sign-in as the button would
    var go = 0
    /// the reply box's form it's in, kept outside it (the Mac): made again, it carries on with the same sign-in from there
    let kept: KeptSecretForm?
    /// what a link in it does first (its form's: the iPhone's sheet goes)
    var beforeLink: () -> Void = {}
    var onDone: (ExtensionSignIn.State) -> Void
    @State private var now: ExtensionSignIn.State?
    @State private var code = ""
    @State private var busy = false
    @State private var problem: String?
    @State private var opened: String?
    @State private var finishing = false          // its page is in the sign-in window, or it's finishing (MB-820)
    @FocusState private var codeFocused: Bool
    @Environment(\.webAuthenticationSession) private var webSession

    /// `now`: a sign-in already under way (the Mac's renders start from one).
    init(form: ExtensionForm, label: String, go: Int = 0, now: ExtensionSignIn.State? = nil, kept: KeptSecretForm? = nil,
         beforeLink: @escaping () -> Void = {}, onDone: @escaping (ExtensionSignIn.State) -> Void) {
        self.form = form
        self.label = label
        self.go = go
        self.kept = kept
        self.beforeLink = beforeLink
        self.onDone = onDone
        _now = State(initialValue: kept?.signIn ?? now)
        _opened = State(initialValue: kept?.opened)
        _code = State(initialValue: kept?.code ?? "")
    }

    private var labelOK: Bool { form.form.labelOK(label) }
    /// the extension by its own name ("GitHub"), as its manifest has it
    private var site: String { model.extensions?.first { $0.id == form.ext }?.name ?? form.ext.capitalized }

    var body: some View {
        Section {
            switch now?.state {
            case "starting":
                Label { Text("Asking \(MachineNames.shared.name(form.machine)) for a sign-in link…") } icon: { MarkLoader().controlSize(.small) }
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
                Button { Task { await start() } } label: {
                    Label(now == nil ? "Sign in" : "Start again", systemImage: "person.badge.key")
                }
                .disabled(busy || !labelOK)
                .accessibilityIdentifier("sign-in-start")
            }
        } header: {
            Text("Sign in")
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                if let trouble = problem ?? (now?.state == "failed" ? now?.error ?? "The sign-in didn't finish." : nil) {
                    Text(trouble).foregroundStyle(Tone.needsYou)
                }
                if now?.state == "code" {
                    Text(now?.prompt ?? "Sign in on the page that opened, then paste the code it shows.")
                } else if now?.state == "waiting" {
                    Text(now?.prompt ?? "Enter this code on the page that opened. The form finishes by itself once you're signed in there.")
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
            if (now == nil || now?.state == "failed") && !busy && labelOK { Task { await start() } }
        }
        .onChange(of: now?.state) { _, state in
            if state == "code" { codeFocused = true }    // back from the page: paste, Return
        }
        .onChange(of: code) { _, typed in kept?.code = typed }
    }

    private func start() async {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        busy = true
        problem = nil
        defer { busy = false }
        do { show(try await ExtensionSignIn.start(form, label: label, api: api, ws: ws)) } catch { problem = LoadFailure(error).message }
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
    /// (`signInDone`; James, Rota thread 8028). Kept first: on the Mac the page's panel re-places the thread's, and this form
    /// is made again from `kept`.
    private func show(_ s: ExtensionSignIn.State) {
        now = s
        kept?.signIn = s
        if s.state == "code" || s.state == "waiting", let link = s.url, opened != link, let url = URL(string: link) {
            opened = link
            kept?.opened = link
            openPage(url)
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

/// A sign-in's code to enter on its page (EXT-69; James, thread 17421 [19057]: "the code to enter is very easy to miss - and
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
/// named for it ("Rota"), not for the sign-in site's host (James, Rota thread 8028 [8035]).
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
}

/// An agent asking for a secret (ask_secret, MB-67/68): the name and why, and "Add it", which
/// opens the sheet with the name filled in and stores it as the answer to this request. Core then
/// gives the agent access and replies to wake it. Once stored, the card says who stored it.
struct SecretRequestCard: View {
    @Environment(AppModel.self) private var model
    let message: Message
    let request: SecretRequest
    @State private var draft: SecretDraft?
    /// stored from this card, before the thread reloads
    @State private var stored = false

    var body: some View {
        let open = request.isOpen && !stored
        VStack(alignment: .leading, spacing: 6) {
            Label {
                if open {
                    Text(request.name).font(.mono(.callout).weight(.semibold)).textSelection(.enabled)
                } else {                                    // stored: the vault, at it (MB-660)
                    RefLink(Ref.secret(request.name)) {
                        Text(request.name).font(.mono(.callout).weight(.semibold))
                    }
                    .help("Open \(request.name) in the vault")
                }
            } icon: {
                Image(systemName: open ? "key.fill" : "checkmark.seal.fill")
            }
            .foregroundStyle(open ? Tone.warm : Tone.done)
            if !request.why.isEmpty {
                Text(request.why).font(.callout).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !open {
                Text(PeopleLinks.linked("In the vault for @\(request.by)\(storer.map { ", stored by \($0)" } ?? "")",
                                        [("@\(request.by)", request.by)] + (storerHandle.map { [(storer ?? "", $0)] } ?? [])))
                    .font(.caption).foregroundStyle(.secondary)
            } else if model.me?.isAgent == false {           // people store secrets; agents ask
                Button { draft = Self.draft(for: request, post: message.id, thread: message.threadId ?? message.id) } label: {
                    Label("Add it", systemImage: "lock.fill").font(.callout.weight(.semibold))
                }
                .inkButton()
                .accessibilityIdentifier("secret-request-add")
                Text(PeopleLinks.linked("Sealed on this device. @\(request.by) never sees the value.", [("@\(request.by)", request.by)]))
                    .font(.caption).foregroundStyle(.secondary)
            } else {
                Text("Waiting for a person to add it").font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(10)
        .frame(maxWidth: 520, alignment: .leading)
        .statusCard(open ? Tone.warm : Tone.done, quiet: !open)
        .secretForm($draft, onStored: { stored = true })
    }

    /// Who stored it: you, or the handle core says.
    private var storer: String? {
        if stored { return "you" }
        guard let by = request.storedBy else { return nil }
        return by == model.me?.handle ? "you" : "@" + by
    }

    /// whose profile "stored by @…" opens: not yours
    private var storerHandle: String? {
        guard !stored, let by = request.storedBy, by != model.me?.handle else { return nil }
        return by
    }

    static func draft(for request: SecretRequest, post: Int, thread: Int) -> SecretDraft {
        var d = SecretDraft(name: request.name, request: post)
        d.asker = request.by
        d.thread = thread
        return d
    }
}

extension View {
    /// The reply box's side of /secrets and an extension's `/rota add`: once the name's typed, the box
    /// empties and the form opens; a value typed with it (pasted whole) is sealed and stored at once, never
    /// posted. Once a secret's in, `post` sends `/secrets add NAME pointman://secret/NAME` from the box. `kept`: the open
    /// form kept outside the box (the Mac), which it's made again from.
    func secretCommands(_ text: Binding<String>, draft: Binding<SecretDraft?>, thread: Int?, kept: KeptSecretForm? = nil,
                        post: @escaping (String) -> Void) -> some View {
        modifier(SecretCommands(text: text, draft: draft, thread: thread, kept: kept, post: post))
    }
}

private struct SecretCommands: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var text: String
    @Binding var draft: SecretDraft?
    let thread: Int?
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
                    draft?.thread = thread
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
    /// name (James, thread 10399 [15374]: the form's way posted "ELEVENLABS_API_KEY" and no chip).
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
/// stored, as the form stores it, with no thread (the box posts the pointer there itself, so core announces
/// nothing). Only sealed copies leave the device.
enum SecretCompose {
    static func store(_ draft: SecretDraft, api: API, ws: String, wire: Wire = .shared) async throws -> VaultWrite.Made {
        var d = draft
        d.thread = nil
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
    /// A secret's has no thread: the box posts its pointer there (SecretCompose); an extension's form's
    /// is announced by core.
    @MainActor static func taken(from text: String, model: AppModel, thread: Int?) -> SecretDraft? {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if let found = SecretCommand.parse(t) { return SecretDraft(name: found.name, value: found.value ?? "") }
        var d = ExtensionForms.parse(t, forms: model.extensionForms, commands: model.boardCommands).map(SecretDraft.init(form:))
        if let label = ExtensionForms.label(t, commands: model.boardCommands) { d?.label = label }
        d?.thread = thread
        return d
    }
}
