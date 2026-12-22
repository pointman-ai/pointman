import SwiftUI

// A command's card (MB-1190; James, channel 649 [115676]: "the card should also appear as soon as I write that command
// ... Showing status as in progress until fail or complete or cancel"): one post, made by core as the command is sent
// and edited in place until it ends. A form verb's (`/gdrive add aurelio`) is a card of its own, its title the
// extension and the label; any other extension verb's answer gets the same status row under its blocks. Core moves the
// card; the app only draws it, and lets whoever ran it Cancel it or Try again. Shared with the Mac (SwiftUI only).

enum CommandCard {
    /// What a card's row shows: its status word and mark, the line under it, and the button whoever ran it gets.
    struct Row: Equatable {
        let word: String
        let mark: StateMark.Mark
        var under: String? = nil
        var button: Action? = nil
    }

    enum Action: Equatable { case cancel, tryAgain }

    /// "Google Drive · aurelio": the extension's name and the label.
    static func title(_ a: ExtensionAnswer) -> String {
        guard let label = a.label, !label.isEmpty else { return a.title }
        return "\(a.title) · \(label)"
    }

    /// Who ran it and the command as typed: "You ran /gdrive add aurelio", "@james ran …".
    static func meta(_ a: ExtensionAnswer, me: String?) -> String {
        let typed = a.text ?? (["/\(a.id)", a.command].compactMap { $0 }.joined(separator: " "))
        guard let by = a.askedBy else { return typed }
        return "\(me == by ? "You" : "@\(by)") ran \(typed)"
    }

    /// "adding aurelio to Google Drive": what the buttons' VoiceOver labels say they act on.
    static func what(_ a: ExtensionAnswer) -> String {
        a.form == nil ? a.title : "adding \(a.label.map { "\($0) to " } ?? "")\(a.title)"
    }

    /// A form verb's card's row (the spec's table): In progress, Signed in or Added, Failed, Cancelled, Expired.
    static func formRow(_ a: ExtensionAnswer, me: String?, machineName: (String) -> String = { MachineNames.shared.name($0) }) -> Row {
        let mine = me != nil && a.askedBy == me
        switch a.phase {
        case .running:
            let under = a.signInState == "finishing" ? "Finishing"
                : "Waiting for \(mine ? "you" : a.askedBy.map { "@\($0)" } ?? "someone")"
            return Row(word: "In progress", mark: .running, under: under, button: mine && a.cancellable ? .cancel : nil)
        case .done:
            let who = a.account ?? a.label
            let where_ = a.machine.map(machineName)
            let under: String? = switch (who, where_) {
            case let (w?, m?): "As \(w) on \(m)"
            case let (w?, nil): "As \(w)"
            case let (nil, m?): "On \(m)"
            default: nil
            }
            return Row(word: a.signIn != nil ? "Signed in" : "Added", mark: .done, under: under)
        case .failed:
            return Row(word: "Failed", mark: .failed, under: why(a, mine: mine), button: mine ? .tryAgain : nil)
        case .cancelled:
            return Row(word: "Cancelled", mark: .quiet("minus.circle"))
        case .expired:
            return Row(word: "Expired", mark: .quiet("clock"), button: mine ? .tryAgain : nil)
        }
    }

    /// Any other extension verb's row, under its answer: In progress on its machine, Done, Failed and why, Cancelled.
    static func answerRow(_ a: ExtensionAnswer, me: String?, machineName: (String) -> String = { MachineNames.shared.name($0) }) -> Row {
        let mine = me != nil && a.askedBy == me
        switch a.phase {
        case .running:
            return Row(word: "In progress", mark: .running, under: a.machine.map { "\(a.title) on \(machineName($0))" } ?? a.title,
                       button: mine && a.cancellable ? .cancel : nil)
        case .done: return Row(word: "Done", mark: .done)
        case .failed: return Row(word: "Failed", mark: .failed, under: a.error ?? "\(a.title) couldn't answer")
        case .cancelled: return Row(word: "Cancelled", mark: .quiet("minus.circle"))
        case .expired: return Row(word: "Expired", mark: .quiet("clock"))
        }
    }

    /// Core's sentence, worded for whoever reads it ("You cancelled…" is theirs alone).
    private static func why(_ a: ExtensionAnswer, mine: Bool) -> String {
        guard let error = a.error, !error.isEmpty else { return "It didn't work." }
        if !mine, let by = a.askedBy, error.hasPrefix("You ") { return "@\(by) " + error.dropFirst(4) }
        return error
    }

    /// The form Try again opens: the card's extension's, the same form and label, passing the card on so core moves it.
    @MainActor static func formAgain(_ a: ExtensionAnswer, post: Int, channel: Int, forms: [ExtensionForm]) -> SecretDraft? {
        guard let form = forms.first(where: { $0.ext == a.id && (a.form == nil || $0.form.id == a.form) }) else { return nil }
        var d = SecretDraft(form: form)
        if let label = a.label { d.label = label }
        d.channel = channel
        d.post = post
        return d
    }

