import Foundation

// What an extension needs from a person (MB-154; James, thread 2255 [2737]; patchbay's shape [2738],
// interface [2807]): its manifest's [[credentials]], which its node reports with how many this
// machine already holds. The apps draw each as a form: `/rota add` in a reply box, or Add on its row
// in Machines, opens the vault's sheet (Support/Secrets.swift) asking for a label when the item has
// one and the value, checked against the form's pattern, then sealed like `/secrets add`. Shared
// with the Mac.

/// One form, as the node reports it: {id, title, help, item, value, placeholder, needed, have}.
struct CredentialForm: Codable, Hashable {
    let id: String
    let title: String
    var help: String? = nil
    /// the vault item it's stored as, "rota.{label}" when it asks for a label
    let item: String
    /// the pattern a pasted value must match
    var value: String? = nil
    var placeholder: String? = nil
    var needed: Int? = nil
    var have: Int? = nil
    /// the extension can sign the person in itself (MB-216): the sheet offers Sign in (ExtensionSignIn)
    var signIn: Bool? = nil

    enum CodingKeys: String, CodingKey {
        case id, title, help, item, value, placeholder, needed, have, signIn = "sign_in"
    }

    var asksLabel: Bool { item.contains("{label}") }
    var missing: Bool { (have ?? 0) < (needed ?? 0) }

    /// The vault name for this label: "rota.work". A fixed item takes one for another beside it: `/grok add work` is
    /// "grok.key.work", the item `/secrets add grok.key.work` makes (EXT-115; James, thread 8028 [28661]).
    func name(label: String) -> String {
        if asksLabel { return item.replacingOccurrences(of: "{label}", with: label) }
        return label.isEmpty ? item : "\(item).\(label)"
    }

    /// Whether the label will do: one a form asks for must be there; a fixed item's may be left out, and is one a
    /// session hook can name (`validKeyLabel`), so no key is sealed that a run can't use.
    func labelOK(_ label: String) -> Bool {
        asksLabel ? Self.validLabel(label) : label.isEmpty || Self.validKeyLabel(label)
    }

    /// What a label here may be, for when it won't do.
    var labelRule: String {
        asksLabel ? "A label is lowercase letters, digits, - and _." : "A label here is lowercase letters, digits and -."
    }

    /// Whether a pasted value fits the form's pattern (all of it); no pattern takes anything.
    func accepts(_ v: String) -> Bool {
        guard let value, !value.isEmpty else { return !v.isEmpty }
        guard let re = try? NSRegularExpression(pattern: "^(?:" + value + ")$") else { return !v.isEmpty }
        return re.firstMatch(in: v, range: NSRange(location: 0, length: (v as NSString).length)) != nil
    }

    /// A label as a vault name's part: lowercase letters, digits, - and _.
    static func validLabel(_ s: String) -> Bool { s.wholeMatch(of: /[a-z0-9][a-z0-9_\-]{0,31}/) != nil }

    /// A fixed item's label, after its "." (grok.key.work): the one a session hook names a client's key by
    /// (SessionPrepareResponse.key_label), so no _ or ".".
    static func validKeyLabel(_ s: String) -> Bool { s.wholeMatch(of: /[a-z0-9][a-z0-9\-]{0,31}/) != nil }
}

/// An extension a node runs, as `NodeOut.extensions` has it.
struct NodeExtension: Codable, Hashable {
    let id: String
    var version: String? = nil
    var state: String? = nil
    var credentials: [CredentialForm]? = nil
}

/// A form with the extension it's for and a machine whose node asks for it.
struct ExtensionForm: Identifiable, Hashable {
    let ext: String
    let machine: String
    let form: CredentialForm
    var id: String { "\(ext)/\(form.id)" }
}

