import SwiftUI

/// An extension's command typed with a value it can't run without missing, or with no machine where it's on several and
/// the verb runs on one (EXT-197): the reply box asks, with a labelled field for each param it needs (the typed ones
/// filled in) and, when one needs choosing, the machines, online ones first. Run sends `/ext verb <words> <params>
/// <machine>` as the post core runs; Cancel drops it. A verb that opens a form opens that instead (ExtensionForms), and
/// with no device (an agent, the CLI) core's error says the line.
struct MachinePick: Identifiable, Hashable {
    struct Machine: Hashable, Identifiable {
        let name: String
        /// why it can't run it now (offline, the extension stopped there); nil: it can
        let why: String?
        var id: String { name }
    }
    struct Field: Hashable, Identifiable {
        let name: String
        /// the schema's title, else the name capitalised
        let label: String
        let hint: String?
        /// written over several lines (a checklist): Return starts a new line
        var lines = false
        var value = ""
        var id: String { name }
    }

    let ext: String
    let verb: String
    /// the other words typed (optional params), as typed
    var words: String
    /// the machines to choose from; empty: none needs choosing (one named, on one, or any will do)
    let machines: [Machine]
    var machine: String?
    /// each param it can't run without, the typed ones filled in
    var fields: [Field]
    var id: String { "\(ext) \(verb)" }

    /// The post it sends: the params asked for by name, so they land whatever was typed before them.
    var line: String {
        let more = fields.map { "\($0.name)=\(Self.quoted($0.value.trimmingCharacters(in: .whitespacesAndNewlines)))" }
        return (["/\(ext) \(verb)", words.trimmingCharacters(in: .whitespaces)] + more + [machine ?? ""])
            .filter { !$0.isEmpty }.joined(separator: " ")
    }

