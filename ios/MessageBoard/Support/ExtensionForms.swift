import AuthenticationServices
import Foundation
import SwiftUI

// What an extension needs from a person (MB-154; James, channel 2255 [2737]; patchbay's shape [2738],
// interface [2807]): its manifest's [[credentials]], which its node reports with how many this
// machine already holds. The apps draw each as a form: `/rota add` in a reply box, or Add on its row
// in Machines, opens the vault's sheet (Support/Secrets.swift) asking for a label when the item has
// one and the value, checked against the form's pattern, then sealed like `/secrets add`. Shared
// with the Mac.

/// One value of a form that asks for several (MB-912), as the node sends it: {name, title, value, placeholder, plain, optional}.
/// `name` is the variable it's stored as; `plain` shows the entry as it's typed; an `optional` one may be left empty and
/// then isn't stored.
struct CredentialField: Codable, Hashable, Identifiable {
    let name: String
    let title: String
    /// the pattern the whole entry must match
    var value: String? = nil
    var placeholder: String? = nil
    var plain: Bool = false
    var optional: Bool = false

    var id: String { name }

    init(name: String, title: String, value: String? = nil, placeholder: String? = nil, plain: Bool = false, optional: Bool = false) {
        self.name = name; self.title = title; self.value = value; self.placeholder = placeholder
        self.plain = plain; self.optional = optional
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        name = try c.decode(String.self, forKey: .name)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? name
        value = try c.decodeIfPresent(String.self, forKey: .value)
        placeholder = try c.decodeIfPresent(String.self, forKey: .placeholder)
        plain = try c.decodeIfPresent(Bool.self, forKey: .plain) ?? false      // a missing `plain` reads as hidden
        optional = try c.decodeIfPresent(Bool.self, forKey: .optional) ?? false
    }

    /// Whether an entry fits the field's pattern, all of it; no pattern takes anything non-empty.
    func accepts(_ v: String) -> Bool {
        guard let value, !value.isEmpty else { return !v.isEmpty }
        guard let re = try? NSRegularExpression(pattern: "^(?:" + value + ")$") else { return !v.isEmpty }
        return re.firstMatch(in: v, range: NSRange(location: 0, length: (v as NSString).length)) != nil
    }

    /// The entry as it's kept: a plain one without the whitespace around it (a pasted URL's trailing newline); a hidden one
    /// exactly as typed, since a password may hold spaces.
    func kept(_ v: String) -> String { plain ? v.trimmingCharacters(in: .whitespacesAndNewlines) : v }

    /// Whether the entry will do: a required field must fit; an optional one may be empty, else it must fit too.
    func fine(_ v: String) -> Bool {
        let v = kept(v)
        return optional && v.isEmpty ? true : accepts(v)
    }
}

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
    /// a form that asks for several values (MB-912), each in its own row, in place of the one `value`
    var fields: [CredentialField]? = nil
    /// an open form (MB-926): the person names each value, shown or hidden, and `fields` are only the rows it starts with
    var open: Bool? = nil

    enum CodingKeys: String, CodingKey {
        case id, title, help, item, value, placeholder, needed, have, signIn = "sign_in", fields, open
    }

    var isOpen: Bool { open == true }

    /// The fixed rows to draw, when it has any: an open form's are only where its rows start (OpenRows).
    var rows: [CredentialField]? { isOpen ? nil : fields.flatMap { $0.isEmpty ? nil : $0 } }

    /// Whether every required field fits, and every optional one that isn't empty (`entries` by field name).
    func fieldsReady(_ entries: [String: String]) -> Bool {
        guard let rows else { return false }
        return rows.allSatisfy { $0.fine(entries[$0.name] ?? "") }
    }

    var asksLabel: Bool { item.contains("{label}") }
    var missing: Bool { (have ?? 0) < (needed ?? 0) }

    /// The vault name for this label: "rota.work". A fixed item takes one for another beside it: `/grok add work` is
    /// "grok.key.work", the item `/secrets add grok.key.work` makes (EXT-115; James, channel 8028 [28661]).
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

    /// A fixed item's label, after its "." (grok.key.work): the one a session hook names a harness's key by
    /// (SessionPrepareResponse.key_label), so no _ or ".".
    static func validKeyLabel(_ s: String) -> Bool { s.wholeMatch(of: /[a-z0-9][a-z0-9\-]{0,31}/) != nil }
}