enum ExtensionForms {
    /// Every extension's forms, once each: the machine that still needs one first.
    static func all(_ nodes: [NodeInfo]) -> [ExtensionForm] {
        var out: [ExtensionForm] = []
        for n in nodes {
            for e in n.extensions ?? [] {
                for f in e.credentials ?? [] {
                    let one = ExtensionForm(ext: e.id, machine: n.machine, form: f)
                    if let i = out.firstIndex(where: { $0.id == one.id }) {
                        if f.missing && !out[i].form.missing { out[i] = one }
                    } else {
                        out.append(one)
                    }
                }
            }
        }
        return out
    }

    /// The form for "extension/rota/account" (a health part's id) on a machine.
    static func form(part: String, machine: String, in forms: [ExtensionForm]) -> ExtensionForm? {
        let bits = part.split(separator: "/").map(String.init)
        guard bits.count == 3, bits[0] == "extension" else { return nil }
        let matching = forms.filter { $0.ext == bits[1] && $0.form.id == bits[2] }
        return matching.first { $0.machine == machine } ?? matching.first
    }

    /// "/rota add" or "/rota add account": the form it opens (an extension's only form, or the one
    /// named; with several and none named, the first still needed). A verb of the extension's own
    /// that names a form (`commands`, core's "/" menu) opens that one, whatever the verb is called.
    static func parse(_ text: String, forms: [ExtensionForm], commands: [BoardCommand] = []) -> ExtensionForm? {
        guard let m = text.trimmingCharacters(in: .whitespacesAndNewlines)
            .wholeMatch(of: /\/([a-z0-9_\-]+)\s+([a-z0-9_\-]+)(?:\s+([A-Za-z0-9_\-]+))?/) else { return nil }
        let ext = String(m.1), verb = String(m.2)
        guard ext != "secrets", ext != "secret" else { return nil }
        let theirs = forms.filter { $0.ext == ext }
        if let form = formVerb(ext, verb, commands) { return theirs.first { $0.form.id == form } }   // a third word is a label
        guard verb == "add" else { return nil }
        if let named = m.3.map(String.init) { return theirs.first { $0.form.id == named } }
        return theirs.count == 1 ? theirs[0] : theirs.first { $0.form.missing } ?? theirs.first
    }

    /// The form an extension's verb opens, from core's "/" menu (nil: the verb is posted).
    static func formVerb(_ ext: String, _ verb: String, _ commands: [BoardCommand]) -> String? {
        commands.first { $0.name == ext && $0.extensionID != nil }?.verbs?.first { $0.name == verb }?.form
    }

    /// "/rota add work": with a verb that names its form, the word after it is the new item's label
    /// (patchbay, 1018 [4486]), put in the sheet for you; a fixed item's too ("/grok add work", EXT-115), lowercased
    /// as the label field would, since that form has no field to fix it in.
    static func label(_ text: String, commands: [BoardCommand]) -> String? {
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: " ").map(String.init)
        guard words.count == 3, words[0].hasPrefix("/"),
              formVerb(String(words[0].dropFirst()), words[1], commands) != nil else { return nil }
        return words[2].lowercased()
    }

    /// The command as you type it: the box hands over once it names a form (an only one counts) and
    /// a space follows, so nothing after it is posted.
    static func ready(_ text: String, forms: [ExtensionForm], commands: [BoardCommand] = []) -> ExtensionForm? {
        guard text.hasSuffix(" ") || text.hasSuffix("\n"), let found = parse(text, forms: forms, commands: commands) else { return nil }
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: " ")
        let named = words.count == 3 || (words.count == 2 && formVerb(found.ext, String(words[1]), commands) != nil)
        return named || forms.filter({ $0.ext == found.ext }).count == 1 ? found : nil
    }

    /// "/rota add": the app's own command for each extension with forms, never posted.
    static func commands(_ forms: [ExtensionForm]) -> [BoardCommand] {
        var exts: [String] = []
        for f in forms where !exts.contains(f.ext) { exts.append(f.ext) }
        return exts.map { ext in
            let theirs = forms.filter { $0.ext == ext }
            var args: [BoardCommand.Arg] = [.init(name: "add", hint: "add", choices: ["add"], optional: nil, rest: nil,
                                                  prefixes: nil, choicesBy: nil)]
            if theirs.count > 1 {
                args.append(.init(name: "form", hint: "what to add", choices: theirs.map(\.form.id), optional: nil, rest: nil,
                                  prefixes: nil, choicesBy: nil))
            }
            let titles = theirs.map(\.form.title).joined(separator: ", ")
            return BoardCommand(name: ext, usage: theirs.count > 1 ? "/\(ext) add <form>" : "/\(ext) add",
                                summary: "Add a \(titles) for \(ext): typed in a hidden field and sealed in the vault, never posted",
                                args: args)
        }
    }
}