    var ready: Bool {
        (machines.isEmpty || machines.contains { $0.name == machine && $0.why == nil })
            && fields.allSatisfy { !$0.value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    }

    /// The typed command, if it's one to ask about: nil sends it as it is.
    static func needed(_ text: String, commands: [BoardCommand], nodes: [NodeInfo], last: String? = nil) -> MachinePick? {
        let tokens = words(text.trimmingCharacters(in: .whitespacesAndNewlines))
        guard tokens.count >= 2, tokens[0].hasPrefix("/"),
              let cmd = commands.first(where: { $0.name == tokens[0].dropFirst() && $0.extensionID != nil }),
              let verb = cmd.verbs?.first(where: { $0.name == tokens[1] }), verb.form == nil else { return nil }
        let names = cmd.args.first(where: { $0.name == "machine" })?.choices ?? []
        var typed = Array(tokens.dropFirst(2))
        let named = typed.last.flatMap { names.contains($0) ? $0 : nil }
        if named != nil { typed.removeLast() }
        // core's _params: `name=value` by name, loose words fill the others in the menu's order, the last taking the rest
        let params = cmd.args.filter { $0.name != "verb" && $0.name != "machine" && ($0.verbs?.contains(verb.name) ?? true) }
        let required = Set(verb.required ?? [])
        var given: [String: String] = [:], words: [String] = [], loose: [String] = []
        for w in typed {
            let key = String(w.prefix { $0 != "=" })
            if w.contains("="), params.contains(where: { $0.name == key }) {
                if required.contains(key) { given[key] = unquoted(String(w.dropFirst(key.count + 1))) } else { words.append(w) }
            } else { loose.append(w) }
        }
        let free = params.filter { p in !words.contains { $0.hasPrefix("\(p.name)=") } && given[p.name] == nil }
        for (i, p) in free.enumerated() where i < loose.count {
            let w = i == free.count - 1 ? loose[i...] : loose[i...i]
            if required.contains(p.name) { given[p.name] = w.map(unquoted).joined(separator: " ") } else { words += w }
        }
        if free.isEmpty { words += loose }                  // extra words: core says so
        let fields = params.filter { required.contains($0.name) }.map {
            Field(name: $0.name, label: $0.title ?? label($0.name), hint: $0.hint, lines: $0.lines ?? false,
                  value: given[$0.name] ?? "")
        }
        let ask = verb.machines == "one" && names.count > 1 && named == nil
        guard ask || fields.contains(where: { $0.value.isEmpty }) else { return nil }
        let all = ask ? names.map { Machine(name: $0, why: why(cmd.extensionID ?? cmd.name, on: $0, nodes: nodes)) } : []
        let sorted = all.filter { $0.why == nil } + all.filter { $0.why != nil }
        let pick = sorted.first { $0.name == last && $0.why == nil } ?? sorted.first { $0.why == nil }
        return MachinePick(ext: String(tokens[0].dropFirst()), verb: verb.name, words: words.joined(separator: " "),
                           machines: sorted, machine: named ?? pick?.name, fields: fields)
    }

    /// A param's label when its schema has no title: `page_url` → "Page URL".
    static func label(_ name: String) -> String {
        let words = name.split(separator: "_").map { ["url", "id", "api", "ssh"].contains($0) ? $0.uppercased() : String($0) }
            .joined(separator: " ")
        return words.prefix(1).uppercased() + words.dropFirst()
    }

    /// Why a machine can't run the extension's command now, from its nodes; nil: it can.
    static func why(_ ext: String, on machine: String, nodes: [NodeInfo]) -> String? {
        let mine = nodes.filter { $0.machine == machine }
        guard let up = mine.first(where: \.online) else {
            return mine.isEmpty ? "offline" : "offline · last seen \(Fmt.ago(mine.compactMap(\.lastSeen).max()))"
        }
        let state = mine.filter(\.online).lazy.compactMap { $0.extensions?.first { $0.id == ext }?.state }.first ?? up.extensions?
            .first { $0.id == ext }?.state
        guard let state, state != "running" else { return nil }
        return "\(ext) is \(state) there"
    }

    /// Words as core's shlex reads them: plain characters and quoted runs up to a space, quotes kept (`k="f g"` is one).
    static func words(_ text: String) -> [String] {
        text.matches(of: /(?:"[^"]*"?|'[^']*'?|[^\s"']+)+/).map { String($0.output) }
    }

    static func unquoted(_ word: String) -> String {
        guard word.count >= 2, let q = word.first, q == "\"" || q == "'", word.last == q else { return word }
        return String(word.dropFirst().dropLast())
    }

    static func quoted(_ value: String) -> String {
        value.contains(where: { $0.isWhitespace || $0 == "'" || $0 == "\"" })
            ? "\"" + value.replacingOccurrences(of: "\"", with: "'") + "\"" : value
    }

    // MARK: the machine last used for each extension's verb, on this device

    private static let key = "machinePicks.last"
    static func last(_ ext: String, _ verb: String, defaults: UserDefaults = .standard) -> String? {
        (defaults.dictionary(forKey: key) as? [String: String])?["\(ext) \(verb)"]
    }
    static func keep(_ pick: MachinePick, defaults: UserDefaults = .standard) {
        var all = (defaults.dictionary(forKey: key) as? [String: String]) ?? [:]
        all[pick.id] = pick.machine
        defaults.set(all, forKey: key)
    }
}

extension AppModel {
    /// The reply box's text, if it's an extension's command that needs a value or its machine asked for (MachinePick).
    func machinePick(_ text: String) -> MachinePick? {
        let w = MachinePick.words(text)
        guard w.count >= 2 else { return nil }
        return MachinePick.needed(text, commands: boardCommands, nodes: nodes ?? [],
                                  last: MachinePick.last(String(w[0].dropFirst()), w[1]))
    }
}

/// The picker, as the phone's sheets go (Reminders' new item): Cancel and Run in its bar under the command, a labelled
/// field for each param it needs, then the machines when one needs choosing. ↑↓ choose a machine, Return runs (⌘↩ in
/// a field of several lines), Esc cancels.
struct MachinePickSheet: View {
    @State var pick: MachinePick
    let run: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @FocusState private var field: String?

    var body: some View {
        NavigationStack {
            Form {
                ForEach($pick.fields) { $f in
                    Section(f.label) {
                        TextField(f.label, text: $f.value, prompt: Text(f.hint ?? f.label), axis: f.lines ? .vertical : .horizontal)
                            .lineLimit(f.lines ? 3...8 : 1...1)
                            .focused($field, equals: f.name)
                            .onSubmit(go)
                            .accessibilityIdentifier("machinePick.field.\(f.name)")
                    }
                }
                if !pick.words.isEmpty || field == "" {
                    Section("Other words") {
                        TextField("Other words", text: $pick.words).font(.body.monospaced())
                            .focused($field, equals: "").onSubmit(go)
                    }
                }
                if !pick.machines.isEmpty {
                    Section("Machine") {
                        ForEach(pick.machines) { m in
                            Button { pick.machine = m.name } label: {
                                HStack(spacing: 8) {
                                    MachineDot(online: m.why == nil, size: 8)
                                    Text(m.name).lineLimit(1).layoutPriority(1)
                                    Spacer()
                                    if let why = m.why { Text(why).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                                    if pick.machine == m.name { Image(systemName: "checkmark").foregroundStyle(Tone.highlight) }
                                }
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(m.why != nil)
                            .opacity(m.why == nil ? 1 : 0.5)
                            .accessibilityIdentifier("machinePick.\(m.name)")
                        }
                    }
                }
            }
            .navigationTitle("/\(pick.ext) \(pick.verb)")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                }
                ToolbarItem(placement: .confirmationAction) {
                    // Return in a field of several lines is a new line, even from a hardware keyboard: ⌘↩ runs there
                    Button("Run", action: go).fontWeight(.semibold).keyboardShortcut(inLines ? nil : .defaultAction)
                        .disabled(!pick.ready)
                        .accessibilityIdentifier("machinePickRun")
                }
            }
            .background { Button("", action: go).keyboardShortcut(.return, modifiers: .command).opacity(0) }
        }
        #if os(macOS)
        .frame(width: 420, height: 420)
        #else
        .presentationDetents([.medium, .large])
        #endif
        .onKeyPress(.downArrow) { move(1) }
        .onKeyPress(.upArrow) { move(-1) }
        .onAppear { field = pick.fields.first { $0.value.isEmpty }?.name }
    }

    private var inLines: Bool { pick.fields.contains { $0.lines && $0.name == field } }

    private func move(_ by: Int) -> KeyPress.Result {
        let up = pick.machines.filter { $0.why == nil }.map(\.name)
        guard !up.isEmpty, !inLines else { return .ignored }     // ↑↓ move the cursor in a field of several lines
        let i = pick.machine.flatMap(up.firstIndex(of:)) ?? -by
        pick.machine = up[(i + by + up.count) % up.count]
        return .handled
    }

    private func go() {
        guard pick.ready else { return }
        MachinePick.keep(pick)
        run(pick.line)
        dismiss()
    }
}
