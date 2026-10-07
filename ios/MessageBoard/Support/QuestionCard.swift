import SwiftUI

// A resident session's prompt as a card (MB-259, layer 1): when herdr says an agent's pane is
// blocked, its node reads the question and its options from the pane, and core posts it here. A tap
// sends the option's key; the node types it into the pane. The card follows `question.updated`:
// answered (who chose what), or gone, when the pane moved on without a tap. Open, it has the app's
// one warm colour, as a decision does (DecisionCard); answered, done's green; gone, nothing.
// Owners answer (core refuses anyone else). Shared with the Mac (SwiftUI only).

struct QuestionCard: View {
    @Environment(AppModel.self) private var model
    let message: Message
    let question: SessionQuestion
    /// the question as core answered the tap, before the event or the thread's reload has it
    @State private var answered: SessionQuestion?
    @State private var sending: String?
    @State private var late: String?
    @ScaledMetric(relativeTo: .callout) private var badge: CGFloat = 24

    /// the newest of what came with the post and what the tap's answer said
    private var q: SessionQuestion {
        guard let answered else { return question }
        return question.isOpen ? answered : question
    }

    var body: some View {
        let canAnswer = q.isOpen && model.canOpenTerminals
        VStack(alignment: .leading, spacing: 6) {
            header(canAnswer: canAnswer)
            Text(q.text)
                .font(.callout.monospaced())
                .foregroundStyle(q.isOpen ? .primary : .secondary)
                .lineLimit(10)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 8).padding(.vertical, 6)
                .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
            if let late {
                Text(late).font(.caption).foregroundStyle(.secondary)
            }
            ForEach(q.options, id: \.key) { option in row(option, canAnswer: canAnswer) }
            footer
        }
        .padding(10)
        .frame(maxWidth: 520, alignment: .leading)
        .statusCard(tone, quiet: !q.isOpen)
        .animation(.easeInOut(duration: 0.2), value: q)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("question-card")
    }

    private var tone: Color { q.isOpen ? Tone.warm : q.isGone ? Color.primary : Tone.done }

    @ViewBuilder
    private func header(canAnswer: Bool) -> some View {
        Group {
            if q.isGone {
                Label("No longer asked: its session moved on", systemImage: "arrow.uturn.forward.circle")
                    .foregroundStyle(.secondary)
            } else if !q.isOpen {
                let at = q.answeredAt.map { " · " + Fmt.time(Date(timeIntervalSince1970: $0)) } ?? ""
                let label = q.chosen.map { "“\($0.label)”" } ?? q.answer.map { "“\($0)”" } ?? "an answer"
                Label("\(who) chose \(label)\(at)", systemImage: "checkmark.circle.fill")
                    .foregroundStyle(Tone.done)
            } else if canAnswer {
                Label(q.isPermission ? "Its session asks permission" : "Its session is waiting on you",
                      systemImage: q.isPermission ? "lock.shield" : "terminal")
                    .foregroundStyle(Tone.warm)
            } else {
                Label("Waiting on a workspace owner", systemImage: "hourglass").foregroundStyle(.secondary)
            }
        }
        .font(.caption.weight(.semibold))
    }

    /// "You", "@james", "Someone"
    private var who: String {
        guard let by = q.answeredBy else { return "Someone" }
        return by == model.me?.handle ? "You" : "@\(by)"
    }

    @ViewBuilder
    private func row(_ option: SessionQuestion.Option, canAnswer: Bool) -> some View {
        let chosen = !q.isOpen && option.key == q.answer
        if canAnswer {
            Button { Task { await answer(option) } } label: { optionRow(option, chosen: false, live: true) }
                .buttonStyle(.plain).clickable()
                .disabled(sending != nil)
                .accessibilityLabel("\(option.label), sends \(spoken(option.key))")
                .accessibilityIdentifier("question-option-\(option.key)")
        } else {
            optionRow(option, chosen: chosen, live: false)
                .opacity(q.isOpen ? 0.75 : chosen ? 1 : 0.4)
                .accessibilityElement(children: .combine)
                .accessibilityLabel(option.label + (chosen ? ", chosen" : ""))
        }
    }

    /// The key it types in its badge (a number, y, Enter), then what it means.
    private func optionRow(_ option: SessionQuestion.Option, chosen: Bool, live: Bool) -> some View {
        HStack(spacing: 10) {
            Text(shown(option.key)).font(.callout.monospaced().weight(.bold))
                .foregroundStyle(chosen ? .white : .primary)
                .lineLimit(1).minimumScaleFactor(0.6)
                .frame(minWidth: badge, minHeight: badge)
                .padding(.horizontal, option.key.count > 1 ? 4 : 0)
                .background(Capsule().fill(chosen ? Tone.done : Color.primary.opacity(0.1)))
            Text(option.label).multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
            if sending == option.key { ProgressView().controlSize(.small) }
        }
        .padding(.horizontal, 8).padding(.vertical, 6)
        #if os(iOS)
        .frame(minHeight: 44)
        #endif
        .background(RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
            .fill(chosen ? Tone.done.opacity(Fill.chip) : live ? Color.primary.opacity(0.05) : .clear))
        .contentShape(Rectangle())
    }

    /// Under the options: open its session to see the prompt in place (owners, behind Face ID).
    @ViewBuilder
    private var footer: some View {
        if model.canOpenTerminals, let handle = message.author?.handle, let machine = message.machine {
            Button {
                Task { await model.openTerminal(.session(handle, on: machine, thread: message.threadId ?? message.id)) }
            } label: {
                TerminalButtonLabel(title: "See it in the session", symbol: "terminal")
                    .font(.caption.weight(.semibold))
                    #if os(iOS)
                    .frame(minHeight: 44, alignment: .leading)
                    #endif
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain).foregroundStyle(.tint).clickable()
            .padding(.leading, 8)
            .accessibilityIdentifier("question-open-session")
        }
    }

    private func shown(_ key: String) -> String {
        switch key.lowercased() {
        case "enter", "return", "\r", "\n": return "↵"
        case "esc", "escape": return "Esc"
        default: return key
        }
    }

    private func spoken(_ key: String) -> String {
        switch key.lowercased() {
        case "enter", "return", "\r", "\n": return "Return"
        case "esc", "escape": return "Escape"
        default: return key
        }
    }

    private func answer(_ option: SessionQuestion.Option) async {
        guard let api = model.api, sending == nil else { return }
        sending = option.key
        defer { sending = nil }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            // signed by this device behind Face ID (MB-274), so the node types it for a device it knows
            var signed: SignedRequest?
            if DeviceKey.available, let machine = q.machine, let pane = q.pane {
                let context = try await TerminalGate.unlock("Answer @\(message.author?.handle ?? "the agent")'s session: \(option.label)")
                signed = try TerminalSigning.sign(try TerminalSigning.answerPayload(question: q.id, pane: pane, key: option.key,
                                                                                     machine: machine, ws: ws), context: context)
            }
            answered = V1Models.question(try await v1.answerQuestion(q.id, key: option.key, signed: signed, in: ws))
            late = nil
        } catch is CancellationError {
            return                                               // Face ID cancelled: nothing sent
        } catch let e as BoardV1.Failure where e.status == 409 {
            // answered in the terminal, or by someone else, before the tap: show what it is now
            if let now = try? await api.message(message.id).question { answered = now }
            late = "It had already moved on before your tap."
        } catch {
            model.notice = "Couldn't answer: \(LoadFailure(error).message)"
        }
    }
}