/// Signing an extension's account in from the app (MB-216; patchbay's shape, thread 2255 [3156]):
/// core asks the machine's node to start, and its extension gives a link to sign in at, on any
/// device. The code that page shows goes back through core (kept in memory, given to the node once),
/// and the node turns it into the value and seals it into the vault as the form's item. The app
/// never has the value.
enum ExtensionSignIn {
    /// GET …/sign-ins/{id}: starting, code (open `url`, then send the code), waiting (open `url` and enter `code` there:
    /// nothing comes back, it finishes by itself; EXT-69), storing, done or failed.
    struct State: Decodable, Equatable {
        let id: String
        let state: String
        var url: String? = nil
        var prompt: String? = nil
        var item: String? = nil
        var version: Int? = nil
        var error: String? = nil
        /// what to enter on the page, and that nothing comes back from you (`waiting`)
        var code: String? = nil
        var waits: Bool? = nil

        var finished: Bool { state == "done" || state == "failed" }
    }

    private static let missing = "This board can't sign extensions in yet."

    /// On the form's one machine: a sign-in names its nodes, and an account's comes down to one (thread 10562 [10822]).
    static func start(_ f: ExtensionForm, label: String, api: API, ws: String) async throws -> State {
        try await VaultWrite.said(missing: missing) {
            try await BoardV1(api).signIn(f.ext, nodes: [f.machine], form: f.form.id, label: label, in: ws)
        }
    }

    static func state(_ id: String, api: API, ws: String) async throws -> State {
        try await VaultWrite.said(missing: missing) { try await BoardV1(api).signInState(id, in: ws) }
    }

    static func code(_ code: String, for id: String, api: API, ws: String) async throws -> State {
        try await VaultWrite.said(missing: missing) { try await BoardV1(api).answerSignIn(id, code: code, in: ws) }
    }

    /// A sign-in that came back by redirect, finished by you (MB-820): the token from core's callback page.
    static func finish(token: String, api: API, ws: String) async throws -> State {
        try await VaultWrite.said(missing: missing) { try await BoardV1(api).finishSignIn(token: token, in: ws) }
    }
}

/// The link core's /oauth/callback page opens once a sign-in comes back by redirect (MB-820):
/// `pointman://finish-sign-in#<token>`. The browser that came back isn't known to be the sign-in's person, so core holds
/// the code under a one-time token, and this app finishes it as whoever is signed in here; core refuses anyone but the
/// person who started it. The token is in the fragment, so it stays out of logs.
enum FinishSignInLink {
    static func token(in url: URL) -> String? {
        guard AppModel.schemes.contains(url.scheme ?? ""), url.host == "finish-sign-in", let token = url.fragment,
              token.range(of: "^[A-Za-z0-9_-]{22,64}$", options: .regularExpression) != nil else { return nil }
        return token
    }
}

extension ExtensionSignIn.State {
    /// core's SignIn (an extension's own, an MCP server's, has no id). Its state as the word (`code`, `waiting`,
    /// `done`…), its item the secret's name.
    init?(_ s: Components.Schemas.SignIn?) {
        guard let s else { return nil }
        self.init(id: s.id ?? "", state: BoardV1.word(s.state, "STATE_") ?? "starting", url: s.url, prompt: s.prompt, item: s.secret.flatMap { $0.name ?? $0.id },
                  version: s.version.map(Int.init), error: s.error, code: s.code, waits: s.waits)
    }
}
