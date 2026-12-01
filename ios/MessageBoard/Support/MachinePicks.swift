import SwiftUI

/// An extension's command typed without a machine, where it's on several and the verb runs on one (EXT-197): the
/// reply box asks which, with the words typed, a field for each param it can't run without, and the machines, online
/// ones first. Return sends `/ext verb <words> <params> <machine>` as the post core runs; Esc cancels. A verb that
/// opens a form opens that instead (ExtensionForms), and with no device (an agent, the CLI) core's error says the line.
struct MachinePick: Identifiable, Hashable {
    struct Machine: Hashable, Identifiable {
        let name: String
        /// why it can't run it now (offline, the extension stopped there); nil: it can
        let why: String?
        var id: String { name }
    }
    struct Field: Hashable, Identifiable {
        let name: String
        let hint: String?
        var value = ""
        var id: String { name }
    }

    let ext: String
    let verb: String
    /// what was typed after the verb, as typed
    var words: String
    let machines: [Machine]
    var machine: String?
    var missing: [Field]
    var id: String { "\(ext) \(verb)" }

    /// The post it sends: missing params by name, so they land whatever was typed before them.
    var line: String {
        let more = missing.map { "\($0.name)=\(Self.quoted($0.value.trimmingCharacters(in: .whitespaces)))" }
        return (["/\(ext) \(verb)", words.trimmingCharacters(in: .whitespaces)] + more + [machine ?? ""])
            .filter { !$0.isEmpty }.joined(separator: " ")
    }

    var ready: Bool {
        machines.contains { $0.name == machine && $0.why == nil }
            && missing.allSatisfy { !$0.value.trimmingCharacters(in: .whitespaces).isEmpty }
    }

    /// The typed command, if it's one to ask about: nil sends it as it is.
    static func needed(_ text: String, commands: [BoardCommand], nodes: [NodeInfo], last: String? = nil) -> MachinePick? {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let tokens = words(t)
        guard tokens.count >= 2, tokens[0].hasPrefix("/"),
              let cmd = commands.first(where: { $0.name == tokens[0].dropFirst() && $0.extensionID != nil }),
              let verb = cmd.verbs?.first(where: { $0.name == tokens[1] }), verb.form == nil, verb.machines == "one",
              let names = cmd.args.first(where: { $0.name == "machine" })?.choices, names.count > 1,
              !names.contains(tokens.last!) else { return nil }
        let typed = Array(tokens.dropFirst(2))
        // the verb's params in the menu's order: loose words fill them in turn, `name=value` by name (core's _params)
        let params = cmd.args.filter { $0.name != "verb" && $0.name != "machine" && ($0.verbs?.contains(verb.name) ?? true) }
        let named = Set(typed.filter { $0.contains("=") }.map { String($0.prefix { $0 != "=" }) }
            .filter { n in params.contains { $0.name == n } })
        let loose = typed.filter { w in !named.contains(where: { w.hasPrefix("\($0)=") }) }.count
        let free = params.map(\.name).filter { !named.contains($0) }
        let filled = Set(named).union(free.prefix(loose))
        let missing = (verb.required ?? []).filter { !filled.contains($0) }
            .map { n in Field(name: n, hint: params.first { $0.name == n }?.hint) }
        let all = names.map { Machine(name: $0, why: why(cmd.extensionID ?? cmd.name, on: $0, nodes: nodes)) }
        let sorted = all.filter { $0.why == nil } + all.filter { $0.why != nil }
        let pick = sorted.first { $0.name == last && $0.why == nil } ?? sorted.first { $0.why == nil }
        let rest = t.dropFirst(tokens[0].count).trimmingCharacters(in: .whitespaces).dropFirst(tokens[1].count)
        return MachinePick(ext: String(tokens[0].dropFirst()), verb: verb.name, words: rest.trimmingCharacters(in: .whitespaces), machines: sorted,
                           machine: pick?.name, missing: missing)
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

    /// Words as core's shlex reads them: a quoted run is one word, quotes kept.
    static func words(_ text: String) -> [String] {
        text.matches(of: /"[^"]*"?|'[^']*'?|\S+/).map { String($0.output) }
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
    /// The reply box's text, if it's an extension's command that needs its machine asked for (MachinePick).
    func machinePick(_ text: String) -> MachinePick? {
        let w = MachinePick.words(text)
        guard w.count >= 2 else { return nil }
        return MachinePick.needed(text, commands: boardCommands, nodes: nodes ?? [],
                                  last: MachinePick.last(String(w[0].dropFirst()), w[1]))
    }
}

/// The picker: the words typed (editable), a field for each missing param, the machines. ↑↓ choose, Return runs, Esc
/// cancels. A sheet on the phone and over the Mac's window.
struct MachinePickSheet: View {
    @State var pick: MachinePick
    let run: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @FocusState private var field: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("/\(pick.ext) \(pick.verb)").font(.headline)
            TextField("Words", text: $pick.words, prompt: Text("its words"))
                .textFieldStyle(.roundedBorder).font(.body.monospaced())
                .focused($field, equals: "")
                .onSubmit(go)
                .accessibilityIdentifier("machinePickWords")
            ForEach($pick.missing) { $f in
                VStack(alignment: .leading, spacing: 4) {
                    Text(f.name).font(.caption).foregroundStyle(.secondary)
                    TextField(f.name, text: $f.value, prompt: Text(f.hint ?? f.name))
                        .textFieldStyle(.roundedBorder)
                        .focused($field, equals: f.name)
                        .onSubmit(go)
                }
            }
            Text("Which machine?").font(.caption).foregroundStyle(.secondary)
            VStack(spacing: 2) {
                ForEach(pick.machines) { m in
                    Button { pick.machine = m.name } label: {
                        HStack(spacing: 8) {
                            MachineDot(online: m.why == nil, size: 8)
                            Text(m.name).lineLimit(1).layoutPriority(1)
                            Spacer()
                            if let why = m.why { Text(why).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                            if pick.machine == m.name { Image(systemName: "checkmark").foregroundStyle(Tone.highlight) }
                        }
                        .padding(.horizontal, 10).padding(.vertical, 8)
                        .background(pick.machine == m.name ? Color.secondary.opacity(0.15) : .clear,
                                    in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(m.why != nil)
                    .opacity(m.why == nil ? 1 : 0.5)
                    .accessibilityIdentifier("machinePick.\(m.name)")
                }
            }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Run", action: go).keyboardShortcut(.defaultAction).disabled(!pick.ready)
                    .accessibilityIdentifier("machinePickRun")
            }
        }
        .padding(20)
        #if os(macOS)
        .frame(width: 420)
        #else
        .presentationDetents([.medium, .large])
        #endif
        .onKeyPress(.downArrow) { move(1) }
        .onKeyPress(.upArrow) { move(-1) }
        .onAppear { field = pick.missing.first?.name ?? "" }
    }

    private func move(_ by: Int) -> KeyPress.Result {
        let up = pick.machines.filter { $0.why == nil }.map(\.name)
        guard !up.isEmpty else { return .ignored }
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
