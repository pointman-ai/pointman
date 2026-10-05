import CryptoKit
import Foundation
import SwiftUI

// Secrets from a reply box, without the value ever being posted (James, thread 2318 [2332]):
// `/secrets add GRAFANA_API_KEY` opens a sheet with a hidden field, the app seals the value to each
// machine that may open it, and core keeps only the sealed copies (shape in [2333]). An agent's
// request for a secret opens the same sheet with its name. Shared with the Mac.

/// "/secrets add NAME" or "/secrets add NAME value": what the reply box hands to the sheet instead of
/// posting. A value typed inline leaves the box at once.
enum SecretCommand {
    static func parse(_ text: String) -> (name: String, value: String?)? {
        guard let m = text.wholeMatch(of: /\/secrets?\s+add\s+([A-Za-z_][A-Za-z0-9_.\-]*)(?:\s+([\s\S]*))?/) else { return nil }
        let value = m.2.map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) }
        return (String(m.1), value?.isEmpty == true ? nil : value)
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
        guard let theirs = Data(base64Encoded: machineKey), theirs.count == 32 else { throw SealError.badKey }
        let recipient = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: theirs)
        let ephemeral = Curve25519.KeyAgreement.PrivateKey()
        let mine = ephemeral.publicKey.rawRepresentation
        let shared = try ephemeral.sharedSecretFromKeyAgreement(with: recipient)
        let key = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: mine + theirs, sharedInfo: info, outputByteCount: 32)
        let box = try ChaChaPoly.seal(payload, using: key, authenticating: Data(String(secret).utf8))
        return (mine + box.combined).base64EncodedString()        // combined: nonce ‖ ciphertext ‖ tag
    }

    /// What's sealed: one variable, as a .env line would hold it (vault.py `read` with keys).
    static func payload(name: String, value: String) throws -> Data {
        try JSONSerialization.data(withJSONObject: ["kind": "env", "vars": [name: value]], options: [.sortedKeys])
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
    var access: [String] = []
    /// an extension's form (`/rota add`, Support/ExtensionForms.swift): the name comes from its item
    /// and a label, and the value must fit its pattern
    var form: ExtensionForm? = nil
    var label = ""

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

/// Storing a secret from the app: core makes the version and says which machines to seal it for,
/// the app seals it to each, and core keeps the sealed copies ([2333]). Core never has the value.
enum VaultWrite {
    struct Made: Decodable {
        struct Target: Decodable { let machine: String; let key: String }
        let id: String
        let item: String?
        let version: Int?
        let sealTo: [Target]
        enum CodingKeys: String, CodingKey { case id, item, version, sealTo = "seal_to" }
    }

    static func store(_ draft: SecretDraft, api: API, ws: String) async throws -> Made {
        var body: [String: Any] = ["name": draft.name]
        if !draft.access.isEmpty { body["access"] = draft.access }
        if let request = draft.request { body["request"] = "post_\(request)" }
        let made: Made = try await send("POST", "v1/workspaces/\(ws)/secrets", body, api: api)
        guard let number = Int(made.id.split(separator: "_").last ?? "") else { throw Problem("Core's answer had no secret number.") }
        let payload = try VaultSeal.payload(name: draft.name, value: draft.value)
        let seals = try made.sealTo.map { ["machine": $0.machine, "sealed": try VaultSeal.seal(payload, to: $0.key, secret: number)] }
        let _: Empty = try await send("PUT", "v1/workspaces/\(ws)/secrets/\(made.id)/seals", ["seals": seals], api: api)
        return made
    }

    private struct Empty: Decodable {}
    private struct Envelope: Decodable { struct E: Decodable { let message: String }; let error: E }

    struct Problem: LocalizedError {
        let message: String
        init(_ message: String) { self.message = message }
        var errorDescription: String? { message }
    }

    /// One call to core with the app's token, core's {"error": {message}} as the error's words.
    private static func send<T: Decodable>(_ method: String, _ path: String, _ body: [String: Any], api: API) async throws -> T {
        var req = URLRequest(url: api.baseURL.appending(path: path))
        req.httpMethod = method
        req.setValue("Bearer \(api.token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue(UUID().uuidString, forHTTPHeaderField: "Idempotency-Key")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await API.session.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            if status == 404 || status == 405 { throw Problem("This board can't take secrets from the app yet.") }
            throw Problem((try? JSONDecoder().decode(Envelope.self, from: data))?.error.message ?? "Core answered \(status).")
        }
        if T.self == Empty.self, data.isEmpty { return Empty() as! T }
        return try JSONDecoder().decode(T.self, from: data.isEmpty ? Data("{}".utf8) : data)
    }
}

/// The sheet: the name, the value in a hidden field, who else may use it, and Store. Nothing here
/// is posted; once it's stored the value is gone from the app too.
struct SecretSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State var draft: SecretDraft
    @State private var others = ""
    @State private var storing = false
    @State private var problem: String?
    @FocusState private var valueFocused: Bool

    private var canStore: Bool {
        if let form = draft.form?.form {
            return !storing && form.accepts(draft.value) && (!form.asksLabel || CredentialForm.validLabel(draft.label))
        }
        return !storing && !draft.value.isEmpty && draft.name.wholeMatch(of: /[A-Za-z_][A-Za-z0-9_.\-]*/) != nil
    }

    var body: some View {
        NavigationStack {
            Form {
                if let problem {
                    Section { Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.needsYou) }
                }
                if let form = draft.form { formFields(form) } else { secretFields }
            }
            .navigationTitle(draft.form.map { "Add a \($0.form.title)" } ?? (draft.request == nil ? "Add a secret" : "Add the secret asked for"))
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { draft.value = ""; dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if storing { ProgressView() } else {
                        Button(draft.form == nil ? "Store" : "Add") { Task { await store() } }.disabled(!canStore).accessibilityIdentifier("secret-store")
                    }
                }
            }
            .onAppear {
                others = draft.access.map { "@" + $0 }.joined(separator: " ")
                if draft.value.isEmpty && !(draft.form?.form.asksLabel ?? false) { valueFocused = true }
            }
        }
        #if os(macOS)
        .frame(minWidth: 460, minHeight: 360)
        .formStyle(.grouped)
        #endif
    }

    /// An extension's form: how to get the value, a label when its item has one, the value, checked.
    @ViewBuilder private func formFields(_ f: ExtensionForm) -> some View {
        if let help = f.form.help, !help.isEmpty {
            Section {
                Text((try? AttributedString(markdown: help)) ?? AttributedString(help)).font(.callout)
            }
        }
        Section {
            if f.form.asksLabel {
                TextField("Label, like work", text: $draft.label)
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .onChange(of: draft.label) { _, now in if now != now.lowercased() { draft.label = now.lowercased() } }
                    .accessibilityIdentifier("credential-label")
            }
            SecureField(f.form.placeholder ?? "Value", text: $draft.value)
                .focused($valueFocused)
                .accessibilityIdentifier("secret-value")
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                if !draft.value.isEmpty && !f.form.accepts(draft.value) {
                    Text("That doesn't look like a \(f.form.title)\(f.form.placeholder.map { " (\($0))" } ?? "").")
                        .foregroundStyle(Tone.needsYou)
                }
                if f.form.asksLabel && !draft.label.isEmpty && !CredentialForm.validLabel(draft.label) {
                    Text("A label is lowercase letters, digits, - and _.").foregroundStyle(Tone.needsYou)
                }
                let item = f.form.asksLabel ? (draft.label.isEmpty ? f.form.item : f.form.name(label: draft.label)) : f.form.item
                Text("Stored as \(item) for \(f.ext), sealed on this device for the machines that may open it. It's never posted, and nobody gets it back, you included.")
            }
        }
    }

    /// A secret by name, and who else may use it.
    @ViewBuilder private var secretFields: some View {
        Section {
            TextField("Name", text: $draft.name)
                .font(.body.monospaced())
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.characters)
                #endif
                .accessibilityIdentifier("secret-name")
            SecureField("Value", text: $draft.value)
                .focused($valueFocused)
                .accessibilityIdentifier("secret-value")
        } footer: {
            Text("Sealed on this device for the machines that may open it. It's never posted, and nobody gets the value back, you included.")
        }
        Section {
            TextField("@handles, e.g. @boardsmith", text: $others)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
        } header: {
            Text("Who else may use it")
        } footer: {
            Text("Agents use it by name: save_secret or use_secret.")
        }
    }

    private func store() async {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        storing = true
        problem = nil
        defer { storing = false }
        var d = draft
        if let form = d.form?.form { d.name = form.asksLabel ? form.name(label: d.label) : form.item }
        d.access = others.split(whereSeparator: { $0 == " " || $0 == "," }).map { String($0.drop(while: { $0 == "@" })) }.filter { !$0.isEmpty }
        do {
            let made = try await VaultWrite.store(d, api: api, ws: ws)
            draft.value = ""
            model.notice = "Stored \(made.item ?? d.name)\(made.version.map { " v\($0)" } ?? "") in the vault"
            dismiss()
        } catch {
            problem = LoadFailure(error).message
        }
    }
}