/// One value of an open form (MB-926): the name it's kept as, the value, and whether it's shown as it's typed (and kept
/// `plain`, so agents may see it) or hidden. A required row the form started with keeps its name and can't be removed.
struct OpenRow: Identifiable, Hashable {
    let id: UUID
    var name: String
    var value = ""
    var plain = false
    /// a required row it started with: its name stays, and it stays
    var fixed = false
    /// one it started with that may be left empty, and then isn't stored
    var optional = false
    /// what the form calls it, for a row it started with ("Sign-in page"), when that isn't its name
    var title: String? = nil

    init(id: UUID = UUID(), name: String, value: String = "", plain: Bool = false, fixed: Bool = false, optional: Bool = false,
         title: String? = nil) {
        self.id = id; self.name = name; self.value = value; self.plain = plain
        self.fixed = fixed; self.optional = optional; self.title = title
    }

    /// The entry as it's kept: a shown one without the whitespace around it (a pasted URL's newline); a hidden one exactly
    /// as typed, since a password may hold spaces.
    var kept: String { plain ? value.trimmingCharacters(in: .whitespacesAndNewlines) : value }
    /// neither named nor filled in: left out
    var blank: Bool { name.isEmpty && kept.isEmpty }
}

/// An open form's rows (MB-926; James, channel 40337 [56910]: "the form fields for every task can be completely different"):
/// the ones it starts with (an extension's `fields`, or those an agent's ask_secret names) and the ones the person adds,
/// each named as they like. 1–24 values in all, each name once, sealed as one record with the shown ones' names in
/// `plain` (VaultSeal.payload).
struct OpenRows: Hashable {
    static let most = 24
    private(set) var rows: [OpenRow]

    /// Its starting rows, in their order; none: one empty row to name.
    init(starting fields: [CredentialField] = []) {
        var seen = Set<String>()
        rows = fields.compactMap { f in
            let name = Self.normalised(f.name)
            guard !name.isEmpty, seen.insert(name).inserted else { return nil }
            return OpenRow(name: name, plain: f.plain, fixed: !f.optional, optional: f.optional, title: f.title == f.name ? nil : f.title)
        }
        if rows.count > Self.most { rows = Array(rows.prefix(Self.most)) }
        if rows.isEmpty { rows = [OpenRow(name: "")] }
    }

    /// A name as it's typed (MB-926): upper-cased, spaces and `-` made `_`, at most 64 characters.
    static func normalised(_ typed: String) -> String {
        String(typed.uppercased().map { $0 == " " || $0 == "-" ? "_" : $0 }.prefix(64))
    }

    /// What the vault's record takes as a name: `^[A-Z][A-Z0-9_]{0,63}$`.
    static func validName(_ name: String) -> Bool { name.wholeMatch(of: /[A-Z][A-Z0-9_]{0,63}/) != nil }

    var canAdd: Bool { rows.count < Self.most }

    /// + Add a value: a new row, hidden, at the end; its id, or nil when there are 24.
    @discardableResult mutating func add() -> UUID? {
        guard canAdd else { return nil }
        let row = OpenRow(name: "")
        rows.append(row)
        return row.id
    }

    /// Takes a row away, unless it's a required one it started with.
    @discardableResult mutating func remove(_ id: UUID) -> Bool {
        guard let i = rows.firstIndex(where: { $0.id == id }), !rows[i].fixed else { return false }
        rows.remove(at: i)
        return true
    }

    /// Names a row as typed, normalised; a required row's name stays.
    mutating func rename(_ id: UUID, _ typed: String) {
        guard let i = rows.firstIndex(where: { $0.id == id }), !rows[i].fixed else { return }
        let name = Self.normalised(typed)
        if rows[i].name != name { rows[i].name = name }
    }

    mutating func set(_ id: UUID, value: String) {
        guard let i = rows.firstIndex(where: { $0.id == id }) else { return }
        rows[i].value = value
    }

    /// Shown or hidden, as it's typed and as it's kept.
    mutating func toggle(_ id: UUID) {
        guard let i = rows.firstIndex(where: { $0.id == id }) else { return }
        rows[i].plain.toggle()
    }

