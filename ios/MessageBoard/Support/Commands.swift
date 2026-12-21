import SwiftUI

/// While a post starts with "/": the commands it can be (from the board, so a new one needs no app
/// update), then, once one is picked, its usage with the argument being typed picked out and what
/// that argument can be right now: agent types, machines, that machine's folders, agents to
/// despawn. A flag not given yet (/spawn's `--profile`) is offered after the first argument, and
/// /spawn's agent profiles after it are rows with their descriptions (MB-403). On the Mac, Tab takes
/// the first. Shared by both apps.
struct CommandSuggestions: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    @Binding var text: String
    @State private var commands: [BoardCommand]?
    @State private var loadedAt = Date.distantPast
    @State private var harnessCards = MarketplaceStore()
    /// how tall the list of commands gets before it scrolls: four and a half rows
    @ScaledMetric(relativeTo: .subheadline) private var listCap: CGFloat = 260
    /// where the list ends on screen: on a short screen (the iPhone Duo's closed one, 678 pt) four and a half rows above
    /// the keyboard pushed the whole page past it, its title off the top (MB-1175)
    @State private var bottom: CGFloat = .infinity
    /// the reply box under the list, and the gap above it
    @ScaledMetric(relativeTo: .body) private var boxRoom: CGFloat = 56

    /// The list's height before it scrolls: four and a half rows, less on a screen without room for them above the reply
    /// box, so `keep` stays on screen above it: a thread's title bar, the header pinned under it and its Also show in
    /// channel row (about 170 pt on the Duo), or a channel's title bar and a few posts. Its end is where it's drawn, or
    /// above the keyboard by the reply box's room, whichever is higher: once the page is pushed past the keyboard, where
    /// it's drawn is too low. Never under about a row and a half.
    static func cap(_ listCap: CGFloat, bottom: CGFloat, keyboardTop: CGFloat = .infinity, boxRoom: CGFloat = 56,
                    keep: CGFloat = 180) -> CGFloat {
        min(listCap, 300, max(88, min(bottom, keyboardTop - boxRoom) - keep))
    }

    /// the keyboard's top on screen, followed from before the list shows (the keyboard is up by then)
    private var keyboardTop: CGFloat {
        #if os(iOS)
        KeyboardEdge.shared.top
        #else
        .infinity
        #endif
    }

    private var typing: CommandInput.Typing? { CommandInput.typing(text, commands: commands ?? []) }
    /// the workspace's agent profiles, /spawn's rows
    private var allProfiles: [AgentProfile] { ExtensionList.profiles(model.extensions) }

    var body: some View {
        VStack(spacing: 0) {
            Color.clear.frame(height: 0)      // always there, so the loading below runs before "/"
            switch typing {
            case .name(let prefix):
                let shown = (commands ?? []).filter { prefix.isEmpty || $0.name.hasPrefix(prefix) }
                if !shown.isEmpty {
                    let rows = VStack(spacing: 0) {
                        // by place, not name: two entries sharing a name drew as copies of one (patchbay, 2255 [4170])
                        ForEach(Array(shown.enumerated()), id: \.offset) { i, cmd in
                            commandRow(cmd)
                            if i < shown.count - 1 { Divider().padding(.leading, 10) }
                        }
                    }
                    Group {
                        // above the keyboard every command was taller than the room: the list ran up under the
                        // bars and pushed the reply box below the keyboard (iobugs, channel 7376). As tall as its
                        // rows up to a few, then it scrolls, as @'s list does
                        UpTo(most: Self.cap(listCap, bottom: bottom, keyboardTop: keyboardTop, boxRoom: boxRoom)) { ScrollView { rows }.scrollBounceBehavior(.basedOnSize) }
                    }
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    .accessibilityIdentifier("command-suggestions")
                }
            case .arg(let cmd, let index, let partial, let earlier):
                argHelp(cmd, index: index, partial: partial, earlier: earlier,
                        profiles: CommandInput.profiles(cmd, index: index, partial: partial, in: allProfiles),
                        flags: CommandInput.flags(cmd, index: index, partial: partial, earlier: earlier))
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            case .flag(let cmd, let partial, let earlier):
                let flags = CommandInput.flags(cmd, index: cmd.args.count, partial: partial, earlier: earlier)
                if !flags.isEmpty {
                    argHelp(cmd, index: cmd.args.count, partial: partial, earlier: earlier, profiles: [], flags: flags)
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                }
            case nil:
                EmptyView()
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).maxY } action: { bottom = $0 }
        #if os(iOS)
        .onAppear { _ = KeyboardEdge.shared }     // following the keyboard from before it comes up
        #endif
        .task(id: text.hasPrefix("/")) {     // on "/" if never loaded or gone stale (machines come and go)
            // what the app has from the last "/", at once; asked again only when "/" is typed, not for
            // each channel opened (it was three requests a click, MB-311)
            if commands == nil, let kept = model.commandMenu { commands = kept }
            if text.hasPrefix("/") || commands == nil, Date().timeIntervalSince(max(loadedAt, model.commandMenuAt)) > 30 { await load() }
        }
    }

    /// /secrets, in core's menu's place, as TYPES-8's commands have it (docs/dev/commands.json). `add NAME` is the vault's
    /// form (Support/Secrets.swift), so a value is never posted, only its pointer; `share NAME` posts the pointer of one
    /// stored already, the chip a tap reveals and copies (channel 649 [15747]); `list`, `get`, `update`, `revoke` and
    /// `reveal` are the typed calls, run for you only. The names come from the vault; for update's `--access-add`, the
    /// people and agents who don't have it yet (most recently seen first), and for `--access-remove`, those who do.
    static func secrets(vault: [VaultItem] = [], members: [Member] = []) -> BoardCommand {
        let live = vault.filter { $0.revokedAt == nil }
        let names = live.map(\.name)
        let recent = members.sorted { ($0.lastSeen ?? 0) > ($1.lastSeen ?? 0) }.map(\.handle)
        var add: [String: [String]] = [:], remove: [String: [String]] = [:]
        for item in live {
            let has = item.access.map { $0.hasPrefix("@") ? String($0.dropFirst()) : $0 }
            let lowered = Set(has.map { $0.lowercased() })
            add["update \(item.name)"] = recent.filter { !lowered.contains($0.lowercased()) }.map { "@\($0)" }
            remove["update \(item.name)"] = has.map { "@\($0)" }
        }
        var access = BoardCommand.Arg(name: "access-add", hint: "@ an agent or a person to let use it", choices: nil, optional: true,
                                      rest: nil, prefixes: nil, choicesBy: .init(arg: "action name", values: add))
        access.flag = "--access-add"
        var unaccess = BoardCommand.Arg(name: "access-remove", hint: "@ one who has it", choices: nil, optional: true, rest: nil,
                                        prefixes: nil, choicesBy: .init(arg: "action name", values: remove))
        unaccess.flag = "--access-remove"
        return BoardCommand(
            name: "secrets",
            usage: "/secrets list [flags] · /secrets get <secret> [flags] · /secrets update <secret> [flags] · /secrets revoke <secret> [flags]"
                + " · /secrets reveal <secret> --signed <Signed> · /secrets ask <secret> --why <text> --channel <channel id>"
                + " · /secrets add <name> pointman://secret/<name> · /secrets share <name>",
            summary: "The vault: a value is sealed on your device and only its pointer is sent (the apps' form, or "
                + "`pointman secrets add`); share posts one's pointer in the channel again, to reveal and copy",
            args: [.init(name: "action", hint: nil, choices: ["list", "get", "update", "revoke", "reveal", "ask", "add", "share"], optional: nil,
                         rest: nil, prefixes: nil, choicesBy: nil),
                   .init(name: "name", hint: "its name, like GRAFANA_API_KEY", choices: nil, optional: nil, rest: nil, prefixes: nil,
                         choicesBy: .init(arg: "action", values: ["share": names, "get": names, "update": names, "revoke": names,
                                                                 "reveal": names])),
                   access, unaccess])
    }

    private func commandRow(_ cmd: BoardCommand) -> some View {
        Button { text = "/\(cmd.name) " } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(cmd.usage).font(.mono(.subheadline).weight(.semibold))
                Text(cmd.summary).font(.caption).foregroundStyle(.secondary).lineLimit(2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10).padding(.vertical, 7)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("command-\(cmd.name)")
    }

    /// `index` past the arguments: only `flags` are left.
    private func argHelp(_ cmd: BoardCommand, index: Int, partial: String, earlier: [String: String],
                         profiles: [AgentProfile], flags: [BoardCommand.Arg]) -> some View {
        let arg = cmd.args.indices.contains(index) ? cmd.args[index] : nil
        let choices = arg.map {
            CommandInput.choices(for: $0, partial: partial, earlier: earlier, except: CommandInput.profileWords(cmd, index: index, allProfiles),
                                 within: CommandInput.profileHarnesses(cmd, index: index, earlier: earlier, allProfiles))
        } ?? []
        let harnesses = choices.compactMap {
            CommandInput.harnessExtension($0, arg: arg?.name, in: cmd, catalogue: model.extensions ?? [])
        }
        // a flag's start typed ("--pr"), or past the arguments: the flag is what's being typed
        let flagTyped = arg == nil || (!partial.isEmpty && !flags.isEmpty && choices.isEmpty && profiles.isEmpty)
        let current = flagTyped ? cmd.args.indices.filter { i in flags.contains { $0.name == cmd.args[i].name } } : [index]
        return VStack(alignment: .leading, spacing: 6) {
            Text(usage(cmd, current: current)).font(.mono(.subheadline))
            if !choices.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(choices, id: \.self) { choice in
                            Button { pick(choice, cmd: cmd, index: index) } label: {
                                HStack(spacing: 5) {
                                    if let ext = CommandInput.harnessExtension(choice, arg: arg?.name, in: cmd,
                                                                             catalogue: model.extensions ?? []) {
                                        ExtensionIcon(ext, card: harnessCards.card(for: ext), size: 16)
                                    }
                                    Text(CommandInput.label(choice)).font(.subheadline)
                                }
                                .padding(.horizontal, 10).padding(.vertical, 5)
                                .background(Color.accentColor.opacity(Fill.chip), in: Capsule())
                            }
                            .buttonStyle(.plain)
                            .help(choice)
                            .accessibilityLabel(choice)
                            .accessibilityIdentifier("command-choice-\(choice)")
                            .contextMenu { opening(CommandInput.ref(choice, arg: arg?.name, in: cmd)) }
                        }
                    }
                }
            }
            if !profiles.isEmpty {
                profileRows(profiles, cmd: cmd, index: index)
            }
            if choices.isEmpty, profiles.isEmpty, !flagTyped, let arg {
                if let hint = arg.hint ?? (arg.optional == true ? "optional: send without it" : nil) {
                    Text(hint).font(.caption).foregroundStyle(.secondary)
                } else if arg.choices != nil {
                    Text(partial.isEmpty ? "none right now" : "no \(arg.name) matches “\(partial)”")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            if !flags.isEmpty {
                flagRows(flags)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 10).padding(.vertical, 8)
        // Only the harness/model chips on screen need catalogue cards; the composer exists even before "/".
        .task(id: harnesses) {
            guard !harnesses.isEmpty else { return }
            await harnessCards.loadOwned(harnesses)
        }
    }

    /// After /spawn's `--profile`: the agent profiles, each its id, what it runs in and its description; a tap puts its id in.
    private func profileRows(_ profiles: [AgentProfile], cmd: BoardCommand, index: Int) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Agent profiles").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                .padding(.bottom, 2)
            ForEach(profiles, id: \.id) { p in
                Button { pick(p.id, cmd: cmd, index: index) } label: {
                    VStack(alignment: .leading, spacing: 1) {
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Text(p.id).font(.mono(.subheadline).weight(.semibold))
                            if let runs = ExtensionList.runsIn(p, catalogue: model.extensions ?? []) {
                                Text(runs).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                            }
                        }
                        if let about = p.description {
                            Text(about).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                        }
                    }
                    .padding(.vertical, 5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel([p.id, p.description].compactMap { $0 }.joined(separator: ": "))
                .accessibilityIdentifier("command-profile-\(p.id)")
                .contextMenu { opening((p.id, Ref.ext(p.id))) }      // the profile is an extension: its page
            }
        }
    }

    /// Flags that can come next: each its word as a chip (`--profile`) and what it's for; a tap puts it in.
    private func flagRows(_ flags: [BoardCommand.Arg]) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(flags, id: \.name) { f in
                Button { text = CommandInput.naming(f, in: text) } label: {
                    HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                        Text(f.flag ?? "").font(.mono(.subheadline))
                            .padding(.horizontal, 10).padding(.vertical, 5)
                            .background(Color.accentColor.opacity(Fill.chip), in: Capsule())
                        if let hint = f.hint {
                            Text(hint).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                        }
                        Spacer(minLength: 0)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel([f.flag, f.hint].compactMap { $0 }.joined(separator: ": "))
                .accessibilityIdentifier("command-flag-\(f.name)")
            }
        }
    }

    /// The usage line with the arguments being typed in the accent colour and bold: a flag's two words
    /// (`[--profile <profile>]`) as one.
    private func usage(_ cmd: BoardCommand, current: [Int]) -> AttributedString {
        var first: [Int] = [], word = 1                  // each argument's first word in it
        for a in cmd.args { first.append(word); word += a.flag == nil ? 1 : 2 }
        let lit = Set(current.flatMap { i in first[i]..<first[i] + (cmd.args[i].flag == nil ? 1 : 2) })
        var out = AttributedString()
        for (i, word) in cmd.usage.split(separator: " ").enumerated() {
            var part = AttributedString((i == 0 ? "" : " ") + word)
            if lit.contains(i) {
                part.foregroundColor = .accentColor
                part.font = .mono(.subheadline).weight(.bold)
            } else if i > 0 {
                part.foregroundColor = .secondary
            }
            out += part
        }
        return out
    }

    /// A choice that names an object (MB-660): a tap still types it, as a picker's should, and its menu (right-click,
    /// or a long press) opens it.
    @ViewBuilder private func opening(_ ref: (title: String, url: URL)?) -> some View {
        if let ref {
            Button { openURL(ref.url) } label: { Label("Open \(ref.title)", systemImage: "arrow.up.right.square") }
        }
    }

    /// Put a choice in for the argument being typed, then a space for the next one.
    private func pick(_ choice: String, cmd: BoardCommand, index: Int) {
        text = CommandInput.picking(choice, in: text, cmd: cmd, index: index)
    }

    private func load() async {
        guard let api = model.api, let got = try? await api.commands() else { return }
        let vault = (try? await api.vault()) ?? []                     // its names, for /secrets allow|disallow
        if model.extensions == nil { await model.refreshExtensions() }  // /spawn's profiles, with their descriptions
        commands = CommandInput.merged(got.filter { $0.name != "secrets" } + [Self.secrets(vault: vault, members: model.members)],
                                       with: ExtensionForms.commands(model.extensionForms))   // the app's own: add is never posted
        model.boardCommands = got
        model.commandMenu = commands
        loadedAt = Date()
        model.commandMenuAt = loadedAt
    }
}