    /// Cancels a command's card (a form closed by Cancel or a swipe), and shows it as it is now. Best effort: core
    /// expires a card nobody finishes.
    @MainActor static func cancel(_ post: Int, model: AppModel) {
        guard let api = model.api else { return }
        Task { if let card = try? await api.cancelCommand(post: post) { model.showEdited(card) } }
    }

    /// A form verb typed in a reply box (MB-1190): core's card first, in the channel or thread it's typed in, then the form,
    /// which passes the card on. A core from before it makes none: the form opens as it did. Offline or refused, the box
    /// gets the line back and the app says why: a command is never lost.
    @MainActor static func open(_ d: SecretDraft, typed: String, thread: Int?, model: AppModel,
                                text: Binding<String>, draft: Binding<SecretDraft?>) {
        guard d.form != nil, let channel = d.channel, let api = model.api else {
            draft.wrappedValue = d
            return
        }
        let line = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            do {
                var made = d
                made.post = try await api.runFormCommand(line, channel: channel, inThread: thread)
                draft.wrappedValue = made
            } catch {
                if text.wrappedValue.isEmpty { text.wrappedValue = line }
                model.notice = LoadFailure.line("Couldn't run \(line)", error)
            }
        }
    }
}

/// A command card's row: its status, the line under it, and Cancel or Try again for whoever ran it (44 pt, with what
/// they act on for VoiceOver).
struct CommandStatusRow: View {
    let row: CommandCard.Row
    /// what the buttons act on: "adding aurelio to Google Drive"
    let what: String
    var busy = false
    var act: (CommandCard.Action) -> Void = { _ in }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                StateMark(mark: row.mark, text: row.word)
                if let under = row.under {
                    Text(under).font(.footnote).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .accessibilityElement(children: .combine)
            .accessibilityLabel([row.word, row.under].compactMap { $0 }.joined(separator: ". "))
            .accessibilityIdentifier("command-status")
            if let button = row.button {
                Button { act(button) } label: {
                    HStack(spacing: 6) {
                        if busy { MarkLoader().controlSize(.small) }
                        Text(button == .cancel ? "Cancel" : "Try again").font(.body.weight(.semibold))
                    }
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.bordered).tint(.primary)
                .disabled(busy)
                .accessibilityLabel(button == .cancel ? "Cancel \(what)" : "Try \(what) again")
                .accessibilityIdentifier(button == .cancel ? "command-cancel" : "command-try-again")
            }
        }
    }
}

/// What a command card's buttons do, for the form's card and any answer's row alike.
@MainActor @Observable
final class CommandCardActions {
    var busy = false
    var problem: String?

    /// Cancel: core stops it and answers the card as it is now, shown at once.
    func cancel(_ post: Int, model: AppModel) async {
        guard !busy, let api = model.api else { return }
        busy = true
        problem = nil
        defer { busy = false }
        do { model.showEdited(try await api.cancelCommand(post: post)) } catch { problem = LoadFailure.line("Couldn't cancel it", error) }
    }
}

/// A form verb's card (`/gdrive add aurelio`): the extension and label, who ran it and the command, and its row.
struct CommandCardView: View {
    @Environment(AppModel.self) private var model
    let message: Message
    let answer: ExtensionAnswer
    @State private var actions = CommandCardActions()
    @State private var again: SecretDraft?

    var body: some View {
        let me = model.me?.handle
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 2) {
                Text(CommandCard.title(answer)).font(.title3.weight(.semibold)).foregroundStyle(.primary)
                Text(CommandCard.meta(answer, me: me)).font(.subheadline).foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
            .padding(12)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            Divider()
            CommandStatusRow(row: CommandCard.formRow(answer, me: me), what: CommandCard.what(answer), busy: actions.busy) { act($0) }
                .padding(.horizontal, 12).padding(.vertical, 10)
            if let problem = actions.problem {
                Divider()
                Label(problem, systemImage: "exclamationmark.circle")
                    .font(.callout).foregroundStyle(Tone.warm)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(12)
            }
        }
        .frame(maxWidth: 520, alignment: .leading)
        .statusCard(Color.primary, quiet: true)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("command-card")
        .secretForm($again)
    }

    private func act(_ action: CommandCard.Action) {
        switch action {
        case .cancel:
            Task { await actions.cancel(message.id, model: model) }
        case .tryAgain:
            if let d = CommandCard.formAgain(answer, post: message.id, channel: message.channelId, forms: model.extensionForms) {
                actions.problem = nil
                again = d
            } else {
                actions.problem = "\(answer.title)'s form isn't on a machine that's on now."
            }
        }
    }
}
