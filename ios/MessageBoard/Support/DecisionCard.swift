import SwiftUI

// Decisions as buttons (Hick, Fitts, Tesler): an agent's question with 2–4 options, its pick
// marked "Recommended", answered with one tap or in your own words ("Other…"). The answer goes in
// the thread as your reply and wakes only the agent that asked. Decided in the conversation
// instead ("Already decided", a reply naming an option, the agent saying so), it's settled. Once
// answered or settled, the card says what was decided, by whom and where, and goes quiet: the
// app's one warm colour is only for an open decision. Shared with the Mac (SwiftUI only).

struct DecisionCard: View {
    @Environment(AppModel.self) private var model
    let message: Message
    let decision: Decision
    /// the decision as the board returned it, before the thread reloads
    @State private var answered: Decision?
    /// a tap that came after someone else had answered or settled it
    @State private var late = false
    @State private var sending: Int?             // the option on its way; 0 for your own words
    @State private var writing: Writing?
    @State private var words = ""
    @FocusState private var wordsFocused: Bool
    @Environment(\.dynamicTypeSize) private var typeSize
    /// the option's number in its circle, as big as the text needs
    @ScaledMetric(relativeTo: .callout) private var badge: CGFloat = 24

    static var warm: Color { Tone.warm }       // the theme in use's, so not kept from the first

    /// Your own words: an answer ("Other…"), or what was already decided ("Already decided").
    private enum Writing { case answer, settle }