/// The admin commands as slash commands (MB-224; James, channel 2318 [3152]; core's half d2acab2):
/// /member, /token, /machine and /pair, for a workspace's owners and admins. They're run as you
/// through core (POST …/commands/run) and never posted: the answer, which can hold a new token or a
/// pairing link, shows in a sheet for you only (PrivateCommandSheet).
enum PrivateCommands {
    /// core marks them private; these are, too, before the "/" menu has loaded
    static let known: Set<String> = ["member", "token", "machine", "pair"]

    /// The private command a reply box's text is, or nil to post it as usual (`/secrets share`, whose post is its chip).
    static func name(_ text: String, commands: [BoardCommand]) -> String? {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard t.hasPrefix("/"), !SecretPointers.isShare(t),
              let word = t.dropFirst().split(whereSeparator: \.isWhitespace).first?.lowercased()
        else { return nil }
        return commands.first(where: { $0.name == word })?.isPrivate == true || known.contains(word) ? word : nil
    }

    /// What Copy takes from an answer: its first `code`, the new token or pairing link.
    static func copyable(_ reply: String) -> String? {
        reply.firstMatch(of: /`([^`\n]+)`/).map { String($0.1) }
    }
}

/// A private command to run: the whole line, as typed, and the channel it was typed in.
struct PrivateRun: Identifiable {
    let id = UUID()
    let text: String
    let name: String
    var channel: Int? = nil
}

/// A private command's answer, for you only. It runs once as the sheet opens; Copy takes the token
/// or link it gives, and a fenced command has its own Copy.
struct PrivateCommandSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let run: PrivateRun
    @State var reply: String? = nil
    @State var problem: String? = nil
    @State private var asked = false
    /// `/secrets get NAME`: the secret whose chip is the whole answer
    private var secret: String? { SecretPointers.gotName(run.text) }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: Space.m) {
                    Text(run.text).font(.mono(.callout)).foregroundStyle(.secondary).textSelection(.enabled)
                    if let secret {
                        // `/secrets get NAME`: its chip at once, to reveal and copy; core's typed get isn't run (MB-1155)
                        SecretChip(name: secret).accessibilityIdentifier("command-secret")
                    } else if let reply {
                        ForEach(Array(PostSegments.split(reply).enumerated()), id: \.offset) { _, part in
                            switch part {
                            case .text(let text): MessageText(text: text)
                            case .table(let table): PostTable(table: table)
                            case .code(let code): PostCode(code: code)
                            }
                        }
                        .accessibilityIdentifier("command-reply")
                    } else if let problem {
                        Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.needsYou)
                    } else {
                        MarkLoader().frame(maxWidth: .infinity)
                    }
                    Text("Only you see this. It isn't posted.").font(.footnote).foregroundStyle(.secondary)
                }
                .padding()
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .navigationTitle("/\(run.name)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
                if let value = reply.flatMap(PrivateCommands.copyable) {
                    ToolbarItem(placement: .primaryAction) {
                        Button("Copy") { copy(value) }.accessibilityIdentifier("command-copy")
                    }
                }
            }
        }
        .task { await go() }
    }

    /// Once: a second run could make a second token.
    private func go() async {
        guard secret == nil, !asked, reply == nil, problem == nil, let api = model.api else { return }
        asked = true
        do { reply = try await api.runCommand(run.text, channel: run.channel) } catch { problem = LoadFailure(error).message }
    }

    private func copy(_ value: String) {
        UIPasteboard.general.string = value
        model.notice = "Copied"
    }
}

/// Reading what's typed after "/" (shared, and tested): which argument is being typed, what's been
/// given before it, and which choices to offer for it.
enum CommandInput {
    /// The command word so far, or a command and the argument being typed, with the earlier
    /// arguments' values by name (a folder's choices depend on the machine).
    enum Typing: Equatable {
        case name(String)
        case arg(BoardCommand, index: Int, partial: String, earlier: [String: String])
        /// past its arguments: only a flag not given yet (`--profile`) can come
        case flag(BoardCommand, partial: String, earlier: [String: String])
    }

    static let shown = 5

    static func typing(_ text: String, commands: [BoardCommand]) -> Typing? {
        guard text.hasPrefix("/"), !text.contains("\n") else { return nil }
        let words = text.dropFirst().split(separator: " ", omittingEmptySubsequences: false).map(String.init)
        guard words.count > 1 else { return .name(words.first?.lowercased() ?? "") }
        guard var cmd = commands.first(where: { $0.name == words[0].lowercased() }) else { return nil }
        var typed = Array(words.dropFirst())                // the arguments so far; the last is being typed
        if cmd.verbs != nil, typed.count > 1 { cmd = forVerb(cmd, verb: typed[0]) }   // /rota usage: that verb's own
        // a flag and its value (`--profile loupe`) can come after any argument: taken out first, the rest read as before
        var flagged: [String: String] = [:], value: (index: Int, partial: String)? = nil
        var k = 1
        while k < typed.count - 1 {
            guard let f = cmd.args.firstIndex(where: { $0.flag != nil && $0.flag?.lowercased() == typed[k].lowercased() })
            else { k += 1; continue }
            if k + 1 == typed.count - 1 { value = (f, typed[k + 1]) } else { flagged[cmd.args[f].name] = typed[k + 1] }
            typed.removeSubrange(k...k + 1)
        }
        if value != nil { typed.append("") }               // the words before it, read as if a space followed them
        let at = cmd.args.indices.filter { cmd.args[$0].flag == nil }
        let flagsLeft = cmd.args.contains { $0.flag != nil && flagged[$0.name] == nil }
        var (index, partial, earlier) = reading(typed, at.map { cmd.args[$0] }, more: flagsLeft)
        earlier.merge(flagged) { mine, _ in mine }
        if let value { return .arg(cmd, index: value.index, partial: value.partial, earlier: earlier) }
        if index < at.count { return .arg(cmd, index: at[index], partial: partial, earlier: earlier) }
        return index == at.count && flagsLeft ? .flag(cmd, partial: partial, earlier: earlier) : nil
    }

    /// Which of `args` (none a flag) the last word typed is, what's typed of it, and the values before it by name;
    /// `more`: a flag can still come after them.
    private static func reading(_ typed: [String], _ args: [BoardCommand.Arg],
                                more: Bool) -> (index: Int, partial: String, earlier: [String: String]) {
        var index = typed.count - 1, partial = typed.last ?? ""
        var earlier: [String: String] = [:]
        if let r = args.firstIndex(where: { $0.rest == true }), index >= r {
            // a machine name has spaces: it runs until a word a later argument starts with (a ~/folder),
            // or, once its words make up a whole machine and a space follows, the next argument starts
            // (unless they're still the start of a longer machine's name)
            func later(_ word: String) -> Int? {
                args.indices.dropFirst(r + 1).first { (args[$0].prefixes ?? []).contains { word.hasPrefix($0) } }
            }
            let machines = (args[r].choices ?? []).map { $0.lowercased() }
            let rest = typed[r...].joined(separator: " ").lowercased()
            let stillTyping = machines.contains { $0.hasPrefix(rest) }
            if let k = typed.indices.dropFirst(r).first(where: { later(typed[$0]) != nil }) {
                index = later(typed[k])! + (typed.count - 1 - k)
                partial = typed.last ?? ""
                if k > r { earlier[args[r].name] = typed[r..<k].joined(separator: " ") }
            } else if !stillTyping, r + 1 < args.count || more,
                      let k = (r..<typed.count - 1).last(where: { machines.contains(typed[r...$0].joined(separator: " ").lowercased()) }) {
                earlier[args[r].name] = typed[r...k].joined(separator: " ")
                index = r + 1 + (typed.count - 2 - k)
                partial = typed.last ?? ""
            } else {
                index = r
                partial = typed[r...].joined(separator: " ")
            }
        }
        let before = min(index, args.firstIndex { $0.rest == true } ?? index, typed.count, args.count)
        for i in 0..<before { earlier[args[i].name] = typed[i] }
        return (index, partial, earlier)
    }

    /// The flags that can come next (`--profile`): after the first argument, in place of one or past them all, those
    /// not given yet whose flag starts with what's typed.
    static func flags(_ cmd: BoardCommand, index: Int, partial: String, earlier: [String: String]) -> [BoardCommand.Arg] {
        guard index > 0, !cmd.args.indices.contains(index) || cmd.args[index].flag == nil else { return [] }
        let p = partial.lowercased()
        return cmd.args.filter { a in a.flag.map { $0.hasPrefix(p) } == true && earlier[a.name] == nil }
    }

    /// An extension's entry once its verb is typed (MB-276): the verb, then only that verb's
    /// arguments (and those of every verb, as `machine`), with a usage line to match.
    static func forVerb(_ cmd: BoardCommand, verb: String) -> BoardCommand {
        guard let first = cmd.args.first else { return cmd }
        let v = verb.lowercased()
        let own = cmd.args.dropFirst().filter { $0.verbs == nil || $0.verbs!.contains { $0.lowercased() == v } }
        let words = own.map { a in a.flag.map { "[\($0) <\(a.name)>]" } ?? (a.optional == true ? "[\(a.name)]" : "<\(a.name)>") }
        return BoardCommand(name: cmd.name, usage: (["/\(cmd.name)", v] + words).joined(separator: " "),
                            summary: cmd.verbs?.first { $0.name.lowercased() == v }?.summary ?? cmd.summary,
                            args: [first] + own, isPrivate: cmd.isPrivate, extensionID: cmd.extensionID, verbs: cmd.verbs)
    }

    /// Core's "/" entries with the app's own folded in: an extension's `/rota add` (its sign-in form,
    /// ExtensionForms) becomes one more verb of core's `rota`, rather than a second `/rota`.
    static func merged(_ core: [BoardCommand], with own: [BoardCommand]) -> [BoardCommand] {
        var out = core
        for app in own {
            guard let i = out.firstIndex(where: { $0.name == app.name && $0.extensionID != nil }),
                  let verbArg = out[i].args.first, let addArg = app.args.first else { out.append(app); continue }
            // the extension has its own verb for its form (bf5ddaa): that one is offered, not the apps'
            if (out[i].verbs ?? []).contains(where: { $0.form != nil || $0.name == addArg.name }) { continue }
            let entry = out[i]
            let added = (verbArg.choices ?? (entry.verbs ?? []).map(\.name)) + [addArg.name]
            let verb = BoardCommand.Arg(name: verbArg.name, hint: verbArg.hint, choices: added, optional: verbArg.optional,
                                        rest: verbArg.rest, prefixes: verbArg.prefixes, choicesBy: verbArg.choicesBy, verbs: verbArg.verbs,
                                        flag: verbArg.flag)
            let rest = app.args.dropFirst().map {
                BoardCommand.Arg(name: $0.name, hint: $0.hint, choices: $0.choices, optional: $0.optional, rest: $0.rest,
                                 prefixes: $0.prefixes, choicesBy: $0.choicesBy, verbs: [addArg.name], flag: $0.flag)
            }
            out[i] = BoardCommand(name: entry.name, usage: entry.usage, summary: entry.summary,
                                  args: [verb] + entry.args.dropFirst() + rest, isPrivate: entry.isPrivate,
                                  extensionID: entry.extensionID,
                                  verbs: (entry.verbs ?? []) + [.init(name: addArg.name, summary: app.summary)])
        }
        return out
    }

    /// What to offer for an argument: its choices (for the machine picked, when they depend on
    /// it), matched by the start of the whole value or of any part of it, the first five; a command's verbs all
    /// (`verbArgs`). `within`: only these harnesses and their models (`claude`, `claude:opus`).
    static func choices(for arg: BoardCommand.Arg, partial: String, earlier: [String: String] = [:],
                        except: Set<String> = [], within: Set<String>? = nil) -> [String] {
        var all = arg.choices ?? []
        if let by = arg.choicesBy {
            // one earlier argument, or several whose values together are the key ("allow DEER_API_KEY")
            let names = by.arg.split(separator: " ").map(String.init)
            let picked = names.compactMap { earlier[$0] }
            if picked.count == names.count,
               let own = by.values.first(where: { $0.key.lowercased() == picked.joined(separator: " ").lowercased() })?.value {
                all = own
            }
        }
        if let within { all = all.filter { within.contains(String($0.split(separator: ":").first ?? "")) } }
        var seen = Set<String>()
        let offered = all.filter { !except.contains($0) && matches($0, partial) && seen.insert($0).inserted }
        return Array(offered.prefix(verbArgs.contains(arg.name) ? offered.count : shown))
    }

    /// A spawn harness or model choice takes its icon from that harness's extension.
    static func harnessExtension(_ choice: String, arg: String?, in cmd: BoardCommand,
                                catalogue: [BoardV1.Extension]) -> BoardV1.Extension? {
        guard cmd.name == "spawn", arg == "type" else { return nil }
        let id = String(choice.split(separator: ":", maxSplits: 1).first ?? "")
        return catalogue.first { ExtensionList.isHarness($0) && $0.id == id }
    }

    /// What a choice names, when it's an object that opens (MB-660), as core's menu has them: someone (an @handle, or
    /// /despawn's and /agent's names), a machine (/spawn's, an extension command's, `--nodes`' but `all`), a vault item
    /// (/secrets' names), an agent profile (`--profile`, an extension). Nil for the rest: verbs, folders, types, words.
    static func ref(_ choice: String, arg: String?, in cmd: BoardCommand) -> (title: String, url: URL)? {
        if choice.hasPrefix("@"), choice.count > 1 { return (choice, Ref.member(choice)) }
        switch (cmd.name, arg) {
        case ("despawn", "name"), ("agent", "name"): return ("@\(choice)", Ref.member(choice))
        case (_, "machine"): return (choice, Ref.machine(choice))
        case (_, "nodes") where choice != "all": return (choice, Ref.machine(choice))
        case ("secrets", "name"): return (choice, Ref.secret(choice))
        case (_, "profile"): return (choice, Ref.ext(choice))
        default: return nil
        }
    }

    /// The argument holding a command's verbs, as core names it (an extension's `verb`, the admin menus' `action`) and
    /// /secrets does: a handful of words, each a thing the command does, so every one is offered (five left /secrets'
    /// sixth, list, out). Folders, machines, names and people stop at `shown`, the likeliest first.
    static let verbArgs: Set<String> = ["verb", "action"]

    /// /spawn's type once `--profile` names a profile this app knows: only its harnesses (core refuses another), so its
    /// type chips are those and their models. Nil otherwise (an id it doesn't know, or no harnesses listed): all of them.
    static func profileHarnesses(_ cmd: BoardCommand, index: Int, earlier: [String: String], _ all: [AgentProfile]) -> Set<String>? {
        guard cmd.name == "spawn", cmd.args.indices.contains(index), cmd.args[index].name == "type",
              let id = earlier["profile"]?.lowercased(), let p = all.first(where: { $0.id.lowercased() == id }), !p.harnesses.isEmpty
        else { return nil }
        return Set(p.harnesses)
    }

    /// After /spawn's `--profile`: the workspace's agent profiles core offers there (MB-403), those whose id matches what's
    /// typed; four at most.
    static func profiles(_ cmd: BoardCommand, index: Int, partial: String, in all: [AgentProfile]) -> [AgentProfile] {
        guard cmd.name == "spawn", cmd.args.indices.contains(index), cmd.args[index].name == "profile" else { return [] }
        let offered = Set(cmd.args[index].choices ?? [])
        return Array(all.filter { offered.contains($0.id) && matches($0.id, partial) }.prefix(4))
    }

    /// The profile choices drawn as rows, so not as chips too.
    static func profileWords(_ cmd: BoardCommand, index: Int, _ all: [AgentProfile]) -> Set<String> {
        guard cmd.name == "spawn", cmd.args.indices.contains(index), cmd.args[index].name == "profile" else { return [] }
        return Set(all.map(\.id))
    }

    /// Tab (the Mac): the text with the first thing offered for the word being typed put in, as a click on it would:
    /// the first chip, else the first profile, else the first flag. Nil when nothing's offered.
    static func takingFirst(_ text: String, commands: [BoardCommand], profiles all: [AgentProfile]) -> String? {
        switch typing(text, commands: commands) {
        case .arg(let cmd, let index, let partial, let earlier):
            let first = choices(for: cmd.args[index], partial: partial, earlier: earlier, except: profileWords(cmd, index: index, all),
                                within: profileHarnesses(cmd, index: index, earlier: earlier, all)).first
                ?? profiles(cmd, index: index, partial: partial, in: all).first?.id
            if let first { return picking(first, in: text, cmd: cmd, index: index) }
            return flags(cmd, index: index, partial: partial, earlier: earlier).first.map { naming($0, in: text) }
        case .flag(let cmd, let partial, let earlier):
            return flags(cmd, index: cmd.args.count, partial: partial, earlier: earlier).first.map { naming($0, in: text) }
        case .name, nil:
            return nil
        }
    }

    /// "spark" finds ~/Documents/acme/lab/spark/main, "macbook" an "M4 Max MacBook Pro"; a
    /// path typed from its start (~ or /) only matches from the start.
    static func matches(_ choice: String, _ partial: String) -> Bool {
        let c = choice.lowercased(), p = partial.lowercased().trimmingCharacters(in: .whitespaces)
        if p.isEmpty || c.hasPrefix(p) { return true }
        if c.hasPrefix("@") && c.dropFirst().hasPrefix(p) { return true }      // "spark" finds @spark-triage
        if p.hasPrefix("~") || p.hasPrefix("/") { return false }
        return c.split(whereSeparator: { $0 == "/" || $0 == " " }).contains { $0.hasPrefix(p) } || c.contains("/" + p)
    }

    /// A chip's label: a folder by its last part or two ("youtube", "spark/main" for
    /// ~/Documents/acme/lab/spark/main); anything else as is. The chip's tooltip has the whole path.
    static func label(_ choice: String) -> String {
        guard choice.hasPrefix("~/") || choice.hasPrefix("/") else { return choice }
        var parts = choice.split(separator: "/").map(String.init).filter { $0 != "~" }
        if parts.count > 1, parts.first == "Documents" { parts.removeFirst() }
        if parts.isEmpty { return choice }
        return parts.suffix(2).joined(separator: "/")
    }

    /// The text with a choice put in for the argument being typed, then a space for the next one (after a flag's value
    /// too: the arguments it came before can follow).
    static func picking(_ choice: String, in text: String, cmd: BoardCommand, index: Int) -> String {
        let words = text.dropFirst().split(separator: " ", omittingEmptySubsequences: false).map(String.init)
        let last = index == cmd.args.count - 1 && cmd.args[index].flag == nil
        guard case .arg(_, _, let partial, _) = typing(text, commands: [cmd]) else {
            return "/" + (words.prefix(index + 1) + [choice]).joined(separator: " ") + (last ? "" : " ")
        }
        // replace what's typed of this argument (it can be several words: a machine), keep the rest
        let partialWords = max(1, partial.split(separator: " ", omittingEmptySubsequences: false).count)
        let kept = words.dropLast(partialWords)
        return "/" + (kept + [choice]).joined(separator: " ") + (last ? "" : " ")
    }

    /// The text with a flag (`--profile`) put in for the word being typed, then a space for its value.
    static func naming(_ flag: BoardCommand.Arg, in text: String) -> String {
        var words = text.split(separator: " ", omittingEmptySubsequences: false).map(String.init)
        words[words.count - 1] = flag.flag ?? ""
        return words.joined(separator: " ") + " "
    }
}

/// Its content as tall as it would be, up to `most`: a scroll view in it is only as tall as what it holds
/// until that's more than `most`, then scrolls. `withinOffer`: and never taller than the height it's offered.
struct UpTo: Layout {
    let most: CGFloat
    var withinOffer = false

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let content = subviews.first else { return .zero }
        let ideal = content.sizeThatFits(ProposedViewSize(width: proposal.width, height: nil))
        let offer = withinOffer ? (proposal.height ?? .infinity) : .infinity
        return CGSize(width: proposal.width ?? ideal.width, height: min(ideal.height, most, offer))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }
}

#if os(iOS)
/// Where the keyboard's top is on screen (`.infinity` before it's first shown), for a list over the reply box that must
/// stay above it (MB-1175). Made when the first reply box is, so it has the keyboard's frame before a list asks.
@MainActor @Observable final class KeyboardEdge {
    static let shared = KeyboardEdge()
    private(set) var top: CGFloat = .infinity
    @ObservationIgnored private var watch: NSObjectProtocol?

    private init() {
        watch = NotificationCenter.default.addObserver(forName: UIResponder.keyboardWillChangeFrameNotification,
                                                       object: nil, queue: .main) { [weak self] note in
            let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect
            MainActor.assumeIsolated {
                guard let frame else { return }
                // the screen's coordinates, and the list's are its window's: an iPad window needn't start at the top
                let window = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
                    .flatMap(\.windows).first { $0.isKeyWindow }
                let origin = window.map { $0.convert(CGPoint.zero, to: $0.screen.coordinateSpace) } ?? .zero
                self?.top = Self.top(frame, windowAt: origin)
            }
        }
    }

    /// The keyboard's top (its frame on the screen) in a window whose top-left is at `origin` on the screen.
    nonisolated static func top(_ keyboard: CGRect, windowAt origin: CGPoint) -> CGFloat { keyboard.minY - origin.y }
}
#endif
