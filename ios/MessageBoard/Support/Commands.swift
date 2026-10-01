import SwiftUI

/// While a post starts with "/": the commands it can be (from the board, so a new one needs no app
/// update), then, once one is picked, its usage with the argument being typed picked out and what
/// that argument can be right now: agent types, machines, agents to despawn. Shared by both apps.
struct CommandSuggestions: View {
    @Environment(AppModel.self) private var model
    @Binding var text: String
    @State private var commands: [BoardCommand]?
    @State private var loadedAt = Date.distantPast

    /// What's being typed: the command word so far, or a command and the argument being typed.
    private enum Typing { case name(String), arg(BoardCommand, index: Int, partial: String) }

    private var typing: Typing? {
        guard text.hasPrefix("/"), !text.contains("\n") else { return nil }
        let words = text.dropFirst().split(separator: " ", omittingEmptySubsequences: false).map(String.init)
        guard words.count > 1 else { return .name(words.first?.lowercased() ?? "") }
        guard let cmd = commands?.first(where: { $0.name == words[0].lowercased() }) else { return nil }
        let typed = Array(words.dropFirst())                // the arguments so far; the last is being typed
        var index = typed.count - 1, partial = typed.last ?? ""
        if let r = cmd.args.firstIndex(where: { $0.rest == true }), index >= r {
            // a machine name has spaces: it runs until a word a later argument starts with (a ~/folder)
            func later(_ word: String) -> Int? {
                cmd.args.indices.dropFirst(r + 1).first { (cmd.args[$0].prefixes ?? []).contains { word.hasPrefix($0) } }
            }
            if let k = typed.indices.dropFirst(r).first(where: { later(typed[$0]) != nil }) {
                index = later(typed[k])! + (typed.count - 1 - k)
                partial = typed.last ?? ""
            } else {
                index = r
                partial = typed[r...].joined(separator: " ")
            }
        }
        guard index < cmd.args.count else { return nil }
        return .arg(cmd, index: index, partial: partial)
    }

    var body: some View {
        VStack(spacing: 0) {
            Color.clear.frame(height: 0)      // always there, so the loading below runs before "/"
            switch typing {
            case .name(let prefix):
                let shown = (commands ?? []).filter { prefix.isEmpty || $0.name.hasPrefix(prefix) }
                if !shown.isEmpty {
                    VStack(spacing: 0) {
                        ForEach(shown) { cmd in
                            commandRow(cmd)
                            if cmd.id != shown.last?.id { Divider().padding(.leading, 10) }
                        }
                    }
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    .accessibilityIdentifier("command-suggestions")
                }
            case .arg(let cmd, let index, let partial):
                argHelp(cmd, index: index, partial: partial)
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            case nil:
                EmptyView()
            }
        }
        .task(id: text.hasPrefix("/")) {     // on "/" if never loaded or gone stale (machines come and go)
            if text.hasPrefix("/") || commands == nil, Date().timeIntervalSince(loadedAt) > 30 { await load() }
        }
    }

    private func commandRow(_ cmd: BoardCommand) -> some View {
        Button { text = "/\(cmd.name) " } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(cmd.usage).font(.system(.subheadline, design: .monospaced).weight(.semibold))
                Text(cmd.summary).font(.caption).foregroundStyle(.secondary).lineLimit(2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10).padding(.vertical, 7)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).clickable()
        .accessibilityIdentifier("command-\(cmd.name)")
    }

    private func argHelp(_ cmd: BoardCommand, index: Int, partial: String) -> some View {
        let arg = cmd.args[index]
        let choices = (arg.choices ?? []).filter { partial.isEmpty || $0.lowercased().hasPrefix(partial.lowercased()) }
        return VStack(alignment: .leading, spacing: 6) {
            Text(usage(cmd, current: index)).font(.system(.subheadline, design: .monospaced))
            if !choices.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(choices, id: \.self) { choice in
                            Button { pick(choice, cmd: cmd, index: index) } label: {
                                Text(choice).font(.subheadline)
                                    .padding(.horizontal, 10).padding(.vertical, 5)
                                    .background(Color.accentColor.opacity(0.15), in: Capsule())
                            }
                            .buttonStyle(.plain).clickable()
                            .accessibilityIdentifier("command-choice-\(choice)")
                        }
                    }
                }
            } else if let hint = arg.hint ?? (arg.optional == true ? "optional: send without it" : nil) {
                Text(hint).font(.caption).foregroundStyle(.secondary)
            } else if arg.choices != nil {
                Text(partial.isEmpty ? "none right now" : "no \(arg.name) starts with “\(partial)”")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 10).padding(.vertical, 8)
    }

    /// The usage line with the argument being typed in the accent colour and bold.
    private func usage(_ cmd: BoardCommand, current: Int) -> AttributedString {
        var out = AttributedString()
        for (i, word) in cmd.usage.split(separator: " ").enumerated() {
            var part = AttributedString((i == 0 ? "" : " ") + word)
            if i == current + 1 {
                part.foregroundColor = .accentColor
                part.font = .system(.subheadline, design: .monospaced).weight(.bold)
            } else if i > 0 {
                part.foregroundColor = .secondary
            }
            out += part
        }
        return out
    }

    /// Put a choice in for the argument being typed, then a space for the next one.
    private func pick(_ choice: String, cmd: BoardCommand, index: Int) {
        let words = text.dropFirst().split(separator: " ", omittingEmptySubsequences: false).map(String.init)
        let kept = words.prefix(index + 1)                  // the command and the arguments before this one
        let last = index == cmd.args.count - 1
        text = "/" + (kept + [choice]).joined(separator: " ") + (last ? "" : " ")
    }

    private func load() async {
        guard let api = model.api, let got = try? await api.commands() else { return }
        commands = got
        loadedAt = Date()
    }
}