    func row(_ id: UUID) -> OpenRow? { rows.first { $0.id == id } }

    /// What's wrong with a row, in its own words; nil while it's fine or still empty. A named row without a value isn't
    /// said (it's being typed), only kept from being stored.
    func problem(_ row: OpenRow) -> String? {
        if row.blank { return nil }
        if row.name.isEmpty { return "Name this value: it's kept by its name." }
        if !Self.validName(row.name) { return "A name starts with a letter, then letters, digits and _." }
        if rows.lazy.filter({ $0.name == row.name }).count > 1 { return "\(row.name) is here twice: each name once." }
        return nil
    }

    /// Whether it can be stored: no row with a problem, every named one filled in (an optional one it started with may
    /// be empty), and 1–24 values in all.
    var ready: Bool {
        guard rows.allSatisfy({ problem($0) == nil }) else { return false }
        guard rows.allSatisfy({ $0.blank || $0.optional || !$0.kept.isEmpty }) else { return false }
        return (1...Self.most).contains(vars.count)
    }

    /// The record's values by name: a blank row, and an empty one, left out.
    var vars: [String: String] {
        rows.reduce(into: [:]) { out, r in if !r.name.isEmpty && !r.kept.isEmpty { out[r.name] = r.kept } }
    }

    /// The shown values' names, sorted (the record's `plain`).
    var plain: [String] {
        let kept = vars
        return Set(rows.filter { $0.plain && kept[$0.name] != nil }.map(\.name)).sorted()
    }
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
    /// Every extension's forms, once each: the machine that still needs one first, else the newest node's, as an older
    /// node can describe a form as it was (0.4.17 sent the browser's without `open`, so it had no Sign-in page: EXT-164).
    static func all(_ nodes: [NodeInfo]) -> [ExtensionForm] {
        var out: [ExtensionForm] = []
        for n in nodes.sorted(by: { ($0.version ?? "").compare($1.version ?? "", options: .numeric) == .orderedDescending }) {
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
            .wholeMatch(of: /\/([a-z0-9_\-]+)\s+([a-z0-9_\-]+)(?:\s+([A-Za-z0-9_\-]+|"[^"]+"))?/) else { return nil }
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
    /// as the label field would, since that form has no field to fix it in. An agent's handle as shown, in quotes
    /// as /spawn takes it (`/grokbot add "Atlas [Grokbot]"`), is its handle's label: atlas-grokbot (MB-948).
    static func label(_ text: String, commands: [BoardCommand]) -> String? {
        guard let m = text.trimmingCharacters(in: .whitespacesAndNewlines)
                .wholeMatch(of: /\/([a-z0-9_\-]+)\s+([a-z0-9_\-]+)\s+([A-Za-z0-9_\-]+|"[^"]+")/),
              formVerb(String(m.1), String(m.2), commands) != nil else { return nil }
        let slug = String(m.3).lowercased().replacing(/[\[\]()"]/, with: "").replacing(/[^a-z0-9_]+/, with: "-")
            .trimmingCharacters(in: CharacterSet(charactersIn: "-"))
        return slug.isEmpty ? nil : slug
    }

    /// "/rota add work sk-ant-…": a form verb with more than a label after it, likely a key typed where it would be posted
    /// (loupe, channel 649 [116375]). The box keeps it, never sends it, and says this under it: the label as typed, never
    /// the rest. Nil for anything else: a form verb with only its label, or its label and a machine that has the form
    /// (`/rota add work studio`: core takes `label machine`, as the Mac does).
    static func keyInLine(_ text: String, forms: [ExtensionForm], commands: [BoardCommand] = [], nodes: [NodeInfo] = []) -> String? {
        let line = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let m = line.prefixMatch(of: /\/([a-z0-9_\-]+)\s+([a-z0-9_\-]+)\s+([A-Za-z0-9_\-]+|"[^"]+")\s+(\S+)/) else { return nil }
        let ext = String(m.1), verb = String(m.2)
        let named = formVerb(ext, verb, commands)
        guard ext != "secrets", ext != "secret", forms.contains(where: { $0.ext == ext }), named != nil || verb == "add" else { return nil }
        let machine = String(m.4)
        if m.output.0.endIndex == line.endIndex,
           nodes.contains(where: { n in
               n.machine.caseInsensitiveCompare(machine) == .orderedSame && (n.extensions ?? []).contains { e in
                   e.id == ext && (e.credentials ?? []).contains { named == nil || $0.id == named }
               }
           }) { return nil }
        return "Put the key in the form, not here: /\(ext) \(verb) \(m.3)"
    }

    /// The command as you type it: the box hands over once it names a form (an only one counts) and
    /// a space follows, so nothing after it is posted.
    static func ready(_ text: String, forms: [ExtensionForm], commands: [BoardCommand] = []) -> ExtensionForm? {
        guard text.hasSuffix(" ") || text.hasSuffix("\n"), let found = parse(text, forms: forms, commands: commands) else { return nil }
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: " ")
        let named = words.count == 3 || label(text, commands: commands) != nil
            || (words.count == 2 && formVerb(found.ext, String(words[1]), commands) != nil)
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

/// Signing an extension's account in from the app (MB-216; patchbay's shape, channel 2255 [3156]):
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
        /// Sign in yourself (EXT-156): the extension's pane to sign in in, on the form's machine, in place of `url`
        var pane: Pane? = nil
        /// the extension's words on a done sign-in (EXT-156: only the site's cookies were kept, say)
        var note: String? = nil

        /// Which of the extension's panes, and on what: {"session": "<id>"}.
        struct Pane: Codable, Hashable {
            let open: String
            var target: JSONValue = .object([:])
        }

        var finished: Bool { state == "done" || state == "failed" }
        /// waiting for Save in the pane: the code "save" finishes it
        var inPane: Bool { pane != nil && state == "code" }
    }

    /// The pane a sign-in answered with, as the panes open it: the form's extension, on the form's machine.
    static func paneRequest(_ s: State, form: ExtensionForm) -> PaneRequest? {
        guard let pane = s.pane else { return nil }
        return PaneRequest(ext: form.ext, open: pane.open, target: pane.target, machine: form.machine)
    }

    /// What Save sends as the sign-in's code (EXT-156 §3): the extension saves its session as the value.
    static let save = "save"

    /// The Sign-in page row's entry, as `start` takes it: an https link, without the whitespace around it; nil otherwise.
    static func start(_ typed: String) -> String? {
        let t = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard t.count <= 2048, let url = URL(string: t), url.scheme?.lowercased() == "https", url.host?.isEmpty == false else { return nil }
        return t
    }

    private static let missing = "This board can't sign extensions in yet."

    /// On the form's one machine: a sign-in names its nodes, and an account's comes down to one (channel 10562 [10822]).
    /// `start`: the https page Sign in yourself opens at (EXT-156).
    static func start(_ f: ExtensionForm, label: String, start: String? = nil, post: Int? = nil, api: API, ws: String) async throws -> State {
        try await VaultWrite.said(missing: missing) {
            try await BoardV1(api).signIn(f.ext, nodes: [f.machine], form: f.form.id, label: label, start: start, post: post, in: ws)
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

/// Where core's /oauth/callback sends the browser back once a sign-in comes back by redirect (MB-820):
/// `pointman://finish-sign-in#<token>`, or `?error=<words>` when it didn't work. Only the app's own sign-in window
/// (SignInWindow) takes it; one that reaches the app any other way is refused. The token is in the fragment, so it
/// stays out of logs.
enum FinishSignInLink {
    static func matches(_ url: URL) -> Bool { AppModel.schemes.contains(url.scheme ?? "") && url.host == "finish-sign-in" }

    static func token(in url: URL) -> String? {
        guard matches(url), let token = url.fragment,
              token.range(of: "^[A-Za-z0-9_-]{22,64}$", options: .regularExpression) != nil else { return nil }
        return token
    }

    static func error(in url: URL) -> String? {
        guard matches(url) else { return nil }
        return URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "error" }?.value
    }

    /// What the app says when one came some other way (Messages, Mail, Safari, a post).
    static let notFromPointman = "This sign-in link didn't come from Pointman. Start the sign-in from Pointman."
}

/// A sign-in that comes back by redirect (MB-820; boardsmith and shipwright, channel 32338 [32573]–[32640]) is given out
/// as this board's go link, `<board>/oauth/go/<hash>`, and only that opens in the system's sign-in window, never a
/// browser tab or a panel. Core 302s it to the provider's page it holds, the provider sends the window back to core's
/// callback, and core sends it back to `pointman://finish-sign-in#<token>`, so the token reaches only the sign-in this
/// app started. A link that leaked finishes nothing for whoever opens it (their token comes back in their own browser),
/// and no other page, a provider's link or an attacker's page that redirects to pointman://, is ever opened in the window.
/// The app then finishes it at once as you (FinishSignIn), and core refuses anyone but the person who started it.
@MainActor
enum SignInWindow {
    /// Whether `url` is this board's go link (`https://<board>/oauth/go/<64 hex>`), the only page the window opens.
    static func isSignIn(_ url: URL, board: URL?) -> Bool {
        guard let board, let host = url.host?.lowercased(), host == board.host?.lowercased(),
              url.scheme?.lowercased() == board.scheme?.lowercased(), url.port == board.port,
              url.query == nil, url.fragment == nil else { return false }
        return url.path.range(of: "^/oauth/go/[0-9a-f]{64}$", options: .regularExpression) != nil
    }

    struct Refused: LocalizedError {
        let words: String
        var errorDescription: String? { words }
    }

    /// Core says the go link isn't one of your own waiting sign-ins (MB-832), so nothing opens.
    struct NotYours: LocalizedError {
        var errorDescription: String? { SignInWindow.cantOpen }
    }

    static let cantOpen = "You can't open this sign-in link. It may be someone else's, or used, or expired. "
        + "Start your own sign-in from Pointman."

    /// Opens it in the sign-in window and finishes it as you once it comes back: the sign-in as core answers, or nil when
    /// you closed the window. Throws with what to say when it didn't work.
    static func run(_ url: URL, session: WebAuthenticationSession, model: AppModel) async throws -> ExtensionSignIn.State? {
        // someone else's go link would show you a real consent page for their sign-in: core says first (MB-832)
        guard let api = model.api, let ws = try await model.workspaceID(BoardV1(api)) else {
            throw Refused(words: "Sign in to your board in this app first, then start the sign-in again.")
        }
        guard try await BoardV1(api).checkSignIn(hash: url.lastPathComponent, in: ws) else { throw NotYours() }
        let back: URL
        do {
            back = try await session.authenticate(using: url, callbackURLScheme: "pointman")
        } catch {
            if error is CancellationError || (error as? ASWebAuthenticationSessionError)?.code == .canceledLogin { return nil }
            throw error
        }
        if let words = FinishSignInLink.error(in: back) { throw Refused(words: words) }
        guard let token = FinishSignInLink.token(in: back) else {
            throw Refused(words: "The sign-in didn't finish. Start it again from Pointman.")
        }
        return try await ExtensionSignIn.finish(token: token, api: api, ws: ws)
    }

    /// A sign-in opened from a link (a post, the health fix, a pane): run, and say how it went in the app's notice, or,
    /// when it wasn't yours to open, with one Close (signInRefusal).
    static func open(_ url: URL, session: WebAuthenticationSession, model: AppModel) async {
        do {
            guard let s = try await run(url, session: session, model: model) else { return }   // closed: nothing
            if s.state == "failed" {
                model.notice = s.error ?? "Couldn't finish this sign-in. Start it again from Pointman."
            } else {
                model.notice = s.item.map { "Signed in (\($0))" } ?? "Signed in"
            }
        } catch is NotYours {
            model.signInRefusal = cantOpen
        } catch {
            model.notice = LoadFailure(error).message
        }
    }
}

extension ExtensionSignIn.State {
    /// core's SignIn (an extension's own, an MCP server's, has no id). Its state as the word (`code`, `waiting`,
    /// `done`…), its item the secret's name.
    init?(_ s: Components.Schemas.SignIn?) {
        guard let s else { return nil }
        self.init(id: s.id ?? "", state: BoardV1.word(s.state, "STATE_") ?? "starting", url: s.url, prompt: s.prompt, item: s.secret.flatMap { $0.name ?? $0.id },
                  version: s.version.map(Int.init), error: s.error, code: s.code, waits: s.waits,
                  pane: s.pane.flatMap { p in p.open.map { Pane(open: $0, target: p.target.flatMap(V1Models.json) ?? .object([:])) } },
                  note: s.note)
    }
}