extension View {
    /// The reply box's side of /secrets and an extension's `/rota add`: once the name's typed, the
    /// box empties and the sheet opens (a value typed inline goes with it, and never into a post).
    func secretCommands(_ text: Binding<String>, draft: Binding<SecretDraft?>) -> some View {
        modifier(SecretCommands(text: text, draft: draft))
    }
}

private struct SecretCommands: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var text: String
    @Binding var draft: SecretDraft?

    func body(content: Content) -> some View {
        content
            .onChange(of: text) { _, now in
                if let found = SecretCommand.ready(now) {
                    text = ""
                    draft = SecretDraft(name: found.name, value: found.value ?? "")
                } else if let form = ExtensionForms.ready(now, forms: model.extensionForms) {
                    text = ""
                    draft = SecretDraft(form: form)
                }
            }
            .sheet(item: $draft) { d in SecretSheet(draft: d) }
    }
}

extension SecretDraft {
    /// What a reply box holds when it's sent, if it's /secrets or an extension's add: the sheet's draft.
    @MainActor static func taken(from text: String, model: AppModel) -> SecretDraft? {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if let found = SecretCommand.parse(t) { return SecretDraft(name: found.name, value: found.value ?? "") }
        return ExtensionForms.parse(t, forms: model.extensionForms).map(SecretDraft.init(form:))
    }
}
