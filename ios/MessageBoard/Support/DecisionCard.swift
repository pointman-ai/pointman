import SwiftUI

// Decisions as buttons (Hick, Fitts, Tesler): an agent's question with 2–4 options, its pick
// marked "Recommended", answered with one tap or in your own words ("Other…"). The answer goes in
// the thread as your reply and wakes only the agent that asked. Answered, the card shows who chose
// what. Decisions get the app's one warm colour. Shared with the Mac (SwiftUI only).

struct DecisionCard: View {
    @Environment(AppModel.self) private var model
    let message: Message
    let decision: Decision
    /// the answer as the board returned it, before the thread reloads
    @State private var answered: Decision?
    @State private var sending: Int?             // the option on its way; 0 for your own words
    @State private var writing = false
    @State private var words = ""
    @FocusState private var wordsFocused: Bool
    @Environment(\.dynamicTypeSize) private var typeSize
    /// the option's number in its circle, as big as the text needs
    @ScaledMetric(relativeTo: .callout) private var badge: CGFloat = 24

    static let warm = Tone.warm

    var body: some View {
        let d = answered ?? decision
        let canAnswer = d.isOpen && d.for?.contains(model.me?.id ?? -1) == true
        VStack(alignment: .leading, spacing: 6) {
            header(d, canAnswer: canAnswer)
            ForEach(Array(d.options.enumerated()), id: \.offset) { i, label in
                option(i + 1, label, d, canAnswer: canAnswer)
            }
            if let a = d.answer, a.choice == nil, let text = a.text {
                Text("“\(text)”").font(.callout.italic()).padding(.top, 2)
            }
            if canAnswer { otherAnswer }
        }
        .padding(10)
        .frame(maxWidth: 520, alignment: .leading)
        .statusCard(Tone.warm, quiet: !d.isOpen)
        .accessibilityIdentifier("decision-card")
    }

    @ViewBuilder
    private func header(_ d: Decision, canAnswer: Bool) -> some View {
        Group {
            if let a = d.answer {
                let who = a.memberId == model.me?.id ? "You" : (name(a.memberId) ?? a.handle.map { "@\($0)" } ?? "Someone")
                let what = a.choice.map { "chose \($0)" } ?? "answered"
                Label("\(who) \(what)\(a.at.map { " · " + Fmt.time(Date(timeIntervalSince1970: $0)) } ?? "")",
                      systemImage: "checkmark.circle.fill")
                    .foregroundStyle(Tone.done)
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
        let recommended = n == d.pick && !chosen && d.answer == nil
        return HStack(spacing: 10) {
            Text("\(n)").font(.callout.monospacedDigit().weight(.bold))
                .foregroundStyle(n == d.pick || chosen ? .white : .primary)
                .frame(width: badge, height: badge)
                .background(Circle().fill(chosen ? Tone.done : n == d.pick ? Self.warm : Color.primary.opacity(0.1)))
            if typeSize.isAccessibilitySize {    // the largest sizes: the tag under the label, not beside it
                VStack(alignment: .leading, spacing: 4) {
                    Text(label).multilineTextAlignment(.leading)
                    if recommended { recommendedTag }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                Text(label).multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                if recommended && sending != n { recommendedTag }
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

    /// "Other…": answer in your own words, from the card.
    @ViewBuilder
    private var otherAnswer: some View {
        if writing {
            HStack(spacing: 8) {
                TextField("Your answer", text: $words, axis: .vertical)
                    .lineLimit(1...4)
                    .textFieldStyle(.roundedBorder)
                    .focused($wordsFocused)
                    .onSubmit { send() }
                if sending == 0 {
                    ProgressView().controlSize(.small)
                } else {
                    Button("Send") { send() }
                        .buttonStyle(.borderedProminent).clickable()
                        .disabled(words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .onAppear { wordsFocused = true }
        } else {
            Button { writing = true } label: {
                Text("Other…").font(.callout.weight(.medium)).foregroundStyle(.tint)
                    #if os(iOS)
                    .frame(minHeight: 44)
                    #endif
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain).clickable()
            .disabled(sending != nil)
            .padding(.leading, 8)
        }
    }

    private func send() {
        let text = words.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, sending == nil else { return }
        Task { await answer(text: text) }
    }

    private func answer(choice: Int? = nil, text: String? = nil) async {
        guard let api = model.api else { return }
        sending = choice ?? 0
        defer { sending = nil }
        do {
            let result = try await api.answer(message.id, choice: choice, text: text)
            if let d = result.decision { answered = d }
            writing = false
            words = ""
        } catch {
            model.notice = "Couldn't answer: \(error.localizedDescription)"
        }
    }

    private func name(_ id: Int?) -> String? {
        guard let id else { return nil }
        if id == model.me?.id { return "you" }
        return model.members.first { $0.id == id }?.name
    }
}