    var body: some View {
        let d = answered ?? decision
        let canAnswer = d.isOpen && d.for?.contains(model.me?.id ?? -1) == true
        VStack(alignment: .leading, spacing: 6) {
            header(d, canAnswer: canAnswer)
            if late, let a = d.answer {
                Text(a.how == "asked_again" ? "It was asked again below, before your tap."
                     : "Already \(d.isSettled ? "settled" : "answered") by \(who(a, capital: false)), before your tap.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            ForEach(Array(d.options.enumerated()), id: \.offset) { i, label in
                option(i + 1, label, d, canAnswer: canAnswer)
            }
            if let a = d.answer, a.choice == nil, let text = a.text, a.how != "asked_again" {
                Text("“\(text)”").font(.callout.italic()).padding(.top, 2)
            }
            whereLink(d)
            if canAnswer { yourWords(d) }
        }
        .padding(10)
        .frame(maxWidth: 520, alignment: .leading)
        .statusCard(tone(d), quiet: !d.isOpen)
        .accessibilityIdentifier("decision-card")
    }

    /// Open: the warm colour. Answered or settled: done. Replaced by a newer question: neither.
    private func tone(_ d: Decision) -> Color {
        d.isOpen ? Tone.warm : d.answer?.how == "asked_again" ? Color.primary : Tone.done
    }

    @ViewBuilder
    private func header(_ d: Decision, canAnswer: Bool) -> some View {
        Group {
            if let a = d.answer {
                let at = a.at.map { " · " + Fmt.time(Date(timeIntervalSince1970: $0)) } ?? ""
                if a.how == "asked_again" {
                    Label("Asked again below\(at)", systemImage: "arrow.down.circle")
                        .foregroundStyle(.secondary)
                } else {
                    Label("\(who(a)) \(said(a))\(at)", systemImage: "checkmark.circle.fill")
                        .foregroundStyle(Tone.done)
                }
            } else if canAnswer {
                Label("Your call", systemImage: "hand.point.up.left.fill").foregroundStyle(Self.warm)
            } else {
                let names = (d.for ?? []).compactMap(name).joined(separator: ", ")
                Label(names.isEmpty ? "Waiting for an answer" : "Waiting on \(names)", systemImage: "hourglass")
                    .foregroundStyle(.secondary)
            }
        }
        .font(.caption.weight(.semibold))
    }

    /// Who answered or settled it: "You", a name, or their handle.
    private func who(_ a: DecisionAnswer, capital: Bool = true) -> String {
        if a.memberId != nil && a.memberId == model.me?.id { return capital ? "You" : "you" }
        return name(a.memberId) ?? a.handle.map { "@\($0)" } ?? (capital ? "Someone" : "someone")
    }

    /// What they did: "chose 2", "chose 2 in a reply", "settled it", "marked it decided".
    private func said(_ a: DecisionAnswer) -> String {
        let chose = a.choice.map { "chose \($0)" }
        switch a.how {
        case "reply": return (chose ?? "decided") + " in a reply"
        case "asker": return "settled it"
        case "marked": return "marked it decided"
        default: return chose ?? "answered"
        }
    }

    /// Where it was decided, once it's settled: the reply, the agent's post, or the newer question.
    /// Marked decided, nothing was posted, so there's no link.
    @ViewBuilder
    private func whereLink(_ d: Decision) -> some View {
        if d.isSettled, let a = d.answer, let post = a.messageId,
           let url = URL(string: "messageboard://thread/\(message.threadId ?? message.id)?post=\(post)") {
            Link(destination: url) {
                Label(a.how == "asked_again" ? "See the new question" : a.how == "reply" ? "See the reply" : "See where",
                      systemImage: "arrow.turn.down.right")
                    .font(.caption.weight(.semibold))
                    #if os(iOS)
                    .frame(minHeight: 44, alignment: .leading)
                    #endif
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain).foregroundStyle(.tint).clickable()
            .padding(.leading, 8)
        }
    }

    /// A tappable option while it's yours to answer; otherwise the same row, drawn plainly (a
    /// disabled button would fade the chosen one too).
    @ViewBuilder
    private func option(_ n: Int, _ label: String, _ d: Decision, canAnswer: Bool) -> some View {
        let chosen = d.answer?.choice == n
        if canAnswer {
            Button { Task { await answer(choice: n) } } label: { optionRow(n, label, d, chosen: false, live: true) }
                .buttonStyle(.plain).clickable()
                .disabled(sending != nil)
                .accessibilityLabel("Option \(n): \(label)\(n == d.pick ? ", recommended" : "")")
        } else {
            optionRow(n, label, d, chosen: chosen, live: false)
                .opacity(d.answer != nil && !chosen ? 0.4 : d.answer == nil ? 0.75 : 1)
                .accessibilityElement(children: .combine)
                .accessibilityLabel("Option \(n): \(label)\(chosen ? ", chosen" : "")")
        }
    }

    private func optionRow(_ n: Int, _ label: String, _ d: Decision, chosen: Bool, live: Bool) -> some View {
        let warm = n == d.pick && d.isOpen               // the pick is orange only while it's open
        return HStack(spacing: 10) {
            Text("\(n)").font(.callout.monospacedDigit().weight(.bold))
                .foregroundStyle(warm || chosen ? .white : .primary)
                .frame(width: badge, height: badge)
                .background(Circle().fill(chosen ? Tone.done : warm ? Self.warm : Color.primary.opacity(0.1)))
            if typeSize.isAccessibilitySize {    // the largest sizes: the tag under the label, not beside it
                VStack(alignment: .leading, spacing: 4) {
                    Text(label).multilineTextAlignment(.leading)
                    if warm { recommendedTag }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                Text(label).multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                if warm && sending != n { recommendedTag }
            }
            if sending == n { ProgressView().controlSize(.small) }
        }
        .padding(.horizontal, 8).padding(.vertical, 6)
        #if os(iOS)
        .frame(minHeight: 44)
        #endif
        .background(RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
            .fill(chosen ? Tone.done.opacity(Fill.chip) : live ? Color.primary.opacity(0.05) : .clear))
        .contentShape(Rectangle())
    }

    private var recommendedTag: some View {
        Text("Recommended").font(.caption2.weight(.bold)).foregroundStyle(Self.warm)
            .padding(.horizontal, 6).padding(.vertical, 2)
            .background(Self.warm.opacity(Fill.chip), in: Capsule())
            .fixedSize()
    }

    /// "Other…" (answer in your own words) and "Already decided" (it was decided in the thread:
    /// which option, or what, in words), from the card.
    @ViewBuilder
    private func yourWords(_ d: Decision) -> some View {
        if let writing {
            HStack(spacing: 8) {
                TextField(writing == .settle ? "What was decided?" : "Your answer", text: $words, axis: .vertical)
                    .lineLimit(1...4)
                    .textFieldStyle(.roundedBorder)
                    .focused($wordsFocused)
                    .onSubmit { send() }
                if sending == 0 {
                    ProgressView().controlSize(.small)
                } else {
                    Button(writing == .settle ? "Save" : "Send") { send() }
                        .buttonStyle(.borderedProminent).foregroundStyle(Tone.ink).clickable()
                        .disabled(words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .onAppear { wordsFocused = true }
            .keepsDraft($words, place: "decision-\(message.id)")   // a card scrolled away keeps your words (649 [2420])
        } else {
            HStack(spacing: Space.l) {
                Button { writing = .answer } label: { wordsLabel("Other…") }
                    .onAppear { if writing == nil, !Drafts.text("decision-\(message.id)").isEmpty { writing = .answer } }   // your words, still there
                    .buttonStyle(.plain).clickable()
                Menu {
                    ForEach(Array(d.options.enumerated()), id: \.offset) { i, label in
                        Button { Task { await settle(choice: i + 1) } } label: { Text(verbatim: "\(i + 1). \(label)") }
                    }
                    Button("Something else…") { writing = .settle }
                } label: {
                    wordsLabel("Already decided")
                }
                .menuStyle(.button).buttonStyle(.plain).menuIndicator(.hidden).fixedSize().clickable()
                .accessibilityHint("Say which option was decided in the thread, or what")
            }
            .disabled(sending != nil)
            .padding(.leading, 8)
        }
    }

    private func wordsLabel(_ title: String) -> some View {
        Text(title).font(.callout.weight(.medium)).foregroundStyle(.tint)
            #if os(iOS)
            .frame(minHeight: 44)
            #endif
            .contentShape(Rectangle())
    }

    private func send() {
        let text = words.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, sending == nil else { return }
        let settling = writing == .settle
        Task {
            if settling { await settle(text: text) } else { await answer(text: text) }
        }
    }

    private func answer(choice: Int? = nil, text: String? = nil) async {
        guard let api = model.api else { return }
        sending = choice ?? 0
        defer { sending = nil }
        do {
            let result = try await api.answer(message.id, choice: choice, text: text)
            if let d = result.decision { answered = d }
            writing = nil
            words = ""
        } catch {
            await failed(error, doing: "answer")
        }
    }

    private func settle(choice: Int? = nil, text: String? = nil) async {
        guard let api = model.api else { return }
        sending = choice ?? 0
        defer { sending = nil }
        do {
            answered = try await api.settle(message.id, choice: choice, text: text)
            writing = nil
            words = ""
        } catch {
            await failed(error, doing: "mark it decided")
        }
    }

    /// A tap that came too late (someone answered or settled it first) turns the card into what
    /// they decided and says who it was; anything else says what went wrong.
    private func failed(_ error: Error, doing what: String) async {
        let now = try? await model.api?.message(message.id)
        if let d = now?.decision, !d.isOpen {
            answered = d
            late = true
            writing = nil
        } else {
            model.notice = "Couldn't \(what): \(error.localizedDescription)"
        }
    }

    private func name(_ id: Int?) -> String? {
        guard let id else { return nil }
        if id == model.me?.id { return "you" }
        return model.members.first { $0.id == id }?.name
    }
}
